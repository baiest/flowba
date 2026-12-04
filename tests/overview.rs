//! The session list: one card each, what needs the human first, searchable.

mod common;

use flowba::application::normalize::normalize;
use flowba::application::overview::{
    Activity, ActivitySummary, FinishNotifier, Need, activity_text_es, apply_worktrees,
    build_cards, filter_cards, is_injected, plain_text, same_folder, summarize_latest_turn,
};
use flowba::application::timeline::Timeline;
use flowba::domain::{
    AttentionId, AttentionItem, AttentionKind, Event, EventId, Session, SessionDigest, SessionId,
    SessionStatus, Worktree,
};
use serde_json::json;

const T0: i64 = 1_764_758_400_000;
const NOW: i64 = T0 + 600_000;

fn sid(s: &str) -> SessionId {
    SessionId::new(s).unwrap()
}

fn session(id: &str, project: &str, status: SessionStatus, last: i64) -> Session {
    Session {
        id: sid(id),
        cwd: format!("C:\\dev\\{project}"),
        project: project.into(),
        status,
        started_at: T0,
        last_event_at: last,
        ended_at: None,
        digest: SessionDigest::default(),
    }
}

fn with_message(mut s: Session, message: &str, at: i64, seen: Option<i64>) -> Session {
    s.digest.last_message = Some(message.into());
    s.digest.last_message_at = Some(at);
    s.digest.seen_at = seen;
    s
}

fn attention(
    session: &str,
    kind: AttentionKind,
    message: &str,
    resolved: Option<i64>,
) -> AttentionItem {
    AttentionItem {
        id: AttentionId(1),
        session_id: sid(session),
        event_id: EventId(1),
        kind,
        message: message.into(),
        created_at: T0,
        resolved_at: resolved,
    }
}

fn card_of<'a>(
    cards: &'a [flowba::application::overview::SessionCard],
    id: &str,
) -> &'a flowba::application::overview::SessionCard {
    cards.iter().find(|c| c.id.as_str() == id).unwrap()
}

#[test]
fn what_needs_the_human_comes_first_then_by_recency() {
    let sessions = [
        session("idle", "a", SessionStatus::Waiting, T0 + 500_000),
        session("work", "b", SessionStatus::Active, T0 + 400_000),
        with_message(
            session("fin", "c", SessionStatus::Waiting, T0 + 100_000),
            "listo",
            T0 + 100_000,
            None,
        ),
        session("ask", "d", SessionStatus::Waiting, T0 + 50_000),
        session("closed", "e", SessionStatus::Done, T0 + 550_000),
    ];
    let items = [attention(
        "ask",
        AttentionKind::Permission,
        "Solicita permiso · Bash: rm x",
        None,
    )];

    let cards = build_cards(&sessions, &Timeline::default(), &items, NOW);
    let order: Vec<&str> = cards.iter().map(|c| c.id.as_str()).collect();
    // needs you, finished unseen, working, then idle (most recent first)
    assert_eq!(order, ["ask", "fin", "work", "closed", "idle"]);
    assert_eq!(card_of(&cards, "ask").need, Need::WaitsForYou);
    assert_eq!(card_of(&cards, "fin").need, Need::FinishedUnseen);
    assert_eq!(card_of(&cards, "work").need, Need::Working);
}

#[test]
fn headlines_say_what_each_session_needs() {
    let sessions = [
        session("ask", "api", SessionStatus::Waiting, T0),
        session("stuck", "api", SessionStatus::Error, T0),
        with_message(
            session("fin", "api", SessionStatus::Waiting, T0),
            "\n  Listo: 3 archivos.\nDetalle largo",
            T0,
            Some(T0 - 1),
        ),
        with_message(
            session("seen", "api", SessionStatus::Waiting, T0),
            "Hecho",
            T0,
            Some(T0 + 1),
        ),
        session("pause", "api", SessionStatus::Waiting, T0),
        session("closed", "api", SessionStatus::Done, T0),
        with_message(
            session("closed-said", "api", SessionStatus::Done, T0),
            "Abrí [el PR #24](https://x/pull/24) con **todo** en `develop`",
            T0,
            Some(T0 + 1),
        ),
    ];
    let items = [
        attention(
            "ask",
            AttentionKind::Permission,
            "Solicita permiso · Bash: ls",
            None,
        ),
        attention("stuck", AttentionKind::Blocked, "npm test falló", None),
    ];
    let cards = build_cards(&sessions, &Timeline::default(), &items, NOW);

    assert_eq!(
        card_of(&cards, "ask").headline,
        "Te espera: Solicita permiso · Bash: ls"
    );
    assert_eq!(
        card_of(&cards, "stuck").headline,
        "Bloqueada: npm test falló"
    );
    assert_eq!(
        card_of(&cards, "fin").headline,
        "Terminó: Listo: 3 archivos."
    );
    assert_eq!(card_of(&cards, "seen").headline, "Lista · Hecho");
    assert_eq!(card_of(&cards, "pause").headline, "En pausa");
    // The activity line says it is closed; the headline keeps what it left.
    assert_eq!(card_of(&cards, "closed").headline, "");
    assert_eq!(
        card_of(&cards, "closed-said").headline,
        "Abrí el PR #24 con todo en develop",
        "markdown read as plain text"
    );
}

#[test]
fn a_working_session_shows_its_latest_activity() {
    let mut timeline = Timeline::default();
    let mut id = 0;
    for raw in [
        common::pre_edit("w", "t1", "src/a.rs"),
        common::pre_bash("w", "t2", "cargo test"),
    ] {
        id += 1;
        timeline.apply(&Event {
            id: EventId(id),
            data: normalize(&raw, T0 + id * 1_000).unwrap(),
        });
    }
    let sessions = [session("w", "api", SessionStatus::Active, T0 + 2_000)];
    let cards = build_cards(&sessions, &timeline, &[], NOW);
    assert_eq!(cards[0].activity, Activity::Running);
    assert_eq!(cards[0].doing_object.as_deref(), Some("cargo test"));
    // Started at T0 + 2 s, now is T0 + 10 min.
    assert_eq!(cards[0].doing_for, Some(598_000));
    assert_eq!(cards[0].headline, "", "the doing line says it all");
}

#[test]
fn a_card_says_what_was_asked_and_where_the_plan_is() {
    let mut timeline = Timeline::default();
    let todos: Vec<_> = (1..=6)
        .map(|n| {
            let status = match n {
                1 | 2 => "completed",
                3 => "in_progress",
                _ => "pending",
            };
            json!({"content": format!("Paso {n}"), "status": status, "activeForm": "x"})
        })
        .collect();
    for (id, raw) in [
        common::prompt("p", "Arregla el login\ny los tests"),
        common::post_tool("p", "t1", "TodoWrite", json!({"todos": todos}), json!({})),
    ]
    .iter()
    .enumerate()
    {
        let id = i64::try_from(id).unwrap() + 1;
        timeline.apply(&Event {
            id: EventId(id),
            data: normalize(raw, T0 + id * 1_000).unwrap(),
        });
    }
    let sessions = [session("p", "api", SessionStatus::Active, T0 + 2_000)];
    let card = &build_cards(&sessions, &timeline, &[], NOW)[0];
    assert_eq!(card.asked.as_deref(), Some("Arregla el login"));
    assert_eq!((card.plan_done, card.plan_total), (2, 6));
    let shown: Vec<_> = card.steps.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(shown, ["Paso 2", "Paso 3", "Paso 4", "Paso 5"]);
}

#[test]
fn resolved_items_do_not_make_a_session_wait() {
    let sessions = [session("s", "api", SessionStatus::Waiting, T0)];
    let items = [attention("s", AttentionKind::Input, "x", Some(T0 + 1))];
    let cards = build_cards(&sessions, &Timeline::default(), &items, NOW);
    assert_eq!(cards[0].need, Need::Idle);
    assert_eq!(cards[0].pending, 0);
}

#[test]
fn pending_items_are_counted_and_the_title_falls_back() {
    let mut titled = session("t", "api", SessionStatus::Waiting, T0);
    titled.digest.title = Some("Arreglar login".into());
    let sessions = [
        titled,
        session("abcdefghijkl", "api", SessionStatus::Waiting, T0 - 1),
    ];
    let items = [
        attention("t", AttentionKind::Permission, "a", None),
        attention("t", AttentionKind::Input, "b", None),
    ];
    let cards = build_cards(&sessions, &Timeline::default(), &items, NOW);
    assert_eq!(card_of(&cards, "t").title, "Arreglar login");
    assert_eq!(card_of(&cards, "t").pending, 2);
    assert_eq!(card_of(&cards, "abcdefghijkl").title, "sesión abcdefgh");
    assert_eq!(card_of(&cards, "t").ago, "hace 10 min");
}

#[test]
fn search_ignores_case_and_accents_and_needs_every_word() {
    let mut a = session("a", "loyall", SessionStatus::Waiting, T0);
    a.digest.title = Some("Revisar sesión de pagos".into());
    let b = session("b", "flowba", SessionStatus::Waiting, T0 - 1);
    let cards = build_cards(&[a, b], &Timeline::default(), &[], NOW);

    let ids = |q: &str| -> Vec<String> {
        filter_cards(&cards, q)
            .iter()
            .map(|c| c.id.as_str().to_string())
            .collect()
    };
    assert_eq!(ids("SESION pagos"), ["a"]);
    assert_eq!(ids("flowba"), ["b"]);
    assert_eq!(ids("loyall flowba"), Vec::<String>::new());
    assert_eq!(ids("   "), ["a", "b"]);
    assert_eq!(ids(""), ["a", "b"]);
}

#[test]
fn the_latest_turn_is_summarised() {
    let mut timeline = Timeline::default();
    let mut id = 0;
    let raws = [
        common::prompt("s", "viejo"),
        common::pre_edit("s", "o1", "src/old.rs"),
        common::prompt("s", "nuevo"),
        common::pre_edit("s", "e1", "src/a.rs"),
        common::pre_edit("s", "e2", "src/a.rs"),
        common::pre_edit("s", "e3", "src/b.rs"),
        common::pre_bash("s", "b1", "cargo test"),
        common::bash_failure("s", "b1", "cargo test", "falló"),
    ];
    for raw in raws {
        id += 1;
        timeline.apply(&Event {
            id: EventId(id),
            data: normalize(&raw, T0 + id * 1_000).unwrap(),
        });
    }
    let s = summarize_latest_turn(&timeline, &sid("s"));
    assert_eq!(
        s.files_edited, 2,
        "src/a.rs twice counts once; the old turn is not included"
    );
    assert_eq!(s.commands, 1);
    assert_eq!(s.errors, 1);
}

#[test]
fn activity_text_skips_zeros_and_pluralises() {
    let full = ActivitySummary {
        files_edited: 12,
        commands: 1,
        reads: 3,
        errors: 2,
    };
    assert_eq!(
        activity_text_es(&full),
        "12 archivos editados · 1 comando · 3 archivos leídos · 2 errores"
    );
    let one = ActivitySummary {
        files_edited: 1,
        ..Default::default()
    };
    assert_eq!(activity_text_es(&one), "1 archivo editado");
    assert_eq!(activity_text_es(&ActivitySummary::default()), "");
}

fn timeline_with_prompt(session_id: &str, at: i64) -> Timeline {
    let mut timeline = Timeline::default();
    timeline.apply(&Event {
        id: EventId(1),
        data: normalize(&common::prompt(session_id, "haz algo"), at).unwrap(),
    });
    timeline
}

fn finished(id: &str, at: i64) -> Session {
    with_message(
        session(id, "api", SessionStatus::Waiting, at),
        "listo",
        at,
        None,
    )
}

#[test]
fn a_long_turn_that_ends_is_announced_once() {
    let timeline = timeline_with_prompt("s", T0);
    let mut notifier = FinishNotifier::default();
    let working = [session("s", "api", SessionStatus::Active, T0)];
    assert!(
        notifier
            .observe(&build_cards(&working, &timeline, &[], NOW), &timeline, 30)
            .is_empty()
    );

    let done = [finished("s", T0 + 60_000)];
    let cards = build_cards(&done, &timeline, &[], NOW);
    let first = notifier.observe(&cards, &timeline, 30);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].took_secs, Some(60));
    assert!(
        notifier.observe(&cards, &timeline, 30).is_empty(),
        "the same turn is not announced twice"
    );
}

#[test]
fn short_turns_and_turns_from_before_opening_do_not_nag() {
    let timeline = timeline_with_prompt("s", T0);
    let mut notifier = FinishNotifier::default();
    // Already finished when Flowba opened: learned, not announced.
    let old = [finished("s", T0 + 90_000)];
    assert!(
        notifier
            .observe(&build_cards(&old, &timeline, &[], NOW), &timeline, 30)
            .is_empty()
    );

    // A new turn that took 5 s.
    let mut timeline = timeline;
    timeline.apply(&Event {
        id: EventId(2),
        data: normalize(&common::prompt("s", "otra"), T0 + 100_000).unwrap(),
    });
    let quick = [finished("s", T0 + 105_000)];
    assert!(
        notifier
            .observe(&build_cards(&quick, &timeline, &[], NOW), &timeline, 30)
            .is_empty()
    );
}

#[test]
fn a_turn_already_seen_is_not_announced() {
    let timeline = timeline_with_prompt("s", T0);
    let mut notifier = FinishNotifier::default();
    let working = [session("s", "api", SessionStatus::Active, T0)];
    notifier.observe(&build_cards(&working, &timeline, &[], NOW), &timeline, 30);
    let seen = [with_message(
        session("s", "api", SessionStatus::Waiting, T0 + 60_000),
        "listo",
        T0 + 60_000,
        Some(T0 + 61_000),
    )];
    assert!(
        notifier
            .observe(&build_cards(&seen, &timeline, &[], NOW), &timeline, 30)
            .is_empty()
    );
}

fn activity_of_session(
    status: SessionStatus,
    raws: &[String],
    items: &[AttentionItem],
) -> Activity {
    let mut timeline = Timeline::default();
    for (i, raw) in raws.iter().enumerate() {
        timeline.apply(&Event {
            id: EventId(i as i64 + 1),
            data: normalize(raw, T0 + i as i64 * 1000).unwrap(),
        });
    }
    let sessions = [session("s", "api", status, T0)];
    build_cards(&sessions, &timeline, items, NOW)[0].activity
}

#[test]
fn a_card_shows_what_the_session_is_doing_as_one_icon() {
    let working = SessionStatus::Active;
    let edit = vec![
        common::prompt("s", "x"),
        common::pre_edit("s", "e1", "a.rs"),
    ];
    let bash = vec![common::prompt("s", "x"), common::pre_bash("s", "b1", "ls")];
    let nothing_yet = vec![common::prompt("s", "x")];
    assert_eq!(activity_of_session(working, &edit, &[]), Activity::Editing);
    assert_eq!(activity_of_session(working, &bash, &[]), Activity::Running);
    assert_eq!(
        activity_of_session(working, &nothing_yet, &[]),
        Activity::Thinking
    );
    assert_eq!(
        activity_of_session(SessionStatus::Error, &bash, &[]),
        Activity::Error
    );

    let ask = attention("s", AttentionKind::Permission, "x", None);
    let blocked = attention("s", AttentionKind::Blocked, "x", None);
    assert_eq!(
        activity_of_session(SessionStatus::Waiting, &bash, &[ask]),
        Activity::Waiting
    );
    assert_eq!(
        activity_of_session(SessionStatus::Waiting, &bash, &[blocked]),
        Activity::Error
    );
    assert_eq!(
        activity_of_session(SessionStatus::Waiting, &bash, &[]),
        Activity::Idle
    );
    assert_eq!(Activity::Editing.label_es(), "Editando");
}

#[test]
fn a_session_in_a_worktree_stays_under_its_project_with_its_branch() {
    let main = session("main", "app", SessionStatus::Done, T0 + 2);
    let mut isolated = session("iso", "app", SessionStatus::Done, T0 + 1);
    isolated.cwd = r"C:\Users\me\flowba\worktrees\app-1a2b\20261204-1530".into();
    isolated.project = "20261204-1530".into();
    let mut cards = build_cards(&[main, isolated], &Timeline::default(), &[], NOW);
    let worktree = Worktree {
        // git spells it with forward slashes.
        repo_root: "C:/dev/app".into(),
        path: "C:/Users/me/flowba/worktrees/app-1a2b/20261204-1530".into(),
        branch: "flowba/20261204-1530".into(),
        base: "main".into(),
    };
    apply_worktrees(&mut cards, &[(sid("iso"), worktree)]);

    let iso = card_of(&cards, "iso");
    let main = card_of(&cards, "main");
    assert_eq!(iso.group, main.group, "same folder in the sidebar");
    assert_eq!(iso.project, "app");
    assert_eq!(iso.branch.as_deref(), Some("flowba/20261204-1530"));
    assert_eq!(main.branch, None);
}

#[test]
fn folders_compare_across_slashes_and_trailing_separators() {
    assert!(same_folder("C:/dev/app", r"C:\dev\app\"));
    assert!(!same_folder("C:/dev/app", "C:/dev/app2"));
}

#[test]
fn prompts_the_person_did_not_type_are_not_what_they_asked() {
    assert!(is_injected(
        "<task-notification>
<task-id>x</task-id>"
    ));
    assert!(is_injected("  <system-reminder>hi</system-reminder>"));
    assert!(is_injected("<command-name>/compact</command-name>"));
    assert!(is_injected("<side-sessions-event kind=\"x\">"));
    assert!(!is_injected("arregla el login"));
    assert!(!is_injected("< 3 errores"));
    assert!(!is_injected("<>"));

    let mut timeline = Timeline::default();
    for (id, text) in [
        (1, "Arregla el login"),
        (
            2,
            "<task-notification>
<status>completed</status>",
        ),
        (
            3,
            "<system-reminder>
note</system-reminder>",
        ),
    ] {
        timeline.apply(&Event {
            id: EventId(id),
            data: normalize(&common::prompt("s", text), T0 + id * 1_000).unwrap(),
        });
    }
    let mut s = session("s", "api", SessionStatus::Waiting, T0 + 3_000);
    s.digest.title = Some("Login".into());
    let card = &build_cards(&[s], &timeline, &[], NOW)[0];
    assert_eq!(card.asked.as_deref(), Some("Arregla el login"));
}

#[test]
fn plain_text_keeps_link_text_and_drops_marks() {
    assert_eq!(plain_text("ver [#24](https://x/24) ya"), "ver #24 ya");
    assert_eq!(plain_text("**ok** `cargo test`"), "ok cargo test");
    assert_eq!(plain_text("a [b] c [d](e"), "a [b] c [d](e");
}
