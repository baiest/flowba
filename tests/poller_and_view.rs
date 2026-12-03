mod common;

use std::sync::{Arc, Mutex};

use flowba::application::normalize::normalize;
use flowba::application::observer::{EventBus, EventObserver};
use flowba::application::observers::TimelineFeed;
use flowba::application::poller::StorePoller;
use flowba::application::ports::{EventStore, StoreError};
use flowba::application::timeline::Timeline;
use flowba::application::view::{
    ProjectGroup, SyncPlan, clock_hms, group_sessions_by_project, relative_time_es, sync_plan,
};
use flowba::domain::{Event, Session, SessionId, SessionStatus};
use flowba::infrastructure::memory::InMemoryEventStore;

const T0: i64 = 1_764_758_400_000;

struct Ids(Arc<Mutex<Vec<i64>>>);

impl EventObserver for Ids {
    fn name(&self) -> &'static str {
        "ids"
    }
    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        self.0.lock().unwrap().push(event.id.0);
        Ok(())
    }
}

fn store_with(n: usize) -> Arc<InMemoryEventStore> {
    let store = Arc::new(InMemoryEventStore::default());
    for i in 0..n {
        let raw = common::pre_bash("s1", &format!("t{i}"), "ls");
        store.append(&normalize(&raw, T0).unwrap()).unwrap();
    }
    store
}

fn poller(store: Arc<InMemoryEventStore>) -> (StorePoller, Arc<Mutex<Vec<i64>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut bus = EventBus::new();
    bus.subscribe(Arc::new(Ids(seen.clone())));
    (StorePoller::new(store, bus), seen)
}

// ---------- StorePoller ----------

#[test]
fn prime_publishes_only_the_most_recent_events_in_order() {
    let (p, seen) = poller(store_with(10));
    assert_eq!(p.prime(3).unwrap(), 3);
    assert_eq!(*seen.lock().unwrap(), [8, 9, 10]);
}

#[test]
fn poll_publishes_each_new_event_once() {
    let store = store_with(2);
    let (p, seen) = poller(store.clone());
    p.prime(100).unwrap();
    assert_eq!(p.poll(100).unwrap(), 0, "nothing new yet");

    for i in 0..3 {
        let raw = common::stop(&format!("x{i}"));
        store
            .append(&normalize(&raw, T0 + i * 5_000).unwrap())
            .unwrap();
    }
    assert_eq!(p.poll(2).unwrap(), 2, "batch limit respected");
    assert_eq!(p.poll(100).unwrap(), 1);
    assert_eq!(p.poll(100).unwrap(), 0);
    assert_eq!(*seen.lock().unwrap(), [1, 2, 3, 4, 5]);
}

#[test]
fn poll_without_prime_starts_from_the_beginning() {
    let (p, seen) = poller(store_with(3));
    assert_eq!(p.poll(100).unwrap(), 3);
    assert_eq!(*seen.lock().unwrap(), [1, 2, 3]);
}

#[test]
fn recent_on_the_event_store_returns_the_tail_ascending() {
    let store = store_with(5);
    let ids: Vec<_> = store.recent(2).unwrap().iter().map(|e| e.id.0).collect();
    assert_eq!(ids, [4, 5]);
    assert_eq!(store.recent(50).unwrap().len(), 5);
}

// ---------- TimelineFeed observer ----------

#[test]
fn timeline_feed_applies_events_and_flags_changes() {
    let timeline = Arc::new(Mutex::new(Timeline::default()));
    let feed = Arc::new(TimelineFeed::new(timeline.clone()));
    let mut bus = EventBus::new();
    bus.subscribe(feed.clone());
    let p = StorePoller::new(store_with(2), bus);

    assert!(!feed.take_dirty());
    p.poll(100).unwrap();
    assert!(feed.take_dirty());
    assert!(!feed.take_dirty(), "flag resets once taken");
    assert_eq!(timeline.lock().unwrap().entries().len(), 2);
}

// ---------- View helpers ----------

#[test]
fn relative_time_in_spanish() {
    let now = T0;
    assert_eq!(relative_time_es(now, now), "ahora");
    assert_eq!(relative_time_es(now, now - 59_000), "ahora");
    assert_eq!(relative_time_es(now, now - 60_000), "hace 1 min");
    assert_eq!(relative_time_es(now, now - 59 * 60_000), "hace 59 min");
    assert_eq!(relative_time_es(now, now - 2 * 3_600_000), "hace 2 h");
    assert_eq!(relative_time_es(now, now - 3 * 86_400_000), "hace 3 d");
    assert_eq!(relative_time_es(now, now + 10_000), "ahora", "clock skew");
}

#[test]
fn clock_formats_local_time_with_offset() {
    // T0 = 2025-12-03 10:40:00 UTC
    assert_eq!(clock_hms(T0, 0), "10:40:00");
    assert_eq!(clock_hms(T0 + 5_000, -5 * 3600), "05:40:05");
    assert_eq!(clock_hms(T0, 14 * 3600), "00:40:00");
}

fn session(id: &str, project: &str, last: i64) -> Session {
    Session {
        id: SessionId::new(id).unwrap(),
        cwd: format!("/dev/{project}"),
        project: project.into(),
        status: SessionStatus::Active,
        started_at: T0,
        last_event_at: last,
        ended_at: None,
        digest: Default::default(),
    }
}

#[test]
fn sessions_are_grouped_by_project_most_recent_first() {
    // input is already most-recent-first, as SessionStore::list returns it
    let sessions = [
        session("a", "loyall", 50),
        session("b", "disco", 40),
        session("c", "loyall", 30),
        session("d", "flowba", 20),
    ];
    let groups: Vec<ProjectGroup> = group_sessions_by_project(&sessions);
    let shape: Vec<(String, Vec<String>)> = groups
        .iter()
        .map(|g| {
            (
                g.project.clone(),
                g.sessions.iter().map(|s| s.id.to_string()).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("loyall".to_string(), vec!["a".to_string(), "c".to_string()]),
            ("disco".to_string(), vec!["b".to_string()]),
            ("flowba".to_string(), vec!["d".to_string()]),
        ]
    );
}

#[test]
fn sync_plan_prepends_when_only_new_rows_arrived() {
    let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        sync_plan(&k(&["b", "a"]), &k(&["d", "c", "b", "a"])),
        SyncPlan::Prepend(2)
    );
    assert_eq!(
        sync_plan(&k(&["b", "a"]), &k(&["b", "a"])),
        SyncPlan::Prepend(0)
    );
    assert_eq!(sync_plan(&k(&[]), &k(&["a"])), SyncPlan::Prepend(1));
    assert_eq!(sync_plan(&k(&["b", "a"]), &k(&["a"])), SyncPlan::Replace);
    assert_eq!(
        sync_plan(&k(&["b", "a"]), &k(&["c", "a"])),
        SyncPlan::Replace
    );
}
