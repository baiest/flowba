mod common;

use std::sync::{Arc, Mutex};

use flowba::application::ingest::{IngestError, IngestHookEvent, IngestOutcome};
use flowba::application::observer::{EventBus, EventObserver};
use flowba::application::observers::{AttentionDetector, BlockDetector, SessionTracker};
use flowba::application::ports::{AttentionStore, Clock, EventStore, SessionStore, StoreError};
use flowba::domain::{AttentionKind, Event, EventId, SessionId, SessionStatus};
use flowba::infrastructure::memory::{
    InMemoryAttentionStore, InMemoryEventStore, InMemorySessionStore, ManualClock,
};
use flowba::infrastructure::sqlite::SqliteStore;

const T0: i64 = 1_764_758_400_000;

fn sid(s: &str) -> SessionId {
    SessionId::new(s).unwrap()
}

/// Records which observer saw which event, in order.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
    fail: bool,
}

impl EventObserver for Recorder {
    fn name(&self) -> &'static str {
        self.name
    }
    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("{}:{}", self.name, event.data.hook_event));
        if self.fail {
            Err(StoreError::new("boom"))
        } else {
            Ok(())
        }
    }
}

fn recorder(name: &'static str, log: &Arc<Mutex<Vec<String>>>, fail: bool) -> Arc<Recorder> {
    Arc::new(Recorder {
        name,
        log: log.clone(),
        fail,
    })
}

// ---------- EventBus ----------

#[test]
fn bus_notifies_every_observer_in_subscription_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut bus = EventBus::new();
    bus.subscribe(recorder("a", &log, false));
    bus.subscribe(recorder("b", &log, false));

    let store = InMemoryEventStore::default();
    let event = match store
        .append(&flowba::application::normalize::normalize(&common::stop("s1"), T0).unwrap())
        .unwrap()
    {
        flowba::application::ports::AppendOutcome::Inserted(e) => e,
        _ => unreachable!(),
    };
    assert!(bus.publish(&event).is_empty());
    assert_eq!(*log.lock().unwrap(), ["a:Stop", "b:Stop"]);
}

#[test]
fn failing_observer_does_not_stop_the_others() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut bus = EventBus::new();
    bus.subscribe(recorder("bad", &log, true));
    bus.subscribe(recorder("good", &log, false));

    let ingest = IngestHookEvent::new(
        Arc::new(InMemoryEventStore::default()),
        Arc::new(ManualClock::new(T0)),
        bus,
    );
    let outcome = ingest.execute(&common::stop("s1")).unwrap();
    let IngestOutcome::Inserted {
        observer_failures, ..
    } = outcome
    else {
        panic!("expected insert")
    };
    assert_eq!(observer_failures.len(), 1);
    assert_eq!(observer_failures[0].observer, "bad");
    assert_eq!(*log.lock().unwrap(), ["bad:Stop", "good:Stop"]);
}

// ---------- Ingest use case ----------

#[test]
fn duplicates_are_stored_and_published_once() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut bus = EventBus::new();
    bus.subscribe(recorder("a", &log, false));
    let events = Arc::new(InMemoryEventStore::default());
    let ingest = IngestHookEvent::new(events.clone(), Arc::new(ManualClock::new(T0)), bus);

    let raw = common::pre_bash("s1", "t1", "ls");
    assert!(matches!(
        ingest.execute(&raw).unwrap(),
        IngestOutcome::Inserted { .. }
    ));
    assert!(matches!(
        ingest.execute(&raw).unwrap(),
        IngestOutcome::Duplicate
    ));
    assert_eq!(events.since(EventId(0), 10).unwrap().len(), 1);
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn invalid_payload_is_rejected_and_nothing_is_stored() {
    let events = Arc::new(InMemoryEventStore::default());
    let ingest = IngestHookEvent::new(
        events.clone(),
        Arc::new(ManualClock::new(T0)),
        EventBus::new(),
    );
    assert!(matches!(
        ingest.execute("{oops"),
        Err(IngestError::Normalize(_))
    ));
    assert!(events.since(EventId(0), 10).unwrap().is_empty());
}

#[test]
fn ingest_uses_the_injected_clock() {
    let clock = Arc::new(ManualClock::new(T0));
    let events = Arc::new(InMemoryEventStore::default());
    let ingest = IngestHookEvent::new(events.clone(), clock.clone(), EventBus::new());
    clock.advance(1_234);
    ingest.execute(&common::prompt("s1", "hola")).unwrap();
    assert_eq!(clock.now_millis(), T0 + 1_234);
    assert_eq!(
        events.since(EventId(0), 1).unwrap()[0].data.occurred_at,
        T0 + 1_234
    );
}

// ---------- Observers wired together ----------

struct Harness {
    clock: Arc<ManualClock>,
    sessions: Arc<dyn SessionStore>,
    attention: Arc<dyn AttentionStore>,
    ingest: IngestHookEvent,
}

impl Harness {
    fn memory() -> Self {
        Self::wire(
            Arc::new(InMemoryEventStore::default()),
            Arc::new(InMemorySessionStore::default()),
            Arc::new(InMemoryAttentionStore::default()),
        )
    }

    fn wire(
        events: Arc<dyn EventStore>,
        sessions: Arc<dyn SessionStore>,
        attention: Arc<dyn AttentionStore>,
    ) -> Self {
        let clock = Arc::new(ManualClock::new(T0));
        let mut bus = EventBus::new();
        bus.subscribe(Arc::new(SessionTracker::new(sessions.clone())));
        bus.subscribe(Arc::new(AttentionDetector::new(attention.clone())));
        bus.subscribe(Arc::new(BlockDetector::new(
            events.clone(),
            attention.clone(),
        )));
        let ingest = IngestHookEvent::new(events, clock.clone(), bus);
        Self {
            clock,
            sessions,
            attention,
            ingest,
        }
    }

    fn feed(&self, raw: &str) {
        self.clock.advance(2_000);
        match self.ingest.execute(raw).unwrap() {
            IngestOutcome::Inserted {
                observer_failures, ..
            } => assert!(observer_failures.is_empty(), "{observer_failures:?}"),
            IngestOutcome::Duplicate => panic!("unexpected duplicate"),
        }
    }

    fn status(&self, s: &str) -> SessionStatus {
        self.sessions.get(&sid(s)).unwrap().unwrap().status
    }

    fn pending_kinds(&self) -> Vec<AttentionKind> {
        self.attention
            .pending()
            .unwrap()
            .into_iter()
            .map(|a| a.kind)
            .collect()
    }
}

#[test]
fn session_tracker_follows_the_session_lifecycle() {
    let h = Harness::memory();

    h.feed(&common::session_start("s1"));
    let s = h.sessions.get(&sid("s1")).unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Active);
    assert_eq!(s.project, "api");
    assert_eq!(s.cwd, common::CWD);
    let started = s.started_at;

    h.feed(&common::permission_request("s1", "npm i"));
    assert_eq!(h.status("s1"), SessionStatus::Waiting);

    h.feed(&common::bash_failure("s1", "t1", "npm i", "exit 1"));
    assert_eq!(h.status("s1"), SessionStatus::Error);

    h.feed(&common::notification("s1", "idle_prompt", "waiting"));
    assert_eq!(
        h.status("s1"),
        SessionStatus::Error,
        "notifications keep status"
    );

    h.feed(&common::session_end("s1"));
    let s = h.sessions.get(&sid("s1")).unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Done);
    assert_eq!(s.started_at, started);
    assert_eq!(s.ended_at, Some(s.last_event_at));
}

#[test]
fn session_tracker_creates_sessions_first_seen_mid_flight() {
    let h = Harness::memory();
    h.feed(&common::pre_bash("late", "t1", "ls"));
    assert_eq!(h.status("late"), SessionStatus::Active);
}

#[test]
fn permission_request_opens_attention_until_claude_continues() {
    let h = Harness::memory();
    h.feed(&common::pre_bash("s1", "t1", "npm i zod"));
    h.feed(&common::permission_request("s1", "npm i zod"));
    assert_eq!(h.pending_kinds(), [AttentionKind::Permission]);
    let item = &h.attention.pending().unwrap()[0];
    assert!(item.message.contains("npm i zod"), "{}", item.message);

    // the matching permission_prompt notification must not duplicate it
    h.feed(&common::notification(
        "s1",
        "permission_prompt",
        "Claude needs your permission to use Bash",
    ));
    assert_eq!(h.pending_kinds(), [AttentionKind::Permission]);

    // the tool finishing means the human answered in the terminal
    h.feed(&common::post_bash(
        "s1",
        "t1",
        "npm i zod",
        "added 1 package",
    ));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn idle_prompt_asks_for_input_and_new_prompt_resolves_it() {
    let h = Harness::memory();
    h.feed(&common::notification(
        "s1",
        "idle_prompt",
        "Claude is waiting for your input",
    ));
    assert_eq!(h.pending_kinds(), [AttentionKind::Input]);
    h.feed(&common::prompt("s1", "sigue"));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn permission_prompt_notification_alone_opens_a_permission_item() {
    let h = Harness::memory();
    h.feed(&common::notification(
        "s1",
        "permission_prompt",
        "Claude needs your permission to use Bash",
    ));
    assert_eq!(h.pending_kinds(), [AttentionKind::Permission]);
}

#[test]
fn ending_a_session_clears_its_pending_items_only() {
    let h = Harness::memory();
    h.feed(&common::permission_request("s1", "a"));
    h.feed(&common::permission_request("s2", "b"));
    h.feed(&common::session_end("s1"));
    let pending = h.attention.pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].session_id.as_str(), "s2");
}

// ---------- Blocked: Claude ended its turn right after a failure ----------

#[test]
fn turn_ending_after_a_failure_is_a_block() {
    let h = Harness::memory();
    h.feed(&common::prompt("s1", "corre los tests"));
    h.feed(&common::pre_bash("s1", "t1", "cargo test"));
    h.feed(&common::bash_failure(
        "s1",
        "t1",
        "cargo test",
        "exit code 101",
    ));
    h.feed(&common::stop("s1"));

    assert_eq!(h.pending_kinds(), [AttentionKind::Blocked]);
    let item = &h.attention.pending().unwrap()[0];
    assert!(item.message.contains("cargo test"), "{}", item.message);
    assert!(item.message.contains("exit code 101"), "{}", item.message);

    // a second Stop does not duplicate it; a new prompt resolves it
    h.feed(&common::stop("s1"));
    assert_eq!(h.pending_kinds(), [AttentionKind::Blocked]);
    h.feed(&common::prompt("s1", "arréglalo"));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn recovering_from_a_failure_is_not_a_block() {
    let h = Harness::memory();
    h.feed(&common::prompt("s1", "corre los tests"));
    h.feed(&common::bash_failure("s1", "t1", "cargo test", "exit 101"));
    h.feed(&common::pre_bash("s1", "t2", "cargo test"));
    h.feed(&common::post_bash("s1", "t2", "cargo test", "ok"));
    h.feed(&common::stop("s1"));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn a_failure_in_an_earlier_turn_does_not_block_a_later_one() {
    let h = Harness::memory();
    h.feed(&common::prompt("s1", "uno"));
    h.feed(&common::bash_failure("s1", "t1", "x", "boom"));
    h.feed(&common::prompt("s1", "dos"));
    h.feed(&common::stop("s1"));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn user_interrupt_is_not_a_block() {
    let h = Harness::memory();
    h.feed(&common::prompt("s1", "corre"));
    h.feed(&common::bash_interrupted("s1", "t1", "sleep 100"));
    assert_eq!(
        h.status("s1"),
        SessionStatus::Waiting,
        "Esc hands control back to the user; it is not an error"
    );
    h.feed(&common::stop("s1"));
    assert!(h.pending_kinds().is_empty());
}

#[test]
fn blocks_are_per_session() {
    let h = Harness::memory();
    h.feed(&common::bash_failure("s1", "t1", "x", "boom"));
    h.feed(&common::stop("s2"));
    assert!(h.pending_kinds().is_empty());
    h.feed(&common::stop("s1"));
    let pending = h.attention.pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].session_id.as_str(), "s1");
}

#[test]
fn full_pipeline_on_sqlite_persists_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flowba.db");
    {
        let db = Arc::new(SqliteStore::open(&path).unwrap());
        let h = Harness::wire(db.clone(), db.clone(), db);
        h.feed(&common::session_start("s1"));
        h.feed(&common::permission_request("s1", "rm -rf build"));
    }
    let db = SqliteStore::open(&path).unwrap();
    assert_eq!(db.since(EventId(0), 10).unwrap().len(), 2);
    assert_eq!(
        db.get(&sid("s1")).unwrap().unwrap().status,
        SessionStatus::Waiting
    );
    assert_eq!(db.pending().unwrap().len(), 1);
}
