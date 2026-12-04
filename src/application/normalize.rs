//! Turns a raw Claude Code hook payload into a domain [`NewEvent`].

use std::fmt::{self, Write as _};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::domain::{EventKind, Millis, NewEvent, Origin, SessionId};

/// Maximum characters of tool output kept in the normalized event.
/// The full payload is still preserved in `raw_json`.
pub const RESULT_MAX_CHARS: usize = 500;
const SUMMARY_MAX_CHARS: usize = 140;

/// Tools whose input states Claude's intentions rather than an observed action.
const DECLARATIVE_TOOLS: &[&str] = &["TodoWrite", "ExitPlanMode"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizeError {
    InvalidJson(String),
    NotAnObject,
    MissingField(&'static str),
}

impl fmt::Display for NormalizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(e) => write!(f, "invalid JSON: {e}"),
            Self::NotAnObject => f.write_str("payload must be a JSON object"),
            Self::MissingField(name) => write!(f, "missing or empty field `{name}`"),
        }
    }
}

impl std::error::Error for NormalizeError {}

pub fn normalize(raw: &str, now: Millis) -> Result<NewEvent, NormalizeError> {
    // Some Windows shells prepend a UTF-8 BOM when piping text.
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let value: Value =
        serde_json::from_str(raw).map_err(|e| NormalizeError::InvalidJson(e.to_string()))?;
    let obj = value.as_object().ok_or(NormalizeError::NotAnObject)?;

    let session_id = text(obj, "session_id")
        .and_then(|s| SessionId::new(s).ok())
        .ok_or(NormalizeError::MissingField("session_id"))?;
    let hook = text(obj, "hook_event_name")
        .filter(|s| !s.trim().is_empty())
        .ok_or(NormalizeError::MissingField("hook_event_name"))?;

    let tool_name = text(obj, "tool_name").map(str::to_string);
    let tool_use_id = text(obj, "tool_use_id").map(str::to_string);
    let input = obj.get("tool_input");
    let command = input
        .and_then(|i| i.get("command"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let tool = tool_name.as_deref().unwrap_or("herramienta");

    let (kind, subtype, summary, result) = match hook {
        "SessionStart" => (
            EventKind::SessionStarted,
            owned(obj, "source"),
            "Sesión iniciada".to_string(),
            None,
        ),
        "SessionEnd" => (
            EventKind::SessionEnded,
            owned(obj, "reason"),
            "Sesión finalizada".to_string(),
            None,
        ),
        "UserPromptSubmit" => (
            EventKind::PromptSubmitted,
            None,
            format!(
                "Prompt: {}",
                truncate(text(obj, "prompt").unwrap_or(""), SUMMARY_MAX_CHARS)
            ),
            None,
        ),
        "PreToolUse" => (
            EventKind::ToolStarted,
            None,
            describe_tool(tool, input),
            None,
        ),
        "PostToolUse" => (
            EventKind::ToolFinished,
            None,
            describe_tool(tool, input),
            obj.get("tool_response").and_then(tool_result),
        ),
        "PostToolUseFailure" => {
            let interrupted = obj.get("is_interrupt").and_then(Value::as_bool) == Some(true);
            let (subtype, verb) = if interrupted {
                (Some("interrupt".to_string()), "Interrumpido")
            } else {
                (None, "Falló")
            };
            (
                EventKind::ToolFailed,
                subtype,
                format!("{verb} · {}", describe_tool(tool, input)),
                owned(obj, "error").map(|e| truncate(&e, RESULT_MAX_CHARS)),
            )
        }
        "PermissionRequest" => (
            EventKind::PermissionRequested,
            None,
            format!("Solicita permiso · {}", describe_tool(tool, input)),
            None,
        ),
        "Notification" => (
            EventKind::Notification,
            owned(obj, "notification_type"),
            truncate(
                text(obj, "message").unwrap_or("Notificación"),
                SUMMARY_MAX_CHARS,
            ),
            None,
        ),
        "Stop" => (
            EventKind::TurnStopped,
            None,
            "Claude terminó su turno".to_string(),
            None,
        ),
        other => (
            EventKind::Other(other.to_string()),
            None,
            other.to_string(),
            None,
        ),
    };

    let origin = match (&kind, tool_name.as_deref()) {
        (EventKind::ToolStarted | EventKind::ToolFinished, Some(t))
            if DECLARATIVE_TOOLS.contains(&t) =>
        {
            Origin::Declared
        }
        _ => Origin::Observed,
    };

    let dedupe_key = dedupe_key(&value, &session_id, hook, tool_use_id.as_deref(), now);

    Ok(NewEvent {
        cwd: text(obj, "cwd").unwrap_or("").to_string(),
        occurred_at: now,
        hook_event: hook.to_string(),
        files: affected_files(input),
        session_id,
        kind,
        subtype,
        tool_name,
        tool_use_id,
        summary,
        command,
        result,
        origin,
        raw_json: raw.to_string(),
        dedupe_key,
    })
}

/// Same real-world event ⇒ same key.
///
/// * Tool events carry a `tool_use_id`, unique per call: key on it.
/// * Other events (e.g. `Stop`) can legitimately repeat with an identical
///   payload, so key on the canonical payload plus the second it arrived in.
///   This catches the same hook delivered twice (e.g. registered twice)
///   without merging two genuine turns.
fn dedupe_key(
    value: &Value,
    session: &SessionId,
    hook: &str,
    tool_use_id: Option<&str>,
    now: Millis,
) -> String {
    let material = match tool_use_id {
        Some(id) => format!("{session}\u{1f}{hook}\u{1f}tool\u{1f}{id}"),
        None => {
            let mut canonical = String::new();
            write_canonical(value, &mut canonical);
            format!("{canonical}\u{1f}sec\u{1f}{}", now.div_euclid(1000))
        }
    };
    let digest = Sha256::digest(material.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest.iter() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// JSON with object keys sorted and no whitespace, independent of how the
/// map type orders keys.
fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

pub(crate) fn describe_tool(tool: &str, input: Option<&Value>) -> String {
    let field = |name: &str| {
        input
            .and_then(|i| i.get(name))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let line = match tool {
        "Bash" | "PowerShell" => format!("{tool}: {}", field("command")),
        "Edit" | "MultiEdit" => format!("Editar {}", field("file_path")),
        "Write" => format!("Escribir {}", field("file_path")),
        "Read" => format!("Leer {}", field("file_path")),
        "NotebookEdit" => format!("Editar notebook {}", field("notebook_path")),
        "Grep" | "Glob" => format!("Buscar {}", field("pattern")),
        "WebFetch" => format!("Consultar {}", field("url")),
        "WebSearch" => format!("Buscar en la web: {}", field("query")),
        "Task" | "Agent" => format!("Subagente: {}", field("description")),
        "TodoWrite" => {
            let todos: Vec<&str> = input
                .and_then(|i| i.get("todos"))
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|t| t.get("content").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            format!("Plan: {}", todos.join(" · "))
        }
        other => mcp_label(other).unwrap_or_else(|| other.to_string()),
    };
    truncate(line.trim_end_matches([' ', ':']), SUMMARY_MAX_CHARS)
}

/// How long a permission question may be at a glance.
pub const PROMPT_MAX_CHARS: usize = 60;

/// What a permission request asks, short enough for one line: the first line
/// of a command, a file's name without its folder. The full request stays in
/// the detail.
pub fn short_prompt(tool: &str, input: &Value) -> String {
    let field = |name: &str| input.get(name).and_then(Value::as_str);
    let file = field("file_path").or_else(|| field("notebook_path"));
    short_action(tool, field("command"), file, field("url"))
}

/// [`short_prompt`] from the parts a hook event keeps.
pub fn short_action(
    tool: &str,
    command: Option<&str>,
    file: Option<&str>,
    url: Option<&str>,
) -> String {
    let name = |path: &str| {
        let trimmed = path.trim_end_matches(['/', '\\']);
        trimmed
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(trimmed)
            .to_string()
    };
    let line = match (tool, command, file, url) {
        (_, Some(command), _, _) => {
            let first = command.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let more = command.trim().lines().count() > 1;
            let first = truncate(first.trim(), PROMPT_MAX_CHARS - 10);
            if more && !first.ends_with('…') {
                format!("Ejecutar {first} …")
            } else {
                format!("Ejecutar {first}")
            }
        }
        ("Write", _, Some(f), _) => format!("Escribir {}", name(f)),
        ("Read", _, Some(f), _) => format!("Leer {}", name(f)),
        (_, _, Some(f), _) => format!("Editar {}", name(f)),
        (_, _, _, Some(u)) => {
            let host = u
                .split("://")
                .nth(1)
                .unwrap_or(u)
                .split('/')
                .next()
                .unwrap_or(u);
            format!("Abrir {host}")
        }
        ("Task" | "Agent", ..) => "Lanzar un subagente".to_string(),
        (other, ..) => format!(
            "Usar {}",
            mcp_label(other).unwrap_or_else(|| other.to_string())
        ),
    };
    truncate(&line, PROMPT_MAX_CHARS)
}

/// `mcp__server__some_tool` → `MCP server · some tool`.
fn mcp_label(tool: &str) -> Option<String> {
    let (server, name) = tool.strip_prefix("mcp__")?.split_once("__")?;
    if server.is_empty() || name.is_empty() {
        return None;
    }
    Some(format!("MCP {server} · {}", name.replace('_', " ")))
}

fn affected_files(input: Option<&Value>) -> Vec<String> {
    ["file_path", "notebook_path"]
        .iter()
        .filter_map(|k| input?.get(*k)?.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn tool_result(response: &Value) -> Option<String> {
    let text = match response {
        Value::Null => return None,
        Value::String(s) => s.clone(),
        Value::Object(map) => {
            let stdout = map.get("stdout").and_then(Value::as_str).unwrap_or("");
            let stderr = map.get("stderr").and_then(Value::as_str).unwrap_or("");
            match (stdout.is_empty(), stderr.is_empty()) {
                (false, true) => stdout.to_string(),
                (true, false) => stderr.to_string(),
                (false, false) => format!("{stdout}\n{stderr}"),
                (true, true) => response.to_string(),
            }
        }
        other => other.to_string(),
    };
    let text = text.trim();
    (!text.is_empty()).then(|| truncate(text, RESULT_MAX_CHARS))
}

fn text<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn owned(obj: &Map<String, Value>, key: &str) -> Option<String> {
    text(obj, key).map(str::to_string)
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &s[..cut]),
        None => s.to_string(),
    }
}
