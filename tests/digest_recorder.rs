//! What a session is about and its latest word, captured from hook payloads.

mod common;

use std::sync::Arc;

use flowba::application::ingest::IngestHookEvent;
use flowba::application::observer::EventBus;
use flowba::application::observers::{DigestRecorder, SessionTracker};
use flowba::application::ports::SessionStore;
use flowba::domain::{SessionDigest, SessionId, TitleSource};
use flowba::infrastructure::memory::{InMemoryEventStore, InMemorySessionStore, ManualClock};

const T0: i64 = 1_764_758_400_000;

struct Rig {
    clock: Arc<ManualClock>,
    sessions: Arc<InMemorySessionStore>,
    ingest: IngestHookEvent,
}

impl Rig {
    fn new() -> Self {
        let clock = Arc::new(ManualClock::new(T0));
        let sessions = Arc::new(InMemorySessionStore::default());
        let mut bus = EventBus::new();
        bus.subscribe(Arc::new(SessionTracker::new(sessions.clone())));
        bus.subscribe(Arc::new(DigestRecorder::new(sessions.clone())));
        let ingest =
            IngestHookEvent::new(Arc::new(InMemoryEventStore::default()), clock.clone(), bus);
        Self {
            clock,
            sessions,
            ingest,
        }
    }

    fn feed(&self, raw: &str) {
        self.clock.advance(1_000);
        self.ingest.execute(raw).unwrap();
    }

    fn digest(&self) -> SessionDigest {
        let id = SessionId::new("s1").unwrap();
        self.sessions.get(&id).unwrap().unwrap().digest
    }
}

#[test]
fn the_finished_turns_message_is_kept_and_counts_as_unseen() {
    let rig = Rig::new();
    rig.feed(&common::session_start("s1"));
    rig.feed(&common::stop_with_message(
        "s1",
        "  Listo: 3 archivos cambiados.  ",
    ));

    let d = rig.digest();
    assert_eq!(
        d.last_message.as_deref(),
        Some("Listo: 3 archivos cambiados.")
    );
    assert!(d.has_unseen_message());
}

#[test]
fn a_very_long_message_is_cut() {
    let rig = Rig::new();
    rig.feed(&common::stop_with_message("s1", &"ñ".repeat(5_000)));
    let message = rig.digest().last_message.unwrap();
    assert_eq!(message.chars().count(), 2_001); // 2000 + the ellipsis
    assert!(message.ends_with('…'));
}

#[test]
fn a_stop_without_a_message_changes_nothing() {
    let rig = Rig::new();
    rig.feed(&common::stop("s1"));
    assert_eq!(rig.digest(), SessionDigest::default());
}

#[test]
fn the_first_prompt_titles_the_session_and_later_prompts_do_not_retitle_it() {
    let rig = Rig::new();
    rig.feed(&common::prompt(
        "s1",
        "Arregla el login\ny además revisa los tests",
    ));
    rig.feed(&common::prompt("s1", "ahora otra cosa"));

    let d = rig.digest();
    assert_eq!(d.title.as_deref(), Some("Arregla el login"));
    assert_eq!(d.title_source, Some(TitleSource::Prompt));
}

#[test]
fn the_title_claude_code_sends_replaces_the_prompt_one_and_follows_its_changes() {
    let rig = Rig::new();
    rig.feed(&common::prompt("s1", "hola"));
    rig.feed(&common::prompt_titled("s1", "sigue", "Flowba MVP 0.1"));
    assert_eq!(rig.digest().title.as_deref(), Some("Flowba MVP 0.1"));
    assert_eq!(rig.digest().title_source, Some(TitleSource::Claude));

    rig.feed(&common::prompt_titled("s1", "más", "Flowba beta 4"));
    assert_eq!(rig.digest().title.as_deref(), Some("Flowba beta 4"));
}

#[test]
fn a_name_typed_by_the_user_survives_every_later_event() {
    let rig = Rig::new();
    rig.feed(&common::prompt("s1", "hola"));
    let id = SessionId::new("s1").unwrap();
    rig.sessions
        .set_title(&id, "Mi nombre", TitleSource::User, T0 + 5_000)
        .unwrap();

    rig.feed(&common::prompt_titled("s1", "sigue", "Otro título"));
    rig.feed(&common::stop_with_message("s1", "hecho"));
    assert_eq!(rig.digest().title.as_deref(), Some("Mi nombre"));
    assert_eq!(rig.digest().last_message.as_deref(), Some("hecho"));
}
