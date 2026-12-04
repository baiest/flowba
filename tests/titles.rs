//! When a generated session name is worth asking for, and what is kept.

mod common;

use std::sync::Mutex;

use flowba::application::normalize::normalize;
use flowba::application::ports::SessionStore;
use flowba::application::timeline::Timeline;
use flowba::application::titles::{
    REFRESH_EVERY_TURNS, SECOND_LOOK_AT_TURN, STARTUP_LOOKBACK_MS, TitleError, TitleGenerator,
    TitleRefresher, TitleRequest, clean_title, generate_and_store, is_inside, title_prompt,
};
use flowba::domain::{
    Event, EventId, Session, SessionDigest, SessionId, SessionStatus, TitleSource,
};
use flowba::infrastructure::memory::InMemorySessionStore;

const T0: i64 = 1_764_758_400_000;

fn sid() -> SessionId {
    SessionId::new("s").unwrap()
}

fn session(
    status: SessionStatus,
    source: Option<TitleSource>,
    finished_at: Option<i64>,
) -> Session {
    Session {
        id: sid(),
        cwd: r"C:\dev\api".into(),
        project: "api".into(),
        status,
        started_at: T0,
        last_event_at: T0,
        ended_at: None,
        digest: SessionDigest {
            title: source.map(|_| "Algo".to_string()),
            title_source: source,
            last_message: finished_at.map(|_| "Hecho".to_string()),
            last_message_at: finished_at,
            ..Default::default()
        },
    }
}

fn timeline_with_prompts(n: usize) -> Timeline {
    let mut timeline = Timeline::default();
    for i in 0..n {
        timeline.apply(&Event {
            id: EventId(i as i64 + 1),
            data: normalize(&common::prompt("s", &format!("tarea {i}")), T0 + i as i64).unwrap(),
        });
    }
    timeline
}

#[test]
fn a_finished_first_turn_asks_once() {
    let mut refresher = TitleRefresher::new(T0);
    let timeline = timeline_with_prompts(1);
    let s = [session(
        SessionStatus::Waiting,
        Some(TitleSource::Prompt),
        Some(T0 + 5),
    )];

    let due = refresher.due(&s, &timeline);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].1.first_prompt, "tarea 0");
    assert_eq!(due[0].1.last_message.as_deref(), Some("Hecho"));
    assert!(refresher.due(&s, &timeline).is_empty(), "not asked twice");
}

#[test]
fn never_while_working_nor_over_a_title_that_wins() {
    let timeline = timeline_with_prompts(1);
    let mut refresher = TitleRefresher::new(T0);
    let working = [session(SessionStatus::Active, None, Some(T0 + 5))];
    assert!(refresher.due(&working, &timeline).is_empty());
    for source in [TitleSource::User, TitleSource::Claude] {
        let s = [session(SessionStatus::Waiting, Some(source), Some(T0 + 5))];
        assert!(refresher.due(&s, &timeline).is_empty(), "{source:?}");
    }
}

#[test]
fn old_history_is_not_named_on_startup() {
    let timeline = timeline_with_prompts(1);
    let mut refresher = TitleRefresher::new(T0 + 1_000_000);
    let s = [session(SessionStatus::Waiting, None, Some(T0 + 5))];
    assert!(refresher.due(&s, &timeline).is_empty());
}

#[test]
fn a_generated_name_gets_a_second_look_then_every_ten_prompts() {
    let mut refresher = TitleRefresher::new(T0);
    let s = [session(
        SessionStatus::Waiting,
        Some(TitleSource::Generated),
        Some(T0 + 5),
    )];
    assert_eq!(refresher.due(&s, &timeline_with_prompts(1)).len(), 1);
    assert!(refresher.due(&s, &timeline_with_prompts(2)).is_empty());
    assert_eq!(
        refresher
            .due(&s, &timeline_with_prompts(SECOND_LOOK_AT_TURN))
            .len(),
        1,
        "the first message often says little"
    );
    let later = SECOND_LOOK_AT_TURN + REFRESH_EVERY_TURNS;
    assert!(
        refresher
            .due(&s, &timeline_with_prompts(later - 1))
            .is_empty()
    );
    assert_eq!(refresher.due(&s, &timeline_with_prompts(later)).len(), 1);
}

#[test]
fn sessions_used_in_the_last_day_are_named_on_startup() {
    let timeline = timeline_with_prompts(1);
    let finished = T0 + 5;
    let mut recent = TitleRefresher::new(finished + 3_600_000 - STARTUP_LOOKBACK_MS);
    let s = [session(SessionStatus::Waiting, None, Some(finished))];
    assert_eq!(recent.due(&s, &timeline).len(), 1);
}

#[test]
fn naming_calls_are_spotted_by_their_folder() {
    let dir = r"C:\Users\x\AppData\Local\Flowba\titles";
    assert!(is_inside(dir, r"c:/users/x/appdata/local/flowba/titles"));
    assert!(is_inside(
        dir,
        r"C:\Users\x\AppData\Local\Flowba\titles\sub"
    ));
    assert!(!is_inside(
        dir,
        r"C:\Users\x\AppData\Local\Flowba\titles-other"
    ));
    assert!(!is_inside(dir, r"C:\dev\api"));
    assert!(!is_inside("", r"C:\dev\api"));
}

#[test]
fn the_prompt_asks_for_a_task_name() {
    let text = title_prompt(&request());
    assert!(text.contains("lista de tareas"), "{text}");
    assert!(text.contains("Primer mensaje: x"), "{text}");
}

#[test]
fn answers_become_clean_titles() {
    assert_eq!(
        clean_title("  \"Arreglar login con tokens.\"\n\nextra"),
        Some("Arreglar login con tokens".into())
    );
    assert_eq!(
        clean_title("Título: Migración de pagos"),
        Some("Migración de pagos".into())
    );
    assert_eq!(clean_title("  \n "), None);
    assert!(clean_title(&"x".repeat(200)).unwrap().chars().count() <= 61);
}

struct Fake(Mutex<Result<String, TitleError>>);

impl TitleGenerator for Fake {
    fn generate(&self, _: &TitleRequest) -> Result<String, TitleError> {
        self.0.lock().unwrap().clone()
    }
}

fn request() -> TitleRequest {
    TitleRequest {
        first_prompt: "x".into(),
        recent_prompts: vec![],
        last_message: None,
        current: None,
    }
}

#[test]
fn a_generated_title_never_replaces_one_the_user_typed() {
    let store = InMemorySessionStore::default();
    store
        .save(&session(SessionStatus::Waiting, None, None))
        .unwrap();
    store
        .set_title(&sid(), "Mi nombre", TitleSource::User, T0)
        .unwrap();

    let generator = Fake(Mutex::new(Ok("Nombre generado".into())));
    let applied = generate_and_store(&generator, &store, &sid(), &request(), T0 + 1).unwrap();
    assert!(!applied);
    assert_eq!(
        store.get(&sid()).unwrap().unwrap().digest.title.as_deref(),
        Some("Mi nombre")
    );

    let broken = Fake(Mutex::new(Err(TitleError::Unavailable("no claude".into()))));
    assert!(generate_and_store(&broken, &store, &sid(), &request(), T0 + 2).is_err());
}
