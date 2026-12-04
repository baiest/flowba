//! One contract, every backend: the same tests run against the in-memory
//! stores and SQLite, so swapping the database cannot change behaviour.

mod common;

use std::sync::Arc;

use flowba::application::forget::forget_session;
use flowba::application::normalize::normalize;
use flowba::application::ports::{AppendOutcome, AttentionStore, EventStore, SessionStore};
use flowba::domain::{
    AttentionKind, EventId, NewAttention, NewEvent, Session, SessionId, SessionOptions,
    SessionStatus, TitleSource, Worktree,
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
        digest: Default::default(),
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
    store
        .save_options(&sid("s1"), &SessionOptions::default())
        .unwrap();
    assert!(store.delete(&sid("s1")).unwrap());
    assert!(!store.delete(&sid("s1")).unwrap(), "already gone");
    assert!(store.get(&sid("s1")).unwrap().is_none());
    assert!(
        store.options(&sid("s1")).unwrap().is_none(),
        "options go too"
    );
    assert_eq!(store.list().unwrap().len(), 2);
}

fn session_worktree_contract(store: Arc<dyn SessionStore>) {
    let w = |n: &str| Worktree {
        repo_root: "C:/dev/app".into(),
        path: format!("C:/wt/app-1234/{n}"),
        branch: format!("flowba/{n}"),
        base: "main".into(),
    };
    assert!(store.worktree(&sid("a")).unwrap().is_none());
    store.save_worktree(&sid("b"), &w("b")).unwrap();
    store.save_worktree(&sid("a"), &w("a")).unwrap();
    assert_eq!(store.worktree(&sid("a")).unwrap(), Some(w("a")));
    assert_eq!(
        store.worktrees().unwrap(),
        vec![(sid("a"), w("a")), (sid("b"), w("b"))]
    );
    assert!(store.delete_worktree(&sid("a")).unwrap());
    assert!(!store.delete_worktree(&sid("a")).unwrap(), "already gone");
    assert_eq!(store.worktrees().unwrap().len(), 1);

    // Forgetting the session forgets its worktree record too.
    store.save(&session("b", T0, SessionStatus::Done)).unwrap();
    store.delete(&sid("b")).unwrap();
    assert!(store.worktree(&sid("b")).unwrap().is_none());
}

fn session_options_contract(store: Arc<dyn SessionStore>) {
    // Flowba may run a session before the hook has recorded it.
    assert!(store.options(&sid("new")).unwrap().is_none());
    let first = SessionOptions {
        model: "opus".into(),
        effort: "high".into(),
        mode: "plan".into(),
    };
    store.save_options(&sid("new"), &first).unwrap();
    assert_eq!(store.options(&sid("new")).unwrap(), Some(first));

    // upsert
    let second = SessionOptions {
        model: String::new(),
        effort: "low".into(),
        mode: "auto".into(),
    };
    store.save_options(&sid("new"), &second).unwrap();
    assert_eq!(store.options(&sid("new")).unwrap(), Some(second));
    assert!(store.options(&sid("other")).unwrap().is_none());
}

fn session_title_contract(store: Arc<dyn SessionStore>) {
    let id = sid("d1");

    // Nothing to write to before the session exists.
    assert!(!store.set_title(&id, "x", TitleSource::Prompt, T0).unwrap());
    assert!(!store.set_last_message(&id, "x", T0).unwrap());
    assert!(!store.mark_seen(&id, T0).unwrap());

    store
        .save(&session("d1", T0, SessionStatus::Active))
        .unwrap();
    let fresh = store.get(&id).unwrap().unwrap();
    assert_eq!(fresh.digest.title, None);
    assert!(!fresh.digest.has_unseen_message());

    // A title can be replaced by the same or a higher source, never a lower one.
    assert!(
        store
            .set_title(&id, "first prompt", TitleSource::Prompt, T0 + 1)
            .unwrap()
    );
    assert!(
        store
            .set_title(&id, "generated", TitleSource::Generated, T0 + 2)
            .unwrap()
    );
    assert!(
        store
            .set_title(&id, "claude's", TitleSource::Claude, T0 + 3)
            .unwrap()
    );
    assert!(
        store
            .set_title(&id, "claude's v2", TitleSource::Claude, T0 + 4)
            .unwrap()
    );
    assert!(
        !store
            .set_title(&id, "generated again", TitleSource::Generated, T0 + 5)
            .unwrap()
    );
    assert!(
        store
            .set_title(&id, "mine", TitleSource::User, T0 + 6)
            .unwrap()
    );
    assert!(
        !store
            .set_title(&id, "claude's v3", TitleSource::Claude, T0 + 7)
            .unwrap()
    );
    let d = store.get(&id).unwrap().unwrap().digest;
    assert_eq!(d.title.as_deref(), Some("mine"));
    assert_eq!(d.title_source, Some(TitleSource::User));
    assert_eq!(d.title_updated_at, Some(T0 + 6));
}

fn session_message_contract(store: Arc<dyn SessionStore>) {
    let id = sid("d1");
    store
        .save(&session("d1", T0, SessionStatus::Active))
        .unwrap();
    assert!(
        store
            .set_title(&id, "mine", TitleSource::User, T0 + 6)
            .unwrap()
    );

    // A new message is unseen until the user opens the session.
    assert!(store.set_last_message(&id, "all done", T0 + 10).unwrap());
    assert!(store.get(&id).unwrap().unwrap().digest.has_unseen_message());
    assert!(store.mark_seen(&id, T0 + 11).unwrap());
    let d = store.get(&id).unwrap().unwrap().digest;
    assert_eq!(d.last_message.as_deref(), Some("all done"));
    assert!(!d.has_unseen_message());
    assert!(store.set_last_message(&id, "one more", T0 + 12).unwrap());
    assert!(store.get(&id).unwrap().unwrap().digest.has_unseen_message());

    // The hook keeps saving the session on every event: that must not erase the digest.
    store
        .save(&session("d1", T0 + 20, SessionStatus::Waiting))
        .unwrap();
    let after = store.get(&id).unwrap().unwrap();
    assert_eq!(after.status, SessionStatus::Waiting);
    assert_eq!(after.digest.title.as_deref(), Some("mine"));
    assert_eq!(after.digest.last_message.as_deref(), Some("one more"));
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
fn memory_session_options() {
    session_options_contract(Arc::new(InMemorySessionStore::default()));
}

#[test]
fn memory_session_worktrees() {
    session_worktree_contract(Arc::new(InMemorySessionStore::default()));
}

#[test]
fn sqlite_session_worktrees() {
    session_worktree_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

#[test]
fn sqlite_session_options() {
    session_options_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

#[test]
fn memory_session_digest() {
    session_title_contract(Arc::new(InMemorySessionStore::default()));
    session_message_contract(Arc::new(InMemorySessionStore::default()));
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
fn sqlite_session_digest() {
    session_title_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
    session_message_contract(Arc::new(SqliteStore::open_in_memory().unwrap()));
}

#[test]
fn sqlite_migrates_a_beta3_database_keeping_its_sessions() {
    // A file made by beta.3 (schema version 1) must open with the new columns.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT NOT NULL, project TEXT NOT NULL,                  status TEXT NOT NULL, started_at INTEGER NOT NULL, last_event_at INTEGER NOT NULL,                  ended_at INTEGER);
             INSERT INTO sessions VALUES ('old1', '/dev/api', 'api', 'active', 1, 2, NULL);
             CREATE TABLE events (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,                  cwd TEXT NOT NULL, occurred_at INTEGER NOT NULL, hook_event TEXT NOT NULL,                  kind TEXT NOT NULL, subtype TEXT, tool_name TEXT, tool_use_id TEXT, summary TEXT NOT NULL,                  command TEXT, files_json TEXT NOT NULL DEFAULT '[]', result TEXT, origin TEXT NOT NULL,                  raw_json TEXT NOT NULL, dedupe_key TEXT NOT NULL UNIQUE);
             CREATE TABLE attention (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,                  event_id INTEGER NOT NULL, kind TEXT NOT NULL, message TEXT NOT NULL,                  created_at INTEGER NOT NULL, resolved_at INTEGER);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let store = SqliteStore::open(&path).unwrap();
    let old = SessionStore::get(&store, &sid("old1")).unwrap().unwrap();
    assert_eq!(old.project, "api");
    assert_eq!(old.digest.title, None);
    assert!(SessionStore::set_title(&store, &sid("old1"), "t", TitleSource::User, 5).unwrap());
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
