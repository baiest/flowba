//! Claude Code's `stream-json` wire format (see `docs/claude-stream-protocol.md`)
//! as [`AgentEvent`]s, and the lines Flowba writes back.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::application::normalize::describe_tool;
use crate::application::plan::is_plan_tool;
use crate::domain::{AgentEvent, PermissionAnswer, SessionId, SessionOptions};

/// Reads one child's stdout: [`parse_line`], plus the plan tools' calls
/// once they finish ([`AgentEvent::PlanToolDone`]), which needs the call's
/// input from one line and its result from a later one.
#[derive(Debug, Default)]
pub struct StreamReader {
    /// Plan tool calls waiting for their result: id -> (tool, input).
    pending: HashMap<String, (String, Value)>,
}

impl StreamReader {
    pub fn read(&mut self, line: &str) -> Vec<AgentEvent> {
        let mut events = parse_line(line);
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return events;
        };
        // Only the main agent's plan is the session's.
        if !v["parent_tool_use_id"].is_null() {
            return events;
        }
        match v["type"].as_str() {
            Some("assistant") => {
                for b in blocks(&v).filter(|b| b["type"] == "tool_use") {
                    if let (Some(id), Some(tool)) = (b["id"].as_str(), b["name"].as_str())
                        && is_plan_tool(tool)
                    {
                        self.pending
                            .insert(id.to_string(), (tool.to_string(), b["input"].clone()));
                    }
                }
            }
            Some("user") => {
                let results: Vec<&Value> =
                    blocks(&v).filter(|b| b["type"] == "tool_result").collect();
                // `tool_use_result` is the structured result of the line's
                // only call; with several it cannot be told apart.
                let response = (results.len() == 1)
                    .then(|| &v["tool_use_result"])
                    .filter(|r| r.is_object());
                for b in results {
                    let Some((tool, input)) = b["tool_use_id"]
                        .as_str()
                        .and_then(|id| self.pending.remove(id))
                    else {
                        continue;
                    };
                    if b["is_error"] == true {
                        continue;
                    }
                    events.push(AgentEvent::PlanToolDone {
                        id: b["tool_use_id"].as_str().unwrap_or_default().to_string(),
                        tool,
                        input: input.to_string(),
                        response: response.map(Value::to_string),
                    });
                }
            }
            _ => {}
        }
        events
    }
}

/// The events one stdout line carries (none for lines Flowba ignores).
pub fn parse_line(line: &str) -> Vec<AgentEvent> {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    // A sub-agent's own messages: never part of the main conversation.
    if let Some(parent) = v["parent_tool_use_id"].as_str() {
        return subagent_events(parent, &v);
    }
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "task_started" => v["tool_use_id"]
            .as_str()
            .map(|id| {
                vec![AgentEvent::SubagentStarted {
                    id: id.to_string(),
                    description: v["description"].as_str().unwrap_or_default().to_string(),
                    kind: v["subagent_type"].as_str().unwrap_or_default().to_string(),
                }]
            })
            .unwrap_or_default(),
        Some("system") if v["subtype"] == "task_progress" => v["tool_use_id"]
            .as_str()
            .map(|id| {
                let usage = &v["usage"];
                vec![AgentEvent::SubagentProgress {
                    id: id.to_string(),
                    activity: v["description"].as_str().unwrap_or_default().to_string(),
                    tool_uses: usage["tool_uses"]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .unwrap_or(0),
                    tokens: usage["total_tokens"].as_u64().unwrap_or(0),
                    duration_ms: usage["duration_ms"].as_u64().unwrap_or(0),
                }]
            })
            .unwrap_or_default(),
        Some("system") if v["subtype"] == "task_notification" => v["tool_use_id"]
            .as_str()
            .map(|id| {
                vec![AgentEvent::SubagentFinished {
                    id: id.to_string(),
                    ok: v["status"] == "completed",
                    summary: v["summary"].as_str().unwrap_or_default().to_string(),
                }]
            })
            .unwrap_or_default(),
        Some("system") if v["subtype"] == "init" => v["session_id"]
            .as_str()
            .and_then(|id| SessionId::new(id).ok())
            .map(|session| vec![AgentEvent::Started { session }])
            .unwrap_or_default(),
        Some("system") if v["subtype"] == "status" => v["permissionMode"]
            .as_str()
            .map(|mode| {
                vec![AgentEvent::ModeChanged {
                    mode: mode.to_string(),
                }]
            })
            .unwrap_or_default(),
        Some("stream_event") => {
            let delta = &v["event"]["delta"];
            if v["event"]["type"] == "content_block_delta" && delta["type"] == "text_delta" {
                delta["text"]
                    .as_str()
                    .map(|t| vec![AgentEvent::Text(t.to_string())])
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        }
        Some("assistant") => blocks(&v)
            .filter(|b| b["type"] == "tool_use")
            .filter_map(|b| {
                Some(AgentEvent::ToolStarted {
                    id: b["id"].as_str()?.to_string(),
                    summary: describe_tool(b["name"].as_str()?, Some(&b["input"])),
                })
            })
            .collect(),
        Some("user") => {
            let mut events: Vec<AgentEvent> = blocks(&v)
                .filter(|b| b["type"] == "tool_result")
                .filter_map(|b| {
                    Some(AgentEvent::ToolFinished {
                        id: b["tool_use_id"].as_str()?.to_string(),
                        ok: b["is_error"] != true,
                    })
                })
                .collect();
            // EnterWorktree moved the session into its own worktree.
            let result = &v["tool_use_result"];
            if let (Some(path), Some(branch)) = (
                result["worktreePath"].as_str(),
                result["worktreeBranch"].as_str(),
            ) {
                events.push(AgentEvent::WorktreeEntered {
                    path: path.to_string(),
                    branch: branch.to_string(),
                });
            }
            events
        }
        Some("control_request") if v["request"]["subtype"] == "can_use_tool" => {
            let r = &v["request"];
            let tool = r["tool_name"].as_str().unwrap_or("?");
            vec![AgentEvent::PermissionAsked {
                request_id: v["request_id"].as_str().unwrap_or_default().to_string(),
                tool_use_id: r["tool_use_id"].as_str().unwrap_or_default().to_string(),
                tool: tool.to_string(),
                summary: describe_tool(tool, Some(&r["input"])),
                input: r["input"].to_string(),
                suggestions: r["permission_suggestions"].as_array().map_or_else(
                    || "[]".to_string(),
                    |_| r["permission_suggestions"].to_string(),
                ),
            }]
        }
        Some("result") => vec![AgentEvent::TurnEnded {
            ok: v["is_error"] != true,
            interrupted: v["stop_reason"].is_null(),
        }],
        _ => Vec::new(),
    }
}

/// What a line written by a sub-agent (`parent` is the tool call that
/// launched it) tells: the tools it calls and the text it writes. Its
/// streamed pieces and tool results are left out; its progress comes from
/// the `task_*` system events.
fn subagent_events(parent: &str, v: &Value) -> Vec<AgentEvent> {
    if v["type"] != "assistant" {
        return Vec::new();
    }
    let mut events: Vec<AgentEvent> = blocks(v)
        .filter(|b| b["type"] == "tool_use")
        .filter_map(|b| {
            Some(AgentEvent::SubagentTool {
                id: parent.to_string(),
                tool_use_id: b["id"].as_str()?.to_string(),
            })
        })
        .collect();
    let text: String = blocks(v)
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    if !text.trim().is_empty() {
        events.push(AgentEvent::SubagentText {
            id: parent.to_string(),
            text,
        });
    }
    events
}

/// Why a stdout line that produced no event deserves a log entry: it is not
/// JSON, or it is Claude refusing one of Flowba's control requests. `None`
/// for the many lines Flowba ignores on purpose.
pub fn diagnose_line(line: &str) -> Option<String> {
    if line.trim().is_empty() {
        return None;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Some(format!("unreadable output: {}", clip(line, 300)));
    };
    let response = &v["response"];
    if v["type"] == "control_response" && response["subtype"] == "error" {
        return Some(format!(
            "control request {} failed: {}",
            response["request_id"].as_str().unwrap_or("?"),
            response["error"].as_str().unwrap_or("no reason given")
        ));
    }
    if v["type"] == "result" && v["is_error"] == true {
        return Some(format!(
            "turn failed: {}",
            clip(v["result"].as_str().unwrap_or("no reason given"), 300)
        ));
    }
    None
}

fn clip(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}

fn blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["content"].as_array().into_iter().flatten()
}

/// A user message, as the line to write to stdin.
pub fn user_message_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

/// The answer to a `can_use_tool` request.
pub fn permission_line(
    request_id: &str,
    answer: PermissionAnswer,
    input: &str,
    suggestions: &str,
) -> String {
    let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    let response = match answer {
        PermissionAnswer::Allow => json!({"behavior": "allow", "updatedInput": parse(input)}),
        PermissionAnswer::AllowAlways => json!({
            "behavior": "allow",
            "updatedInput": parse(input),
            "updatedPermissions": parse(suggestions),
        }),
        PermissionAnswer::Deny => {
            json!({"behavior": "deny", "message": "Denied by the user in Flowba"})
        }
    };
    json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request_id, "response": response}})
    .to_string()
}

/// The arguments that start `claude` headless for Flowba: stream-json both
/// ways, permission prompts over stdio, and the session's options.
/// Told to a session that should keep its code changes on a branch of its
/// own: Claude names it after the task, when it starts changing code.
pub const ISOLATION_PROMPT: &str = "Other sessions may be working on this same repository at the same time. Before your first change to any file in it (editing, creating or deleting files, or a command that changes them or git state), call the EnterWorktree tool with a short kebab-case name that says what the task is (for example fix-login-timeout), and make all changes there. Do not do it for questions, reading or exploring code. If you are already in a worktree, keep using it.";

/// Environment a Flowba-run `claude` starts with, on top of Flowba's own.
///
/// Headless Claude Code (`-p`) leaves out the step-list tools (`TaskCreate`,
/// `TaskUpdate`...), so its cards would never show a plan.
/// `CLAUDE_CODE_ENABLE_TODO_TOOLS` turns them back on and keeps the rest of
/// the default tool set (verified with 2.1.336). An explicit `--tools` list
/// would do it too, but it has to name every built-in tool and would drop
/// the ones later versions add. Versions that do not know the variable
/// ignore it. A value the person set themselves is left alone: `is_set`
/// tells whether Flowba's own environment has the variable.
pub fn launch_env(is_set: impl Fn(&str) -> bool) -> Vec<(&'static str, &'static str)> {
    [(PLAN_TOOLS_ENV, "1")]
        .into_iter()
        .filter(|(key, _)| !is_set(key))
        .collect()
}

/// See [`launch_env`].
pub const PLAN_TOOLS_ENV: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";

/// The arguments of a Flowba-run session. `isolate`: ask Claude to move to
/// its own worktree before changing code (see [`ISOLATION_PROMPT`]).
pub fn launch_args(
    resume: Option<&SessionId>,
    options: &SessionOptions,
    isolate: bool,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--forward-subagent-text",
        "--permission-prompt-tool",
        "stdio",
    ]
    .map(String::from)
    .to_vec();
    let options = options.sanitized();
    args.extend(["--permission-mode".into(), options.mode]);
    if !options.model.is_empty() {
        args.extend(["--model".into(), options.model]);
    }
    if !options.effort.is_empty() {
        args.extend(["--effort".into(), options.effort]);
    }
    if let Some(id) = resume {
        args.extend(["--resume".into(), id.as_str().to_string()]);
    }
    if isolate {
        args.extend(["--append-system-prompt".into(), ISOLATION_PROMPT.into()]);
    }
    args
}

/// Changes the effort level of a running session (Claude Code has no
/// dedicated request; its flag settings take `effortLevel`). Empty goes back
/// to Claude's default.
pub fn effort_line(request_id: &str, effort: &str) -> String {
    let level = if effort.is_empty() {
        serde_json::Value::Null
    } else {
        effort.into()
    };
    json!({"type": "control_request", "request_id": request_id,
           "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": level}}})
    .to_string()
}

/// Switches the permission mode (see [`crate::domain::PERMISSION_MODES`]) of
/// a running session.
pub fn permission_mode_line(request_id: &str, mode: &str) -> String {
    json!({"type": "control_request", "request_id": request_id,
           "request": {"subtype": "set_permission_mode", "mode": mode}})
    .to_string()
}

/// Switches the model (an alias such as `opus`, or `default`) of a running
/// session.
pub fn model_line(request_id: &str, model: &str) -> String {
    json!({"type": "control_request", "request_id": request_id,
           "request": {"subtype": "set_model", "model": model}})
    .to_string()
}

/// Asks Claude Code to cut the running turn short.
pub fn interrupt_line(request_id: &str) -> String {
    json!({"type": "control_request", "request_id": request_id,
           "request": {"subtype": "interrupt"}})
    .to_string()
}
