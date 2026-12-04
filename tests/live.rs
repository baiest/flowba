//! Claude Code's stream-json as events, and what a live session shows.

use flowba::application::live::LiveState;
use flowba::domain::{AgentEvent, PermissionAnswer, SessionId, SessionOptions};
use flowba::infrastructure::claude_stream::{
    diagnose_line, effort_line, interrupt_line, launch_args, model_line, parse_line,
    permission_line, permission_mode_line, user_message_line,
};

fn fixture() -> Vec<Vec<AgentEvent>> {
    include_str!("fixtures/claude_stream.jsonl")
        .lines()
        .map(parse_line)
        .collect()
}

fn sid() -> SessionId {
    SessionId::new("s-1").unwrap()
}

#[test]
fn real_lines_become_events() {
    let lines = fixture();
    assert_eq!(lines[0], [AgentEvent::Started { session: sid() }]);
    assert_eq!(lines[1], [AgentEvent::Text("hola".into())]);
    assert!(matches!(
        &lines[2][..],
        [AgentEvent::ToolStarted { id, summary }] if id == "toolu_1" && summary.contains("spike.txt")
    ));
    match &lines[3][..] {
        [
            AgentEvent::PermissionAsked {
                request_id,
                tool,
                input,
                ..
            },
        ] => {
            assert_eq!(request_id, "req-1");
            assert_eq!(tool, "Write");
            assert!(input.contains("spike.txt"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        lines[4],
        [AgentEvent::ToolFinished {
            id: "toolu_1".into(),
            ok: true
        }]
    );
    assert_eq!(
        lines[5],
        [AgentEvent::ToolFinished {
            id: "toolu_1".into(),
            ok: false
        }]
    );
    assert_eq!(
        lines[6],
        [AgentEvent::TurnEnded {
            ok: true,
            interrupted: false
        }]
    );
    assert_eq!(
        lines[7],
        [AgentEvent::TurnEnded {
            ok: true,
            interrupted: true
        }]
    );
}

#[test]
fn noise_is_ignored() {
    for line in [
        "",
        "not json",
        r#"{"type":"system","subtype":"hook_started"}"#,
        r#"{"type":"rate_limit_event"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}"#,
    ] {
        assert!(parse_line(line).is_empty(), "{line}");
    }
}

#[test]
fn lines_written_to_claude_have_the_documented_shape() {
    let msg: serde_json::Value =
        serde_json::from_str(&user_message_line("hola \"mundo\"")).unwrap();
    assert_eq!(msg["type"], "user");
    assert_eq!(msg["message"]["content"], "hola \"mundo\"");

    let input = r#"{"file_path":"a.txt"}"#;
    let allow: serde_json::Value =
        serde_json::from_str(&permission_line("r1", PermissionAnswer::Allow, input, "[]")).unwrap();
    assert_eq!(allow["type"], "control_response");
    assert_eq!(allow["response"]["request_id"], "r1");
    assert_eq!(allow["response"]["response"]["behavior"], "allow");
    assert_eq!(
        allow["response"]["response"]["updatedInput"]["file_path"],
        "a.txt"
    );

    let deny: serde_json::Value =
        serde_json::from_str(&permission_line("r1", PermissionAnswer::Deny, input, "[]")).unwrap();
    assert_eq!(deny["response"]["response"]["behavior"], "deny");
}

#[test]
fn a_live_session_follows_its_turn() {
    let mut s = LiveState::default();
    assert!(!s.busy);

    s.begin_turn();
    assert!(s.busy);
    for event in fixture().into_iter().take(4).flatten() {
        s.apply(&event);
    }
    assert_eq!(s.session, Some(sid()));
    assert_eq!(s.text, "hola");
    assert_eq!(s.tool.as_ref().map(|t| t.0.as_str()), Some("toolu_1"));
    assert_eq!(
        s.permission.as_ref().map(|p| p.request_id.as_str()),
        Some("req-1")
    );

    s.apply(&AgentEvent::ToolFinished {
        id: "toolu_1".into(),
        ok: true,
    });
    assert!(s.tool.is_none());

    s.apply(&AgentEvent::TurnEnded {
        ok: true,
        interrupted: false,
    });
    assert!(!s.busy && s.permission.is_none() && !s.failed);
    assert_eq!(s.text, "hola", "the answer stays readable after the turn");

    s.begin_turn();
    assert_eq!(s.text, "", "a new turn starts a new answer");

    s.apply(&AgentEvent::Exited);
    assert!(s.ended && !s.busy);
}

#[test]
fn a_failed_turn_is_marked() {
    let mut s = LiveState::default();
    s.begin_turn();
    s.apply(&AgentEvent::TurnEnded {
        ok: false,
        interrupted: false,
    });
    assert!(s.failed);
}

#[test]
fn allowing_always_hands_back_what_claude_offered() {
    let offered = r#"[{"type":"setMode","mode":"acceptEdits","destination":"session"}]"#;
    let line: serde_json::Value = serde_json::from_str(&permission_line(
        "r1",
        PermissionAnswer::AllowAlways,
        r#"{"file_path":"a.txt"}"#,
        offered,
    ))
    .unwrap();
    let answer = &line["response"]["response"];
    assert_eq!(answer["behavior"], "allow");
    assert_eq!(answer["updatedPermissions"][0]["mode"], "acceptEdits");
}

#[test]
fn interrupt_is_a_control_request() {
    let line: serde_json::Value = serde_json::from_str(&interrupt_line("i1")).unwrap();
    assert_eq!(line["type"], "control_request");
    assert_eq!(line["request_id"], "i1");
    assert_eq!(line["request"]["subtype"], "interrupt");
}

#[test]
fn the_real_permission_request_offers_allow_always() {
    let ask = fixture().into_iter().flatten().find_map(|e| match e {
        AgentEvent::PermissionAsked { suggestions, .. } => Some(suggestions),
        _ => None,
    });
    let mut s = LiveState::default();
    s.apply(&AgentEvent::PermissionAsked {
        request_id: "r".into(),
        tool: "Write".into(),
        summary: "x".into(),
        input: "{}".into(),
        suggestions: ask.unwrap(),
    });
    assert!(s.permission.unwrap().can_allow_always());
    let mut none = LiveState::default();
    none.apply(&AgentEvent::PermissionAsked {
        request_id: "r".into(),
        tool: "Bash".into(),
        summary: "x".into(),
        input: "{}".into(),
        suggestions: "[]".into(),
    });
    assert!(!none.permission.unwrap().can_allow_always());
}

#[test]
fn an_interrupted_turn_leaves_the_session_ready() {
    let mut s = LiveState::default();
    s.begin_turn();
    s.apply(&AgentEvent::Text("a medias".into()));
    s.apply(&AgentEvent::TurnEnded {
        ok: true,
        interrupted: true,
    });
    assert!(!s.busy && !s.ended && !s.failed);
    assert_eq!(s.text, "a medias");
}

#[test]
fn lines_worth_logging_are_explained() {
    assert_eq!(diagnose_line(""), None);
    assert_eq!(
        diagnose_line(r#"{"type":"system","subtype":"hook_started"}"#),
        None,
        "ignored on purpose"
    );
    assert_eq!(
        diagnose_line("Error: not logged in").as_deref(),
        Some("unreadable output: Error: not logged in")
    );
    let refused = r#"{"type":"control_response","response":{"subtype":"error","request_id":"flowba-interrupt-1","error":"no turn"}}"#;
    assert_eq!(
        diagnose_line(refused).as_deref(),
        Some("control request flowba-interrupt-1 failed: no turn")
    );
    let failed = r#"{"type":"result","is_error":true,"result":"API overloaded"}"#;
    assert_eq!(
        diagnose_line(failed).as_deref(),
        Some("turn failed: API overloaded")
    );
    let long = "x".repeat(400);
    let clipped = diagnose_line(&long).unwrap();
    assert!(clipped.ends_with('…'));
    assert_eq!(clipped.chars().count(), "unreadable output: ".len() + 301);
}

#[test]
fn claude_starts_with_the_session_options() {
    let options = SessionOptions {
        model: "opus".into(),
        effort: "high".into(),
        mode: "plan".into(),
    };
    let args = launch_args(Some(&sid()), &options).join(" ");
    assert!(args.starts_with("-p --input-format stream-json --output-format stream-json"));
    assert!(args.contains("--permission-prompt-tool stdio"));
    assert!(args.contains("--permission-mode plan"));
    assert!(args.contains("--model opus"));
    assert!(args.contains("--effort high"));
    assert!(args.ends_with(&format!("--resume {}", sid().as_str())));

    // Claude's own defaults: no --model, no --effort.
    let plain = launch_args(None, &SessionOptions::default()).join(" ");
    assert!(plain.contains("--permission-mode default"));
    assert!(!plain.contains("--model"));
    assert!(!plain.contains("--effort"));
    assert!(!plain.contains("--resume"));

    // Values Flowba does not offer never reach the command line.
    let odd = SessionOptions {
        model: "gpt".into(),
        effort: "extreme".into(),
        mode: "bypassPermissions".into(),
    };
    let odd = launch_args(None, &odd).join(" ");
    assert!(odd.contains("--permission-mode default"), "{odd}");
    assert!(!odd.contains("gpt") && !odd.contains("extreme"), "{odd}");
}

#[test]
fn option_changes_are_control_requests() {
    let mode: serde_json::Value =
        serde_json::from_str(&permission_mode_line("m1", "auto")).unwrap();
    assert_eq!(mode["type"], "control_request");
    assert_eq!(mode["request_id"], "m1");
    assert_eq!(mode["request"]["subtype"], "set_permission_mode");
    assert_eq!(mode["request"]["mode"], "auto");

    let model: serde_json::Value = serde_json::from_str(&model_line("m2", "fable")).unwrap();
    assert_eq!(model["request"]["subtype"], "set_model");
    assert_eq!(model["request"]["model"], "fable");

    let effort: serde_json::Value = serde_json::from_str(&effort_line("m3", "xhigh")).unwrap();
    assert_eq!(effort["request"]["subtype"], "apply_flag_settings");
    assert_eq!(effort["request"]["settings"]["effortLevel"], "xhigh");
    let reset: serde_json::Value = serde_json::from_str(&effort_line("m4", "")).unwrap();
    assert!(reset["request"]["settings"]["effortLevel"].is_null());
}

#[test]
fn claude_reports_its_own_mode_changes() {
    let line = r#"{"type":"system","subtype":"status","status":null,"permissionMode":"acceptEdits","session_id":"s"}"#;
    assert_eq!(
        parse_line(line),
        vec![AgentEvent::ModeChanged {
            mode: "acceptEdits".into()
        }]
    );
    let no_mode = r#"{"type":"system","subtype":"status","status":"compacting"}"#;
    assert!(parse_line(no_mode).is_empty());
}
