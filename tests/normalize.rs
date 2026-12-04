mod common;

use common::*;
use flowba::application::normalize::{NormalizeError, RESULT_MAX_CHARS, normalize};
use flowba::domain::{EventKind, Origin};

const NOW: i64 = 1_764_758_400_000; // fixed instant, ms

#[test]
fn pre_tool_use_bash_becomes_observed_tool_start() {
    let raw = pre_bash("s1", "toolu_1", "cargo test");
    let e = normalize(&raw, NOW).unwrap();
    assert_eq!(e.session_id.as_str(), "s1");
    assert_eq!(e.cwd, CWD);
    assert_eq!(e.occurred_at, NOW);
    assert_eq!(e.hook_event, "PreToolUse");
    assert_eq!(e.kind, EventKind::ToolStarted);
    assert_eq!(e.tool_name.as_deref(), Some("Bash"));
    assert_eq!(e.tool_use_id.as_deref(), Some("toolu_1"));
    assert_eq!(e.command.as_deref(), Some("cargo test"));
    assert!(e.summary.contains("cargo test"), "{}", e.summary);
    assert_eq!(e.origin, Origin::Observed);
    assert_eq!(e.raw_json, raw);
    assert!(!e.dedupe_key.is_empty());
}

#[test]
fn a_leading_byte_order_mark_is_tolerated() {
    let raw = format!("\u{feff}{}", stop("s1"));
    let e = normalize(&raw, NOW).unwrap();
    assert_eq!(e.kind, EventKind::TurnStopped);
}

#[test]
fn mcp_tools_get_a_readable_name() {
    let e = normalize(
        &pre_mcp("s1", "t1", "mcp__codebase-memory__search_graph"),
        NOW,
    )
    .unwrap();
    assert_eq!(e.summary, "MCP codebase-memory · search graph");
    assert_eq!(
        e.tool_name.as_deref(),
        Some("mcp__codebase-memory__search_graph"),
        "raw tool name is kept"
    );
    // not an MCP name: left alone
    let e = normalize(&pre_mcp("s1", "t2", "mcp_odd"), NOW).unwrap();
    assert_eq!(e.summary, "mcp_odd");
}

#[test]
fn user_interrupt_is_not_reported_as_a_failure() {
    let e = normalize(&bash_interrupted("s1", "t1", "cargo test"), NOW).unwrap();
    assert_eq!(e.kind, EventKind::ToolFailed);
    assert_eq!(e.subtype.as_deref(), Some("interrupt"));
    assert!(e.summary.starts_with("Interrumpido · "), "{}", e.summary);

    let e = normalize(&bash_failure("s1", "t2", "cargo test", "exit 1"), NOW).unwrap();
    assert_eq!(e.subtype, None);
}

#[test]
fn edit_reports_affected_file() {
    let e = normalize(&pre_edit("s1", "toolu_2", "src/main.rs"), NOW).unwrap();
    assert_eq!(e.files, vec!["src/main.rs".to_string()]);
    assert!(e.summary.contains("src/main.rs"), "{}", e.summary);
}

#[test]
fn post_tool_use_keeps_a_bounded_result() {
    let long = "x".repeat(RESULT_MAX_CHARS * 3);
    let e = normalize(&post_bash("s1", "toolu_1", "cargo test", &long), NOW).unwrap();
    assert_eq!(e.kind, EventKind::ToolFinished);
    let result = e.result.unwrap();
    assert!(
        result.chars().count() <= RESULT_MAX_CHARS + 1,
        "ellipsis allowed"
    );
    assert!(result.starts_with("xxx"));
}

#[test]
fn tool_failure_carries_the_error() {
    let e = normalize(&bash_failure("s1", "toolu_3", "npx vitest", "exit 1"), NOW).unwrap();
    assert_eq!(e.kind, EventKind::ToolFailed);
    assert_eq!(e.result.as_deref(), Some("exit 1"));
}

#[test]
fn todo_write_is_declared_intent_not_observation() {
    let e = normalize(&pre_todo_write("s1", "toolu_4"), NOW).unwrap();
    assert_eq!(e.origin, Origin::Declared);
    assert!(e.summary.contains("Separar scheduler"), "{}", e.summary);
}

#[test]
fn lifecycle_and_attention_events_are_mapped() {
    let cases = [
        (
            session_start("s1"),
            EventKind::SessionStarted,
            Some("startup"),
        ),
        (
            session_end("s1"),
            EventKind::SessionEnded,
            Some("prompt_input_exit"),
        ),
        (
            permission_request("s1", "npm install zod"),
            EventKind::PermissionRequested,
            None,
        ),
        (
            notification("s1", "idle_prompt", "Claude is waiting for your input"),
            EventKind::Notification,
            Some("idle_prompt"),
        ),
        (stop("s1"), EventKind::TurnStopped, None),
        (prompt("s1", "hola"), EventKind::PromptSubmitted, None),
    ];
    for (raw, kind, subtype) in cases {
        let e = normalize(&raw, NOW).unwrap();
        assert_eq!(e.kind, kind);
        assert_eq!(e.subtype.as_deref(), subtype, "{kind:?}");
        assert!(!e.summary.is_empty(), "{kind:?} needs a summary");
    }
}

#[test]
fn permission_request_names_tool_and_command() {
    let e = normalize(&permission_request("s1", "npm install zod"), NOW).unwrap();
    assert_eq!(e.tool_name.as_deref(), Some("Bash"));
    assert_eq!(e.command.as_deref(), Some("npm install zod"));
    assert!(e.summary.contains("npm install zod"));
}

#[test]
fn unknown_hook_events_are_kept_not_dropped() {
    let raw = r#"{"session_id":"s1","cwd":"/x","hook_event_name":"PreCompact","trigger":"auto"}"#;
    let e = normalize(raw, NOW).unwrap();
    assert_eq!(e.kind, EventKind::Other("PreCompact".into()));
}

#[test]
fn invalid_input_is_rejected() {
    assert!(matches!(
        normalize("not json", NOW),
        Err(NormalizeError::InvalidJson(_))
    ));
    assert!(matches!(
        normalize(r#"[1,2]"#, NOW),
        Err(NormalizeError::NotAnObject)
    ));
    assert!(matches!(
        normalize(r#"{"hook_event_name":"Stop"}"#, NOW),
        Err(NormalizeError::MissingField("session_id"))
    ));
    assert!(matches!(
        normalize(r#"{"session_id":"s1"}"#, NOW),
        Err(NormalizeError::MissingField("hook_event_name"))
    ));
    assert!(matches!(
        normalize(r#"{"session_id":" ","hook_event_name":"Stop"}"#, NOW),
        Err(NormalizeError::MissingField("session_id"))
    ));
}

// ---------- Idempotency keys ----------

#[test]
fn same_tool_event_has_same_key_regardless_of_time() {
    let raw = pre_bash("s1", "toolu_1", "ls");
    let a = normalize(&raw, NOW).unwrap();
    let b = normalize(&raw, NOW + 60_000).unwrap();
    assert_eq!(a.dedupe_key, b.dedupe_key);
}

#[test]
fn pre_and_post_of_same_tool_have_different_keys() {
    let pre = normalize(&pre_bash("s1", "toolu_1", "ls"), NOW).unwrap();
    let post = normalize(&post_bash("s1", "toolu_1", "ls", "ok"), NOW).unwrap();
    assert_ne!(pre.dedupe_key, post.dedupe_key);
}

#[test]
fn identical_payload_without_tool_id_dedupes_only_within_the_same_second() {
    let raw = stop("s1");
    let a = normalize(&raw, NOW).unwrap();
    let same_second = normalize(&raw, NOW + 400).unwrap();
    let later_turn = normalize(&raw, NOW + 5_000).unwrap();
    assert_eq!(a.dedupe_key, same_second.dedupe_key);
    assert_ne!(a.dedupe_key, later_turn.dedupe_key);
}

#[test]
fn key_ignores_json_key_order_and_whitespace() {
    let a = r#"{"session_id":"s1","hook_event_name":"Stop","cwd":"/x"}"#;
    let b = r#"{ "cwd": "/x", "hook_event_name": "Stop", "session_id": "s1" }"#;
    assert_eq!(
        normalize(a, NOW).unwrap().dedupe_key,
        normalize(b, NOW).unwrap().dedupe_key
    );
}

#[test]
fn different_sessions_never_share_keys() {
    let a = normalize(&pre_bash("s1", "toolu_1", "ls"), NOW).unwrap();
    let b = normalize(&pre_bash("s2", "toolu_1", "ls"), NOW).unwrap();
    assert_ne!(a.dedupe_key, b.dedupe_key);
}

#[test]
fn permission_questions_fit_one_short_line() {
    use flowba::application::normalize::{PROMPT_MAX_CHARS, short_action, short_prompt};
    use serde_json::json;

    assert_eq!(
        short_prompt("Bash", &json!({"command": "cargo test --locked"})),
        "Ejecutar cargo test --locked"
    );
    // Only the first line, and the rest is marked as cut.
    assert_eq!(
        short_prompt("Bash", &json!({"command": "cd app\nnpm install\nnpm test"})),
        "Ejecutar cd app …"
    );
    let long = short_prompt("PowerShell", &json!({"command": "x".repeat(300)}));
    assert!(long.chars().count() <= PROMPT_MAX_CHARS + 1, "{long}");
    // File names without their folder.
    assert_eq!(
        short_prompt("Edit", &json!({"file_path": r"C:\dev\app\src\main.rs"})),
        "Editar main.rs"
    );
    assert_eq!(
        short_prompt("Write", &json!({"file_path": "/home/me/app/notes.md"})),
        "Escribir notes.md"
    );
    assert_eq!(
        short_prompt("WebFetch", &json!({"url": "https://docs.rs/slint/latest"})),
        "Abrir docs.rs"
    );
    assert_eq!(
        short_prompt("mcp__github__create_issue", &json!({})),
        "Usar MCP github · create issue"
    );
    assert_eq!(short_action("Bash", Some("ls"), None, None), "Ejecutar ls");
}
