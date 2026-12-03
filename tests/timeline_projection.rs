//! The timeline is a pure projection of stored events: grouping, statuses and
//! "observed vs declared" are decided here, not in the UI.

mod common;

use flowba::application::normalize::normalize;
use flowba::application::timeline::{EntryKind, EntryStatus, Timeline};
use flowba::domain::{Event, EventId, Origin, SessionId};

const T0: i64 = 1_764_758_400_000;

/// Feeds raw payloads in order, one second apart, with increasing ids.
struct Feed {
    timeline: Timeline,
    next_id: i64,
}

impl Feed {
    fn new() -> Self {
        Self {
            timeline: Timeline::default(),
            next_id: 1,
        }
    }

    fn push(&mut self, raw: &str) -> bool {
        let id = self.next_id;
        self.next_id += 1;
        let event = Event {
            id: EventId(id),
            data: normalize(raw, T0 + id * 1_000).unwrap(),
        };
        self.timeline.apply(&event)
    }

    fn all(&mut self, raws: &[String]) {
        for raw in raws {
            self.push(raw);
        }
    }

    fn entries(&self) -> &[flowba::application::timeline::TimelineEntry] {
        self.timeline.entries()
    }
}

fn pre_read(session: &str, id: &str, file: &str) -> String {
    common::pre_edit(session, id, file).replace("\"Edit\"", "\"Read\"")
}

fn post_read(session: &str, id: &str, file: &str) -> String {
    pre_read(session, id, file).replace("PreToolUse", "PostToolUse")
}

#[test]
fn pre_and_post_of_one_tool_call_are_one_entry() {
    let mut f = Feed::new();
    f.push(&common::pre_bash("s1", "t1", "cargo test"));
    assert_eq!(f.entries()[0].status, EntryStatus::Running);

    f.push(&common::post_bash("s1", "t1", "cargo test", "ok 12 tests"));
    let e = &f.entries()[0];
    assert_eq!(f.entries().len(), 1);
    assert_eq!(e.kind, EntryKind::Tool);
    assert_eq!(e.status, EntryStatus::Done);
    assert_eq!(e.tool.as_deref(), Some("Bash"));
    assert_eq!(e.command.as_deref(), Some("cargo test"));
    assert_eq!(e.result.as_deref(), Some("ok 12 tests"));
    assert_eq!(e.count, 1);
    assert_eq!(e.origin, Origin::Observed);
    assert!(e.updated_at > e.started_at);
}

#[test]
fn failure_marks_the_tool_entry_failed() {
    let mut f = Feed::new();
    f.all(&[
        common::pre_bash("s1", "t1", "npx vitest"),
        common::bash_failure("s1", "t1", "npx vitest", "exit 1"),
    ]);
    assert_eq!(f.entries().len(), 1);
    assert_eq!(f.entries()[0].status, EntryStatus::Failed);
    assert_eq!(f.entries()[0].result.as_deref(), Some("exit 1"));
}

#[test]
fn consecutive_reads_of_a_session_are_grouped() {
    let mut f = Feed::new();
    f.all(&[
        pre_read("s1", "r1", "a.rs"),
        post_read("s1", "r1", "a.rs"),
        pre_read("s1", "r2", "b.rs"),
        // another session interleaving does not break the group
        common::prompt("s2", "hola"),
        pre_read("s1", "r3", "c.rs"),
    ]);
    let group = &f.entries()[0];
    assert_eq!(group.count, 3);
    assert_eq!(group.files, ["a.rs", "b.rs", "c.rs"]);
    assert_eq!(group.description, "Leyó 3 archivos");
    assert_eq!(
        group.status,
        EntryStatus::Running,
        "r2 and r3 still running"
    );

    f.push(&post_read("s1", "r2", "b.rs"));
    f.push(&post_read("s1", "r3", "c.rs"));
    assert_eq!(f.entries()[0].status, EntryStatus::Done);
    assert_eq!(f.entries().len(), 2, "group + the other session's prompt");
}

#[test]
fn different_tools_break_a_group() {
    let mut f = Feed::new();
    f.all(&[
        pre_read("s1", "r1", "a.rs"),
        post_read("s1", "r1", "a.rs"),
        common::pre_bash("s1", "b1", "ls"),
        common::post_bash("s1", "b1", "ls", "x"),
        pre_read("s1", "r2", "b.rs"),
    ]);
    assert_eq!(f.entries().len(), 3);
    assert!(f.entries().iter().all(|e| e.count == 1));
}

#[test]
fn a_failed_entry_never_absorbs_new_calls() {
    let mut f = Feed::new();
    f.all(&[
        pre_read("s1", "r1", "a.rs"),
        common::bash_failure("s1", "r1", "", "not found").replace("\"Bash\"", "\"Read\""),
        pre_read("s1", "r2", "b.rs"),
    ]);
    assert_eq!(f.entries().len(), 2);
}

#[test]
fn repeated_edits_to_one_file_keep_its_name() {
    let mut f = Feed::new();
    f.all(&[
        common::pre_edit("s1", "e1", "src/main.rs"),
        common::pre_edit("s1", "e2", "src/main.rs"),
    ]);
    let e = &f.entries()[0];
    assert_eq!(e.count, 2);
    assert_eq!(e.files, ["src/main.rs"]);
    assert!(e.description.contains("src/main.rs"), "{}", e.description);

    f.push(&common::pre_edit("s1", "e3", "src/lib.rs"));
    assert_eq!(f.entries()[0].description, "Editó 2 archivos");
}

#[test]
fn permission_waits_until_the_session_moves_on() {
    let mut f = Feed::new();
    f.push(&common::pre_bash("s1", "t1", "npm i zod"));
    f.push(&common::permission_request("s1", "npm i zod"));
    let perm = f.entries().len() - 1;
    assert_eq!(f.entries()[perm].kind, EntryKind::Permission);
    assert_eq!(f.entries()[perm].status, EntryStatus::Waiting);

    // Claude Code's matching notification adds nothing new.
    assert!(!f.push(&common::notification(
        "s1",
        "permission_prompt",
        "Claude needs your permission to use Bash"
    )));
    assert_eq!(f.entries().len(), 2);

    f.push(&common::post_bash("s1", "t1", "npm i zod", "added 1"));
    assert_eq!(f.entries()[perm].status, EntryStatus::Done);
}

#[test]
fn idle_notification_waits_for_the_next_prompt() {
    let mut f = Feed::new();
    f.push(&common::notification(
        "s1",
        "idle_prompt",
        "Claude is waiting for your input",
    ));
    assert_eq!(f.entries()[0].kind, EntryKind::Notice);
    assert_eq!(f.entries()[0].status, EntryStatus::Waiting);
    // other sessions do not resolve it
    f.push(&common::prompt("s2", "otra"));
    assert_eq!(f.entries()[0].status, EntryStatus::Waiting);
    f.push(&common::prompt("s1", "sigue"));
    assert_eq!(f.entries()[0].status, EntryStatus::Done);
}

#[test]
fn todo_write_is_shown_as_declared_intention() {
    let mut f = Feed::new();
    f.push(&common::pre_todo_write("s1", "td1"));
    f.push(&common::pre_todo_write("s1", "td1").replace("PreToolUse", "PostToolUse"));
    assert_eq!(f.entries().len(), 1);
    let e = &f.entries()[0];
    assert_eq!(e.kind, EntryKind::Intention);
    assert_eq!(e.origin, Origin::Declared);
    assert!(e.description.contains("Separar scheduler"));
}

#[test]
fn post_without_pre_still_shows_up() {
    // Flowba may start reading mid-way and miss the PreToolUse.
    let mut f = Feed::new();
    f.push(&common::post_bash("s1", "t9", "ls", "a b"));
    assert_eq!(f.entries().len(), 1);
    assert_eq!(f.entries()[0].status, EntryStatus::Done);
}

#[test]
fn lifecycle_entries_and_session_titles() {
    let mut f = Feed::new();
    f.all(&[
        common::session_start("s1"),
        common::prompt(
            "s1",
            "Refactoriza el módulo de campañas push para separar el scheduler",
        ),
        common::prompt("s1", "segundo prompt"),
        common::stop("s1"),
        common::session_end("s1"),
    ]);
    let kinds: Vec<_> = f.entries().iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            EntryKind::Session,
            EntryKind::Prompt,
            EntryKind::Prompt,
            EntryKind::Turn,
            EntryKind::Session
        ]
    );
    let title = f
        .timeline
        .session_title(&SessionId::new("s1").unwrap())
        .unwrap();
    assert!(title.starts_with("Refactoriza el módulo"), "{title}");
    assert!(title.chars().count() <= 49, "{title}");
}

#[test]
fn keys_are_unique_and_newest_comes_first() {
    let mut f = Feed::new();
    f.all(&[
        common::session_start("s1"),
        common::pre_bash("s1", "t1", "ls"),
        common::post_bash("s1", "t1", "ls", "x"),
        common::stop("s1"),
    ]);
    let keys: Vec<_> = f.entries().iter().map(|e| e.key.clone()).collect();
    let mut dedup = keys.clone();
    dedup.dedup();
    assert_eq!(keys.len(), dedup.len());
    let newest: Vec<_> = f.timeline.newest_first().map(|e| e.kind).collect();
    assert_eq!(newest[0], EntryKind::Turn);
    assert_eq!(*newest.last().unwrap(), EntryKind::Session);
}

#[test]
fn ui_labels_are_stable() {
    assert_eq!(EntryStatus::Running.as_ui(), "active");
    assert_eq!(EntryStatus::Waiting.as_ui(), "waiting");
    assert_eq!(EntryStatus::Failed.as_ui(), "error");
    assert_eq!(EntryStatus::Done.as_ui(), "done");
    assert_eq!(EntryKind::Tool.label(), "herramienta");
    assert_eq!(EntryKind::Permission.label(), "permiso");
    assert_eq!(EntryKind::Intention.label(), "intención");
    assert_eq!(EntryKind::Session.label(), "sesión");
}

#[test]
fn forgetting_a_session_keeps_the_others_working() {
    let mut f = Feed::new();
    f.push(&common::prompt("s1", "arregla el login"));
    f.push(&common::pre_bash("s1", "t1", "ls"));
    f.push(&common::prompt("s2", "escribe tests"));
    f.push(&common::pre_bash("s2", "t2", "cargo test"));

    assert!(f.timeline.forget(&SessionId::new("s1").unwrap()));
    assert!(f.entries().iter().all(|e| e.session_id.as_str() == "s2"));
    assert_eq!(
        f.timeline.session_title(&SessionId::new("s1").unwrap()),
        None
    );
    assert_eq!(
        f.timeline.session_title(&SessionId::new("s2").unwrap()),
        Some("escribe tests")
    );

    // s2's running call still pairs with its finish after the reindex
    f.push(&common::post_bash("s2", "t2", "cargo test", "ok"));
    let bash: Vec<_> = f
        .entries()
        .iter()
        .filter(|e| e.kind == EntryKind::Tool)
        .collect();
    assert_eq!(bash.len(), 1);
    assert_eq!(bash[0].status, EntryStatus::Done);

    assert!(
        !f.timeline.forget(&SessionId::new("s1").unwrap()),
        "nothing left"
    );
}
