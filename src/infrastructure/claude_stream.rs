//! Claude Code's `stream-json` wire format (see `docs/claude-stream-protocol.md`)
//! as [`AgentEvent`]s, and the lines Flowba writes back.

use serde_json::{Value, json};

use crate::application::normalize::describe_tool;
use crate::domain::{AgentEvent, SessionId};

/// The events one stdout line carries (none for lines Flowba ignores).
pub fn parse_line(line: &str) -> Vec<AgentEvent> {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => v["session_id"]
            .as_str()
            .and_then(|id| SessionId::new(id).ok())
            .map(|session| vec![AgentEvent::Started { session }])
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
        Some("user") => blocks(&v)
            .filter(|b| b["type"] == "tool_result")
            .filter_map(|b| {
                Some(AgentEvent::ToolFinished {
                    id: b["tool_use_id"].as_str()?.to_string(),
                    ok: b["is_error"] != true,
                })
            })
            .collect(),
        Some("control_request") if v["request"]["subtype"] == "can_use_tool" => {
            let r = &v["request"];
            let tool = r["tool_name"].as_str().unwrap_or("?");
            vec![AgentEvent::PermissionAsked {
                request_id: v["request_id"].as_str().unwrap_or_default().to_string(),
                tool: tool.to_string(),
                summary: describe_tool(tool, Some(&r["input"])),
                input: r["input"].to_string(),
            }]
        }
        Some("result") => vec![AgentEvent::TurnEnded {
            ok: v["is_error"] != true,
            interrupted: v["stop_reason"].is_null(),
        }],
        _ => Vec::new(),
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
pub fn permission_line(request_id: &str, allow: bool, input: &str) -> String {
    let response = if allow {
        let input: Value = serde_json::from_str(input).unwrap_or(Value::Null);
        json!({"behavior": "allow", "updatedInput": input})
    } else {
        json!({"behavior": "deny", "message": "Denied by the user in Flowba"})
    };
    json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request_id, "response": response}})
    .to_string()
}
