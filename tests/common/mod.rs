//! Realistic Claude Code hook payloads used across integration tests.
#![allow(dead_code)]

use serde_json::{Value, json};

pub const CWD: &str = r"C:\dev\loyall\api";

fn base(session: &str, event: &str) -> Value {
    json!({
        "session_id": session,
        "transcript_path": r"C:\Users\dev\.claude\projects\x\transcript.jsonl",
        "cwd": CWD,
        "permission_mode": "default",
        "hook_event_name": event,
    })
}

fn with(mut v: Value, extra: Value) -> String {
    let obj = v.as_object_mut().unwrap();
    for (k, val) in extra.as_object().unwrap() {
        obj.insert(k.clone(), val.clone());
    }
    v.to_string()
}

pub fn session_start(session: &str) -> String {
    with(
        base(session, "SessionStart"),
        json!({ "source": "startup" }),
    )
}

pub fn session_end(session: &str) -> String {
    with(
        base(session, "SessionEnd"),
        json!({ "reason": "prompt_input_exit" }),
    )
}

pub fn pre_bash(session: &str, tool_use_id: &str, command: &str) -> String {
    with(
        base(session, "PreToolUse"),
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command, "description": "Run tests" },
            "tool_use_id": tool_use_id,
        }),
    )
}

pub fn post_bash(session: &str, tool_use_id: &str, command: &str, stdout: &str) -> String {
    with(
        base(session, "PostToolUse"),
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "tool_response": { "stdout": stdout, "stderr": "", "interrupted": false },
            "tool_use_id": tool_use_id,
        }),
    )
}

pub fn bash_failure(session: &str, tool_use_id: &str, command: &str, error: &str) -> String {
    with(
        base(session, "PostToolUseFailure"),
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "tool_use_id": tool_use_id,
            "error": error,
            "is_interrupt": false,
        }),
    )
}

/// The user pressed Esc while the tool ran.
pub fn bash_interrupted(session: &str, tool_use_id: &str, command: &str) -> String {
    with(
        base(session, "PostToolUseFailure"),
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "tool_use_id": tool_use_id,
            "error": "Interrupted by user",
            "is_interrupt": true,
        }),
    )
}

pub fn pre_mcp(session: &str, tool_use_id: &str, tool: &str) -> String {
    with(
        base(session, "PreToolUse"),
        json!({
            "tool_name": tool,
            "tool_input": { "query": "x" },
            "tool_use_id": tool_use_id,
        }),
    )
}

pub fn pre_edit(session: &str, tool_use_id: &str, file: &str) -> String {
    with(
        base(session, "PreToolUse"),
        json!({
            "tool_name": "Edit",
            "tool_input": { "file_path": file, "old_string": "a", "new_string": "b" },
            "tool_use_id": tool_use_id,
        }),
    )
}

pub fn pre_todo_write(session: &str, tool_use_id: &str) -> String {
    with(
        base(session, "PreToolUse"),
        json!({
            "tool_name": "TodoWrite",
            "tool_input": { "todos": [
                { "content": "Separar scheduler", "status": "in_progress", "activeForm": "Separando scheduler" },
                { "content": "Escribir tests", "status": "pending", "activeForm": "Escribiendo tests" }
            ]},
            "tool_use_id": tool_use_id,
        }),
    )
}

pub fn permission_request(session: &str, command: &str) -> String {
    with(
        base(session, "PermissionRequest"),
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
        }),
    )
}

pub fn notification(session: &str, kind: &str, message: &str) -> String {
    with(
        base(session, "Notification"),
        json!({ "message": message, "notification_type": kind }),
    )
}

pub fn stop(session: &str) -> String {
    with(base(session, "Stop"), json!({ "stop_hook_active": false }))
}

pub fn stop_with_message(session: &str, message: &str) -> String {
    with(
        base(session, "Stop"),
        json!({ "stop_hook_active": false, "last_assistant_message": message }),
    )
}

pub fn prompt_titled(session: &str, text: &str, title: &str) -> String {
    with(
        base(session, "UserPromptSubmit"),
        json!({ "prompt": text, "session_title": title }),
    )
}

pub fn prompt(session: &str, text: &str) -> String {
    with(base(session, "UserPromptSubmit"), json!({ "prompt": text }))
}

/// A finished call of any tool, with its input and result.
pub fn post_tool(
    session: &str,
    tool_use_id: &str,
    tool: &str,
    input: Value,
    response: Value,
) -> String {
    with(
        base(session, "PostToolUse"),
        json!({
            "tool_name": tool,
            "tool_input": input,
            "tool_response": response,
            "tool_use_id": tool_use_id,
        }),
    )
}
