//! One contract, every backend: the same tests run against the in-memory
//! stores and SQLite, so swapping the database cannot change behaviour.

mod common;

use std::sync::Arc;

use flowba::application::forget::forget_session;
use flowba::application::normalize::normalize;
use flowba::application::ports::{AppendOutcome, AttentionStore, EventStore, SessionStore};
use flowba::domain::{
    AttentionKind, EventId, NewAttention, NewEvent, Session, SessionId, SessionStatus,
};
use flowba::infrastructure::memory::{
    InMemoryAttentionStore, InMemoryEventStore, InMemorySessionStore,
};
use flowba::infrastructure::sqlite::SqliteStore;

const T0: i64 = 1_764_758_400_000;

fn ev(raw: &str, at: i64) -> NewEvent {
    normalize(raw, at).unwrap()
}

fn sid(s: &str) -> SessionId {
    SessionId::new(s).unwrap()
}

// ---------- EventStore contract ----------

fn event_store_contract(store: Arc<dyn EventStore>) {
    // append assigns increasing ids
    let first = store
        .append(&ev(&common::pre_bash("s1", "t1", "ls"), T0))
        .unwrap();
    let AppendOutcome::Inserted(a) = first else {
        panic!("expected insert")
    };
    let AppendOutcome::Inserted(b) = store
        .append(&ev(&common::post_bash("s1", "t1", "ls", "ok"), T0 + 1))
        .unwrap()
    else {
        panic!("expected insert")
    };
    assert!(b.id > a.id);

    // duplicates are ignored
    let dup = store
        .append(&ev(&common::pre_bash("s1", "t1", "ls"), T0 + 99_000))
        .unwrap();
    assert_eq!(dup, AppendOutcome::Duplicate);
    assert_eq!(store.since(EventId(0), 100).unwrap().len(), 2);

    // other session
    store
        .append(&ev(&common::pre_edit("s2", "t9", "src/lib.rs"), T0 + 2))
        .unwrap();

    // since: ascending, exclusive, limited
    let all = store.since(EventId(0), 100).unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|w| w[0].id < w[1].id));
    assert_eq!(store.since(a.id, 100).unwrap().len(), 2);
    assert_eq!(store.since(EventId(0), 1).unwrap().len(), 1);
    assert!(store.since(all[2].id, 100).unwrap().is_empty());

    // recent: the newest `limit` events, oldest first
    let tail = store.recent(2).unwrap();
    assert_eq!(
        tail.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![all[1].id, all[2].id]
    );
    assert_eq!(store.recent(100).unwrap().len(), 3);

    // by_session
    let s1 = store.by_session(&sid("s1")).unwrap();
    assert_eq!(s1.len(), 2);
    assert!(s1.iter().all(|e| e.data.session_id.as_str() == "s1"));

    // recent_in_session: newest `limit` of one session, oldest first
    let last = store.recent_in_session(&sid("s1"), 1).unwrap();
    assert_eq!(last.iter().map(|e| e.id).collect::<Vec<_>>(), vec![b.id]);
    let both = store.recent_in_session(&sid("s1"), 10).unwrap();
    assert_eq!(
        both.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![a.id, b.id]
    );
    assert!(
        store
            .recent_in_session(&sid("nope"), 10)
            .unwrap()
            .is_empty()
    );

    // every field survives the round trip
    assert_eq!(all[0].data, a.data);
    assert_eq!(all[2].data.files, vec!["src/lib.rs".to_string()]);
    let other = ev(r#"{"session_id":"s3","hook_event_name":"PreCompact"}"#, T0);
    let AppendOutcome::Inserted(o) = store.append(&other).unwrap() else {
        panic!()
    };
    assert_eq!(store.since(all[2].id, 10).unwrap()[0].data, o.data);

    // delete_session removes only that session's events
    assert_eq!(store.delete_session(&sid("s1")).unwrap(), 2);
    assert!(store.by_session(&sid("s1")).unwrap().is_empty());
    assert_eq!(store.since(EventId(0), 100).unwrap().len(), 2);
    assert_eq!(store.delete_session(&sid("s1")).unwrap(), 0);

    // new ids keep growing, and a forgotten event can be stored again
    let AppendOutcome::Inserted(again) = store
        .append(&ev(&common::pre_bash("s1", "t1", "ls"), T0))
        .unwrap()
    else {
        panic!("a deleted event is no longer a duplicate")
    };
    assert!(again.id > o.id);
}

// ---------- SessionStore contract ----------

fn session(id: &str, last: i64, status: SessionStatus) -> Session {
    Session {
        id: sid(id),
        cwd: common::CWD.into(),
        project: "api".into(),
        status,
        started_at: T0,
        last_event_at: last,
        ended_at: None,
    }
}

fn session_store_contract(store: Arc<dyn SessionStore>) {
    assert!(store.get(&sid("s1")).unwrap().is_none());

    let mut s1 = session("s1", T0, SessionStatus::Active);
    store.save(&s1).unwrap();
    assert_eq!(store.get(&sid("s1")).unwrap(), Some(s1.clone()));

    // upsert
    s1.status = SessionStatus::Done;
    s1.ended_at = Some(T0 + 10);
    s1.last_event_at = T0 + 10;
    store.save(&s1).unwrap();
    assert_eq!(store.get(&sid("s1")).unwrap(), Some(s1.clone()));

    // list: most recent activity first
    store
        .save(&session("s2", T0 + 50, SessionStatus::Waiting))
        .unwrap();
    store
        .save(&session("s3", T0 + 5, SessionStatus::Error))
        .unwrap();
    let ids: Vec<_> = store
        .list()
        .unwrap()
        .into_iter()
        .map(|s| s.id.as_str().to_string())
        .collect();
    assert_eq!(ids, ["s2", "s1", "s3"]);

    // delete
    assert!(store.delete(&sid("s1")).unwrap());
    assert!(!store.delete(&sid("s1")).unwrap(), "already gone");
    assert!(store.get(&sid("s1")).unwrap().is_none());
    assert_eq!(store.list().unwrap().len(), 2);
}

// ---------- AttentionStore contract ----------

fn attention(session: &str, kind: AttentionKind, at: i64) -> NewAttention {
    NewAttention {
        session_id: sid(session),
        event_id: EventId(1),
        kind,
        message: "Claude necesita permiso".into(),
        created_at: at,
    }
}

fn attention_store_contract(store: Arc<dyn AttentionStore>) {
    assert!(store.pending().unwrap().is_empty());

    let a = store
        .raise(&attention("s1", AttentionKind::Permission, T0))
        .unwrap();
    let b = store
        .raise(&attention("s1", AttentionKind::Input, T0 + 1))
        .unwrap();
    let c = store
        .raise(&attention("s2", AttentionKind::Permission, T0 + 2))
        .unwrap();

    let pending = store.pending().unwrap();
    assert_eq!(
        pending.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![a, b, c]
    );
    assert_eq!(pending[0].message, "Claude necesita permiso");
    assert!(pending.iter().all(|p| p.resolved_at.is_none()));

    assert!(
        store
            .has_pending(&sid("s1"), AttentionKind::Permission)
            .unwrap()
    );
    assert!(!store.has_pending(&sid("s2"), AttentionKind::Input).unwrap());

    // manual resolve
    assert!(store.resolve(a, T0 + 10).unwrap());
    assert!(!store.resolve(a, T0 + 11).unwrap(), "already resolved");
    assert!(
        !store
            .has_pending(&sid("s1"), AttentionKind::Permission)
            .unwrap()
    );

    // resolve everything for one session
    assert_eq!(store.resolve_session(&sid("s1"), T0 + 20).unwrap(), 1);
    assert_eq!(
        store
            .pending()
            .unwrap()
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![c]
    );

    // delete_session drops resolved and pending items of that session only
    assert_eq!(store.delete_session(&sid("s1")).unwrap(), 2);
    assert_eq!(store.delete_session(&sid("s2")).unwrap(), 1);
    assert!(store.pending().unwrap().is_empty());
    let d = store
        .raise(&attention("s3", AttentionKind::Input, T0 + 30))
        .unwrap();
    assert!(d > c, "ids are not reused");
}

// ---------- Forgetting a session ----------

fn forget_contract(
    events: Arc<dyn EventStore>,
    sessions: Arc<dyn SessionStore>,
    attention_store: Arc<dyn AttentionStore>,
) {
    for (s, t) in [("s1", "t1"), ("s2", "t2")] {
        events
            .append(&ev(&common::pre_bash(s, t, "ls"), T0))
            .unwrap();
        sessions.save(&session(s, T0, SessionStatus::Done)).unwrap();
        attention_store
            .raise(&attention(s, AttentionKind::Permission, T0))
            .unwrap();
    }

    let forgotten = forget_session(&*events, &*sessions, &*attention_store, &sid("s1")).unwrap();
    assert_eq!(forgotten.events, 1);
    assert_eq!(forgotten.attention, 1);

    assert!(sessions.get(&sid("s1")).unwrap().is_none());
    assert!(events.by_session(&sid("s1")).unwrap().is_empty());
    assert_eq!(attention_store.pending().unwrap().len(), 1);
    assert!(sessions.get(&sid("s2")).unwrap().is_some(), "others stay");
    assert_eq!(events.by_session(&sid("s2")).unwrap().len(), 1);
}

// ---------- Run contracts against every backend ----------

#[test]
fn memory_event_store() {
    event_store_contract(Arc::new(InMemoryEventStore::default()));
}

#[test]
fn memory_session_store() {
    session_store_contract(Arc::new(InMemorySessionStore::default()));
}

#[test]
fn memory_attention_store() {
    attention_store_contract(Arc::new(InMemoryAttentionStore::default()));
}

#[test]
fn memory_forget_session() {
    forget_contract(
        Arc::new(InMemoryEventStore::default()),
        Arc::new(InMemorySessionStore::default()),
        Arc::new(InMemoryAttentionStore::default()),
    );
}

#[test]
fn sqlite_forget_session() {
    let db = Arc::new(SqliteStore::open_in_memory().unwrap());
    forget_contract(db.clone(), db.clone(), db);
}

#[test]
fn sqlite_event_store() {
    event_store_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

#[test]
fn sqlite_session_store() {
    session_store_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

#[test]
fn sqlite_attention_store() {
    attention_store_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

// ---------- SQLite-specific: survives restarts ----------

#[test]
fn sqlite_history_survives_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("flowba.db");

    {
        let db = SqliteStore::open(&path).unwrap();
        db.append(&ev(&common::pre_bash("s1", "t1", "ls"), T0))
            .unwrap();
        db.save(&session("s1", T0, SessionStatus::Waiting)).unwrap();
        db.raise(&attention("s1", AttentionKind::Permission, T0))
            .unwrap();
    }

    let db = SqliteStore::open(&path).unwrap(); // migrations must be re-runnable
    assert_eq!(db.since(EventId(0), 10).unwrap().len(), 1);
    assert_eq!(
        db.get(&sid("s1")).unwrap().unwrap().status,
        SessionStatus::Waiting
    );
    assert_eq!(db.pending().unwrap().len(), 1);
    // and idempotency still holds after restart
    assert_eq!(
        db.append(&ev(&common::pre_bash("s1", "t1", "ls"), T0 + 5_000))
            .unwrap(),
        AppendOutcome::Duplicate
    );
}
