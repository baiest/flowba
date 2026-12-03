//! Claude Code's stream-json as events, and what a live session shows.

use flowba::application::live::LiveState;
use flowba::domain::{AgentEvent, SessionId};
use flowba::infrastructure::claude_stream::{parse_line, permission_line, user_message_line};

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
        serde_json::from_str(&permission_line("r1", true, input)).unwrap();
    assert_eq!(allow["type"], "control_response");
    assert_eq!(allow["response"]["request_id"], "r1");
    assert_eq!(allow["response"]["response"]["behavior"], "allow");
    assert_eq!(
        allow["response"]["response"]["updatedInput"]["file_path"],
        "a.txt"
    );

    let deny: serde_json::Value =
        serde_json::from_str(&permission_line("r1", false, input)).unwrap();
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
