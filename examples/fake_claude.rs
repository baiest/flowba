//! A stand-in for `claude` that speaks the same `stream-json` protocol, for
//! end-to-end tests: no network, no login, no quota, same answers every time.
//!
//! Put it on PATH as `claude`. Like the real one it reports to Flowba's hook
//! (`FLOWBA_HOOK_BIN`) so sessions show up in the database.
//!
//! What it does with each message:
//! * contains "editar": asks permission to Edit `demo.txt`, then applies the
//!   edit if allowed.
//! * contains "largo": answers slowly, so an interrupt can cut it.
//! * contains "pasos": keeps a two-step plan with TaskCreate/TaskUpdate, which
//!   like the real headless one it only has when started with
//!   `CLAUDE_CODE_ENABLE_TODO_TOOLS`.
//! * anything else: answers "Hola desde el Claude falso".

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

struct Hooks {
    bin: Option<PathBuf>,
    session: String,
    cwd: String,
}

impl Hooks {
    fn fire(&self, event: &str, extra: Value) {
        let Some(bin) = &self.bin else {
            return;
        };
        let mut payload = json!({
            "session_id": self.session,
            "transcript_path": "fake",
            "cwd": self.cwd,
            "permission_mode": "default",
            "hook_event_name": event,
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            payload[k] = v.clone();
        }
        if let Ok(mut child) = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{payload}");
            }
            let _ = child.wait();
        }
    }
}

/// stdin is read on its own thread, so waiting for a message never stops the
/// fake from noticing an interrupt.
fn spawn_reader() -> Receiver<Value> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                log_control(&v);
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    rx
}

/// Notes mode, model and effort switches in `$FLOWBA_DATA_DIR/controls.log`,
/// one `subtype value` per line, so a test can see what reached the process.
fn log_control(v: &Value) {
    if v["type"] != "control_request" {
        return;
    }
    let req = &v["request"];
    let value = match req["subtype"].as_str() {
        Some("set_permission_mode") => req["mode"].as_str(),
        Some("set_model") => req["model"].as_str(),
        Some("apply_flag_settings") => {
            Some(req["settings"]["effortLevel"].as_str().unwrap_or("default"))
        }
        _ => None,
    };
    if let (Some(subtype), Some(value)) = (req["subtype"].as_str(), value) {
        log_line(&format!("{subtype} {value}"));
    }
}

/// One line in `$FLOWBA_DATA_DIR/controls.log` (nothing without that variable).
fn log_line(line: &str) {
    let Some(dir) = std::env::var_os("FLOWBA_DATA_DIR") else {
        return;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(PathBuf::from(dir).join("controls.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

fn message_text(v: &Value) -> String {
    match &v["message"]["content"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // How Flowba launched it (model, effort, permission mode...).
    log_line(&format!("launch {}", args[1..].join(" ")));
    let resume = args
        .iter()
        .position(|a| a == "--resume")
        .and_then(|i| args.get(i + 1).cloned());
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let session = resume.unwrap_or_else(|| format!("fake-{}", std::process::id()));
    let hooks = Hooks {
        bin: std::env::var_os("FLOWBA_HOOK_BIN").map(PathBuf::from),
        session: session.clone(),
        cwd: cwd.clone(),
    };
    // The real one starts its hooks before the first message.
    hooks.fire("SessionStart", json!({ "source": "startup" }));

    // Real `claude -p` leaves the step-list tools out unless told otherwise.
    let task_tools = std::env::var_os("CLAUDE_CODE_ENABLE_TODO_TOOLS").is_some();
    let mut tools = vec!["Edit", "Write", "Bash"];
    if task_tools {
        tools.extend(["TaskCreate", "TaskUpdate"]);
    }

    let inbox = spawn_reader();
    let mut named = false;
    let mut turn = 0u32;
    while let Ok(msg) = inbox.recv() {
        if msg["type"] != "user" {
            continue;
        }
        turn += 1;
        let text = message_text(&msg);
        if !named {
            named = true;
            emit(&json!({"type": "system", "subtype": "init", "cwd": cwd,
                         "session_id": session, "tools": tools}));
        }
        hooks.fire("UserPromptSubmit", json!({ "prompt": text }));
        let say = |s: &str| {
            emit(&json!({"type": "stream_event", "session_id": session,
                "event": {"type": "content_block_delta", "index": 0,
                          "delta": {"type": "text_delta", "text": s}}}));
        };

        if text.contains("largo") {
            let mut interrupted = false;
            for i in 1..=60 {
                say(&format!("{i}, "));
                std::thread::sleep(Duration::from_millis(250));
                while let Ok(v) = inbox.try_recv() {
                    interrupted |= v["request"]["subtype"] == "interrupt";
                }
                if interrupted {
                    break;
                }
            }
            emit(
                &json!({"type": "result", "subtype": "success", "is_error": false,
                         "stop_reason": if interrupted { Value::Null } else { json!("end_turn") },
                         "session_id": session, "result": "", "permission_denials": []}),
            );
            hooks.fire("Stop", json!({}));
            continue;
        }

        if text.contains("pasos") {
            if task_tools {
                // Shaped like Claude Code 2.1.336's: each call, then its
                // result with `tool_use_result`; the hook hears them too.
                let call = |n: u32, tool: &str, input: Value, result: Value| {
                    let id = format!("toolu_plan_{turn}_{n}");
                    emit(&json!({"type": "assistant", "session_id": session,
                        "parent_tool_use_id": null, "message": {"role": "assistant",
                        "content": [{"type": "tool_use", "id": id, "name": tool,
                                     "input": input}]}}));
                    emit(&json!({"type": "user", "session_id": session,
                        "parent_tool_use_id": null, "message": {"role": "user",
                        "content": [{"tool_use_id": id, "type": "tool_result",
                                     "content": "ok"}]},
                        "tool_use_result": result}));
                    hooks.fire(
                        "PostToolUse",
                        json!({"tool_name": tool, "tool_input": input,
                               "tool_response": result, "tool_use_id": id}),
                    );
                };
                for (n, subject) in [(1, "Crear a.txt"), (2, "Crear b.txt")] {
                    call(
                        n,
                        "TaskCreate",
                        json!({"subject": subject, "description": subject}),
                        json!({"task": {"id": n.to_string(), "subject": subject}}),
                    );
                }
                call(
                    3,
                    "TaskUpdate",
                    json!({"taskId": "1", "status": "completed"}),
                    json!({"success": true, "taskId": "1", "updatedFields": ["status"]}),
                );
                call(
                    4,
                    "TaskUpdate",
                    json!({"taskId": "2", "status": "in_progress"}),
                    json!({"success": true, "taskId": "2", "updatedFields": ["status"]}),
                );
                say("Plan en marcha");
            } else {
                say("Sin herramientas de tareas");
            }
        } else if text.contains("rama") {
            // EnterWorktree, shaped like Claude Code 2.1.336's: the tool call
            // and a result that carries the new folder and branch. Nothing is
            // created on disk.
            let id = format!("toolu_wt_{turn}");
            let path = PathBuf::from(&cwd)
                .join(".claude")
                .join("worktrees")
                .join("probar-rama");
            emit(
                &json!({"type": "assistant", "session_id": session, "message": {
                "role": "assistant", "content": [{"type": "tool_use", "id": id,
                    "name": "EnterWorktree", "input": {"name": "probar-rama"}}]}}),
            );
            emit(
                &json!({"type": "user", "session_id": session, "parent_tool_use_id": null,
                "message": {"role": "user", "content": [{"tool_use_id": id,
                    "type": "tool_result", "content": "Created worktree"}]},
                "tool_use_result": {"worktreePath": path.display().to_string(),
                    "worktreeBranch": "worktree-probar-rama", "message": "Created worktree"}}),
            );
            say("Trabajo en mi propia rama");
        } else if text.contains("subagente") {
            // One sub-agent, shaped like Claude Code 2.1.336's output: the
            // Agent call, task_* system events, and its own messages tagged
            // with parent_tool_use_id. It works for a few seconds so a test
            // can see its card while it runs.
            let agent = format!("toolu_agent_{turn}");
            emit(&json!({"type": "assistant", "session_id": session,
                "parent_tool_use_id": null, "message": {"role": "assistant", "content": [
                    {"type": "tool_use", "id": agent, "name": "Agent",
                     "input": {"description": "contar archivos",
                               "subagent_type": "general-purpose", "prompt": "..."}}]}}));
            emit(
                &json!({"type": "system", "subtype": "task_started", "session_id": session,
                "task_id": format!("task-{turn}"), "tool_use_id": agent,
                "description": "contar archivos", "subagent_type": "general-purpose"}),
            );
            let inner = format!("toolu_glob_{turn}");
            emit(&json!({"type": "assistant", "session_id": session,
                "parent_tool_use_id": agent, "message": {"role": "assistant", "content": [
                    {"type": "tool_use", "id": inner, "name": "Glob", "input": {"pattern": "*"}}]}}));
            emit(
                &json!({"type": "system", "subtype": "task_progress", "session_id": session,
                "tool_use_id": agent, "description": "Buscando *",
                "usage": {"total_tokens": 1200, "tool_uses": 1, "duration_ms": 900},
                "last_tool_name": "Glob"}),
            );
            emit(&json!({"type": "stream_event", "session_id": session,
                "parent_tool_use_id": agent, "event": {"type": "content_block_delta",
                "index": 0, "delta": {"type": "text_delta", "text": "texto del subagente"}}}));
            std::thread::sleep(Duration::from_secs(4));
            emit(&json!({"type": "assistant", "session_id": session,
                "parent_tool_use_id": agent, "message": {"role": "assistant", "content": [
                    {"type": "text", "text": "Hay 2 archivos"}]}}));
            emit(
                &json!({"type": "system", "subtype": "task_notification", "session_id": session,
                "tool_use_id": agent, "status": "completed", "summary": "Hay 2 archivos",
                "usage": {"total_tokens": 2400, "tool_uses": 1, "duration_ms": 4100}}),
            );
            emit(
                &json!({"type": "user", "session_id": session, "parent_tool_use_id": null,
                "message": {"role": "user", "content": [{"tool_use_id": agent,
                    "type": "tool_result", "content": "Hay 2 archivos"}]}}),
            );
            say("El subagente contó 2 archivos");
        } else if text.contains("editar") {
            let file = PathBuf::from(&cwd).join("demo.txt");
            let input = json!({"file_path": file.display().to_string(),
                "old_string": "tres\ncuatro\ncinco", "new_string": "TRES\ncuatro\nCINCO"});
            let id = format!("toolu_{turn}");
            hooks.fire(
                "PreToolUse",
                json!({"tool_name": "Edit", "tool_input": input, "tool_use_id": id}),
            );
            emit(
                &json!({"type": "assistant", "session_id": session, "message": {
                "role": "assistant", "content": [
                    {"type": "tool_use", "id": id, "name": "Edit", "input": input}]}}),
            );
            emit(
                &json!({"type": "control_request", "request_id": format!("req-{turn}"),
                "request": {"subtype": "can_use_tool", "tool_name": "Edit",
                    "display_name": "Edit", "input": input, "description": "demo.txt",
                    "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits",
                                                 "destination": "session"}],
                    "tool_use_id": id}}),
            );
            // Wait for the answer.
            let allowed = loop {
                let Ok(v) = inbox.recv() else {
                    return;
                };
                if v["type"] == "control_response" {
                    break v["response"]["response"]["behavior"] == "allow";
                }
            };
            if allowed && let Ok(body) = std::fs::read_to_string(&file) {
                // Files may be CRLF; the edit is described with LF.
                let body = body.replace("\r\n", "\n");
                let _ = std::fs::write(
                    &file,
                    body.replace("tres\ncuatro\ncinco", "TRES\ncuatro\nCINCO"),
                );
            }
            emit(&json!({"type": "user", "session_id": session, "message": {
                "role": "user", "content": [{"tool_use_id": id, "type": "tool_result",
                    "content": if allowed { "Edited" } else { "Denied by the user in Flowba" },
                    "is_error": !allowed}]}}));
            hooks.fire(
                "PostToolUse",
                json!({"tool_name": "Edit", "tool_input": input,
                       "tool_response": {}, "tool_use_id": id}),
            );
            say(if allowed {
                "Listo, edité demo.txt"
            } else {
                "Entendido, no edité nada"
            });
        } else {
            say("Hola desde el Claude falso");
        }
        emit(
            &json!({"type": "result", "subtype": "success", "is_error": false,
                     "stop_reason": "end_turn", "session_id": session,
                     "result": "listo", "permission_denials": []}),
        );
        hooks.fire("Stop", json!({}));
    }
    hooks.fire("SessionEnd", json!({ "reason": "prompt_input_exit" }));
}
