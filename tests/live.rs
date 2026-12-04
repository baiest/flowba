//! Claude Code's stream-json as events, and what a live session shows.

use flowba::application::live::{LiveState, SubagentStatus};
use flowba::application::plan::StepStatus;
use flowba::application::timeline::Timeline;
use flowba::domain::{AgentEvent, PermissionAnswer, SessionId, SessionOptions};
use flowba::infrastructure::claude_stream::{
    PLAN_TOOLS_ENV, StreamReader, diagnose_line, effort_line, interrupt_line, launch_args,
    launch_env, model_line, parse_line, permission_line, permission_mode_line, user_message_line,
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
    assert_eq!(s.permission().map(|p| p.request_id.as_str()), Some("req-1"));

    s.apply(&AgentEvent::ToolFinished {
        id: "toolu_1".into(),
        ok: true,
    });
    assert!(s.tool.is_none());

    s.apply(&AgentEvent::TurnEnded {
        ok: true,
        interrupted: false,
    });
    assert!(!s.busy && s.permission().is_none() && !s.failed);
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
        tool_use_id: String::new(),
        tool: "Write".into(),
        summary: "x".into(),
        input: "{}".into(),
        suggestions: ask.unwrap(),
    });
    assert!(s.permission().unwrap().can_allow_always());
    let mut none = LiveState::default();
    none.apply(&AgentEvent::PermissionAsked {
        request_id: "r".into(),
        tool_use_id: String::new(),
        tool: "Bash".into(),
        summary: "x".into(),
        input: "{}".into(),
        suggestions: "[]".into(),
    });
    assert!(!none.permission().unwrap().can_allow_always());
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
    let args = launch_args(Some(&sid()), &options, false).join(" ");
    assert!(args.starts_with("-p --input-format stream-json --output-format stream-json"));
    assert!(args.contains("--permission-prompt-tool stdio"));
    assert!(args.contains("--permission-mode plan"));
    assert!(args.contains("--model opus"));
    assert!(args.contains("--effort high"));
    assert!(args.ends_with(&format!("--resume {}", sid().as_str())));

    // Claude's own defaults: no --model, no --effort.
    let plain = launch_args(None, &SessionOptions::default(), false).join(" ");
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
    let odd = launch_args(None, &odd, false).join(" ");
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

fn subagent_fixture() -> Vec<Vec<AgentEvent>> {
    include_str!("fixtures/claude_subagent.jsonl")
        .lines()
        .map(parse_line)
        .collect()
}

const AGENT: &str = "toolu_01BqwF4Sik3YJNfZRCw4asV5";

#[test]
fn a_real_subagent_becomes_its_own_events() {
    let lines = subagent_fixture();
    assert!(matches!(&lines[0][..], [AgentEvent::ToolStarted { id, .. }] if id == AGENT));
    assert_eq!(
        lines[1],
        [AgentEvent::SubagentStarted {
            id: AGENT.into(),
            description: "count files".into(),
            kind: "general-purpose".into(),
        }]
    );
    assert_eq!(
        lines[4],
        [AgentEvent::SubagentTool {
            id: AGENT.into(),
            tool_use_id: "toolu_016aXZcBEXV8ntgLf675M1jQ".into(),
        }]
    );
    assert!(matches!(
        &lines[5][..],
        [AgentEvent::SubagentProgress { id, activity, tool_uses: 1, .. }]
            if id == AGENT && activity == "Finding *"
    ));
    assert!(
        lines[6].is_empty(),
        "its tool results stay out of the main view"
    );
    assert_eq!(
        lines[7],
        [AgentEvent::SubagentText {
            id: AGENT.into(),
            text: "2".into(),
        }]
    );
    assert_eq!(
        lines[8],
        [AgentEvent::SubagentFinished {
            id: AGENT.into(),
            ok: true,
            summary: "2".into(),
        }]
    );
}

#[test]
fn a_subagent_card_follows_it_without_mixing_into_the_main_answer() {
    let mut s = LiveState::default();
    s.begin_turn();
    for event in subagent_fixture().iter().flatten() {
        s.apply(event);
    }
    assert_eq!(s.subagents.len(), 1);
    let agent = &s.subagents[0];
    assert_eq!(agent.description, "count files");
    assert_eq!(agent.status, SubagentStatus::Done);
    assert_eq!(agent.tool_uses, 1);
    assert_eq!(agent.last_text, "2");
    assert_eq!(agent.summary, "2");
    assert_eq!(s.running_subagents(), 0);
    assert!(!s.text.contains("Finding"), "{}", s.text);

    // The next message starts clean.
    s.begin_turn();
    assert!(s.subagents.is_empty());
}

#[test]
fn permission_requests_wait_in_line_and_name_the_subagent() {
    let ask = |request: &str, tool_use: &str| AgentEvent::PermissionAsked {
        request_id: request.into(),
        tool_use_id: tool_use.into(),
        tool: "Bash".into(),
        summary: format!("Bash: {request}"),
        input: "{}".into(),
        suggestions: "[]".into(),
    };
    let mut s = LiveState::default();
    s.begin_turn();
    s.apply(&AgentEvent::SubagentStarted {
        id: "a1".into(),
        description: "tests".into(),
        kind: "general-purpose".into(),
    });
    s.apply(&AgentEvent::SubagentTool {
        id: "a1".into(),
        tool_use_id: "t9".into(),
    });
    s.apply(&ask("r1", "t1"));
    s.apply(&ask("r2", "t9"));

    let first = s.permission().unwrap();
    assert_eq!(first.request_id, "r1", "oldest first");
    assert_eq!(first.subagent, None, "the main agent");
    assert_eq!(s.take_permission().unwrap().request_id, "r1");
    let second = s.permission().unwrap();
    assert_eq!(second.request_id, "r2", "not lost behind the first");
    assert_eq!(second.subagent.as_deref(), Some("tests"));

    // A turn that ends while a sub-agent still waits keeps its request.
    s.apply(&AgentEvent::TurnEnded {
        ok: true,
        interrupted: false,
    });
    assert!(s.permission().is_some());
}

#[test]
fn a_turn_claude_starts_by_itself_replaces_the_last_answer() {
    let mut s = LiveState::default();
    s.begin_turn();
    s.apply(&AgentEvent::Text("Subagent still running.".into()));
    s.apply(&AgentEvent::TurnEnded {
        ok: true,
        interrupted: false,
    });
    assert!(!s.busy);
    // The background sub-agent finished: Claude answers again on its own.
    s.apply(&AgentEvent::Text("Two.".into()));
    assert!(s.busy);
    assert_eq!(s.text, "Two.");
}

#[test]
fn sessions_in_a_repository_are_told_to_branch_before_changing_code() {
    use flowba::infrastructure::claude_stream::ISOLATION_PROMPT;
    let args = launch_args(None, &SessionOptions::default(), true);
    let at = args
        .iter()
        .position(|a| a == "--append-system-prompt")
        .expect("isolation prompt");
    assert_eq!(args[at + 1], ISOLATION_PROMPT);
    assert!(ISOLATION_PROMPT.contains("EnterWorktree"));
    assert!(
        !launch_args(None, &SessionOptions::default(), false)
            .contains(&"--append-system-prompt".to_string())
    );
}

#[test]
fn entering_a_worktree_is_reported_with_its_folder_and_branch() {
    // Shape of a real EnterWorktree result (claude 2.1.336), paths shortened.
    let line = serde_json::json!({
        "type": "user",
        "parent_tool_use_id": null,
        "session_id": "8da571dd-f360-44ec-8c11-b09e3eebc4c5",
        "message": {"role": "user", "content": [{
            "type": "tool_result",
            "tool_use_id": "toolu_1",
            "content": r"Created worktree at C:\dev\app\.claude\worktrees\arreglar-login on branch worktree-arreglar-login."
        }]},
        "tool_use_result": {
            "worktreePath": r"C:\dev\app\.claude\worktrees\arreglar-login",
            "worktreeBranch": "worktree-arreglar-login",
            "message": "Created worktree…"
        }
    })
    .to_string();
    assert_eq!(
        parse_line(&line),
        vec![
            AgentEvent::ToolFinished {
                id: "toolu_1".into(),
                ok: true
            },
            AgentEvent::WorktreeEntered {
                path: r"C:\dev\app\.claude\worktrees\arreglar-login".into(),
                branch: "worktree-arreglar-login".into(),
            },
        ]
    );
}

#[test]
fn headless_claude_is_given_the_step_list_tools() {
    // `-p` leaves TaskCreate/TaskUpdate out; the variable brings them back
    // and keeps Claude's default tool set (no `--tools` list to maintain).
    assert_eq!(
        launch_env(|_| false),
        [("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")]
    );
    assert_eq!(PLAN_TOOLS_ENV, "CLAUDE_CODE_ENABLE_TODO_TOOLS");
    // A value the person set themselves wins.
    assert!(launch_env(|key| key == PLAN_TOOLS_ENV).is_empty());
    let args = launch_args(None, &SessionOptions::default(), true);
    assert!(
        !args.iter().any(|a| a == "--tools" || a == "--allowedTools"),
        "{args:?}"
    );
}

#[test]
fn plan_tool_calls_come_out_of_the_stream_with_their_result() {
    // Recorded from a real `claude -p` run with the step-list tools on, plus
    // a refused call and a sub-agent's own step.
    let mut reader = StreamReader::default();
    let done: Vec<(String, String, String, Option<String>)> =
        include_str!("fixtures/claude_plan.jsonl")
            .lines()
            .flat_map(|line| reader.read(line))
            .filter_map(|e| match e {
                AgentEvent::PlanToolDone {
                    id,
                    tool,
                    input,
                    response,
                } => Some((id, tool, input, response)),
                _ => None,
            })
            .collect();
    let tools: Vec<&str> = done.iter().map(|(_, t, _, _)| t.as_str()).collect();
    assert_eq!(
        tools,
        ["TaskCreate", "TaskCreate", "TaskUpdate", "TaskUpdate"],
        "no ToolSearch, no refused call, no sub-agent step"
    );
    let first: serde_json::Value = serde_json::from_str(done[0].3.as_deref().unwrap()).unwrap();
    assert_eq!(first["task"]["id"], "1");

    // Applied to the timeline, they make the card's plan.
    let mut timeline = Timeline::default();
    let session = SessionId::new("46ca216a-75fe-4e5c-ae50-3ff1204cb85e").unwrap();
    for (id, tool, input, response) in &done {
        let json = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap();
        timeline.apply_plan_call(
            &session,
            Some(id),
            tool,
            &json(input),
            response.as_deref().map(json).as_ref(),
        );
    }
    let steps: Vec<(&str, StepStatus)> = timeline
        .plan(&session)
        .expect("plan")
        .steps
        .iter()
        .map(|s| (s.text.as_str(), s.status))
        .collect();
    assert_eq!(
        steps,
        [
            ("Create a.txt", StepStatus::Done),
            ("Create b.txt", StepStatus::Pending)
        ]
    );
}

#[test]
fn a_line_with_several_results_gives_no_structured_result() {
    // `tool_use_result` belongs to one call; with two it is not used.
    let mut reader = StreamReader::default();
    reader.read(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"TaskUpdate","input":{"taskId":"1","status":"completed"}},{"type":"tool_use","id":"b","name":"TaskUpdate","input":{"taskId":"2","status":"in_progress"}}]},"parent_tool_use_id":null}"#);
    let events = reader.read(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"ok"},{"type":"tool_result","tool_use_id":"b","content":"ok"}]},"parent_tool_use_id":null,"tool_use_result":{"success":true,"taskId":"1"}}"#);
    let plan: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::PlanToolDone { id, response, .. } => Some((id.as_str(), response.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(plan, [("a", None), ("b", None)]);
}
