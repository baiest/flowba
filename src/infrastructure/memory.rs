//! In-memory adapters: used by tests and UI prototypes, and living proof that
//! the ports are not tied to SQLite.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::application::ports::{
    AppendOutcome, AttentionStore, Clock, EventStore, SessionStore, StoreError, StoreResult,
};
use crate::domain::{
    AttentionId, AttentionItem, AttentionKind, Event, EventId, Millis, NewAttention, NewEvent,
    Session, SessionId, SessionOptions, TitleSource, Worktree,
};

fn lock<T>(m: &Mutex<T>) -> StoreResult<std::sync::MutexGuard<'_, T>> {
    m.lock()
        .map_err(|_| StoreError::new("in-memory store poisoned"))
}

#[derive(Default)]
struct EventsInner {
    events: Vec<Event>,
    keys: HashSet<String>,
    last_id: i64,
}

#[derive(Default)]
pub struct InMemoryEventStore {
    inner: Mutex<EventsInner>,
}

impl EventStore for InMemoryEventStore {
    fn append(&self, event: &NewEvent) -> StoreResult<AppendOutcome> {
        let mut inner = lock(&self.inner)?;
        if !inner.keys.insert(event.dedupe_key.clone()) {
            return Ok(AppendOutcome::Duplicate);
        }
        inner.last_id += 1;
        let stored = Event {
            id: EventId(inner.last_id),
            data: event.clone(),
        };
        inner.events.push(stored.clone());
        Ok(AppendOutcome::Inserted(Box::new(stored)))
    }

    fn since(&self, after: EventId, limit: usize) -> StoreResult<Vec<Event>> {
        Ok(lock(&self.inner)?
            .events
            .iter()
            .filter(|e| e.id > after)
            .take(limit)
            .cloned()
            .collect())
    }

    fn recent(&self, limit: usize) -> StoreResult<Vec<Event>> {
        let inner = lock(&self.inner)?;
        let start = inner.events.len().saturating_sub(limit);
        Ok(inner.events[start..].to_vec())
    }

    fn by_session(&self, session: &SessionId) -> StoreResult<Vec<Event>> {
        Ok(lock(&self.inner)?
            .events
            .iter()
            .filter(|e| &e.data.session_id == session)
            .cloned()
            .collect())
    }

    fn recent_in_session(&self, session: &SessionId, limit: usize) -> StoreResult<Vec<Event>> {
        let mut tail: Vec<Event> = lock(&self.inner)?
            .events
            .iter()
            .rev()
            .filter(|e| &e.data.session_id == session)
            .take(limit)
            .cloned()
            .collect();
        tail.reverse();
        Ok(tail)
    }

    fn delete_session(&self, session: &SessionId) -> StoreResult<usize> {
        let mut inner = lock(&self.inner)?;
        let EventsInner { events, keys, .. } = &mut *inner;
        let before = events.len();
        events.retain(|e| {
            let keep = &e.data.session_id != session;
            if !keep {
                keys.remove(&e.data.dedupe_key);
            }
            keep
        });
        Ok(before - events.len())
    }
}

#[derive(Default)]
pub struct InMemorySessionStore {
    sessions: Mutex<HashMap<SessionId, Session>>,
    options: Mutex<HashMap<SessionId, SessionOptions>>,
    worktrees: Mutex<HashMap<SessionId, Worktree>>,
}

impl SessionStore for InMemorySessionStore {
    fn get(&self, id: &SessionId) -> StoreResult<Option<Session>> {
        Ok(lock(&self.sessions)?.get(id).cloned())
    }

    fn save(&self, session: &Session) -> StoreResult<()> {
        let mut sessions = lock(&self.sessions)?;
        let mut stored = session.clone();
        // Like the SQL adapter: `save` never touches the digest of an existing session.
        if let Some(old) = sessions.get(&session.id) {
            stored.digest = old.digest.clone();
        }
        sessions.insert(session.id.clone(), stored);
        Ok(())
    }

    fn list(&self) -> StoreResult<Vec<Session>> {
        let mut all: Vec<Session> = lock(&self.sessions)?.values().cloned().collect();
        all.sort_by(|a, b| {
            b.last_event_at
                .cmp(&a.last_event_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(all)
    }

    fn delete(&self, id: &SessionId) -> StoreResult<bool> {
        lock(&self.options)?.remove(id);
        lock(&self.worktrees)?.remove(id);
        Ok(lock(&self.sessions)?.remove(id).is_some())
    }

    fn options(&self, id: &SessionId) -> StoreResult<Option<SessionOptions>> {
        Ok(lock(&self.options)?.get(id).cloned())
    }

    fn worktree(&self, id: &SessionId) -> StoreResult<Option<Worktree>> {
        Ok(lock(&self.worktrees)?.get(id).cloned())
    }

    fn worktrees(&self) -> StoreResult<Vec<(SessionId, Worktree)>> {
        let mut all: Vec<_> = lock(&self.worktrees)?
            .iter()
            .map(|(id, w)| (id.clone(), w.clone()))
            .collect();
        all.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        Ok(all)
    }

    fn save_worktree(&self, id: &SessionId, worktree: &Worktree) -> StoreResult<()> {
        lock(&self.worktrees)?.insert(id.clone(), worktree.clone());
        Ok(())
    }

    fn delete_worktree(&self, id: &SessionId) -> StoreResult<bool> {
        Ok(lock(&self.worktrees)?.remove(id).is_some())
    }

    fn save_options(&self, id: &SessionId, options: &SessionOptions) -> StoreResult<()> {
        lock(&self.options)?.insert(id.clone(), options.clone());
        Ok(())
    }

    fn set_title(
        &self,
        id: &SessionId,
        title: &str,
        source: TitleSource,
        at: Millis,
    ) -> StoreResult<bool> {
        let mut sessions = lock(&self.sessions)?;
        let Some(session) = sessions.get_mut(id) else {
            return Ok(false);
        };
        let digest = &mut session.digest;
        if digest.title_source.is_some_and(|current| current > source) {
            return Ok(false);
        }
        digest.title = Some(title.to_string());
        digest.title_source = Some(source);
        digest.title_updated_at = Some(at);
        Ok(true)
    }

    fn set_last_message(&self, id: &SessionId, message: &str, at: Millis) -> StoreResult<bool> {
        let mut sessions = lock(&self.sessions)?;
        let Some(session) = sessions.get_mut(id) else {
            return Ok(false);
        };
        session.digest.last_message = Some(message.to_string());
        session.digest.last_message_at = Some(at);
        Ok(true)
    }

    fn mark_seen(&self, id: &SessionId, at: Millis) -> StoreResult<bool> {
        let mut sessions = lock(&self.sessions)?;
        let Some(session) = sessions.get_mut(id) else {
            return Ok(false);
        };
        session.digest.seen_at = Some(at);
        Ok(true)
    }
}

#[derive(Default)]
pub struct InMemoryAttentionStore {
    items: Mutex<Vec<AttentionItem>>,
    last_id: AtomicI64,
}

impl AttentionStore for InMemoryAttentionStore {
    fn raise(&self, item: &NewAttention) -> StoreResult<AttentionId> {
        let mut items = lock(&self.items)?;
        let id = AttentionId(self.last_id.fetch_add(1, Ordering::SeqCst) + 1);
        items.push(AttentionItem {
            id,
            session_id: item.session_id.clone(),
            event_id: item.event_id,
            kind: item.kind,
            message: item.message.clone(),
            created_at: item.created_at,
            resolved_at: None,
        });
        Ok(id)
    }

    fn pending(&self) -> StoreResult<Vec<AttentionItem>> {
        let mut pending: Vec<AttentionItem> = lock(&self.items)?
            .iter()
            .filter(|i| i.resolved_at.is_none())
            .cloned()
            .collect();
        pending.sort_by_key(|i| (i.created_at, i.id));
        Ok(pending)
    }

    fn has_pending(&self, session: &SessionId, kind: AttentionKind) -> StoreResult<bool> {
        Ok(lock(&self.items)?
            .iter()
            .any(|i| i.resolved_at.is_none() && &i.session_id == session && i.kind == kind))
    }

    fn resolve(&self, id: AttentionId, at: Millis) -> StoreResult<bool> {
        let mut items = lock(&self.items)?;
        match items
            .iter_mut()
            .find(|i| i.id == id && i.resolved_at.is_none())
        {
            Some(item) => {
                item.resolved_at = Some(at);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn resolve_session(&self, session: &SessionId, at: Millis) -> StoreResult<usize> {
        let mut count = 0;
        for item in lock(&self.items)?
            .iter_mut()
            .filter(|i| i.resolved_at.is_none() && &i.session_id == session)
        {
            item.resolved_at = Some(at);
            count += 1;
        }
        Ok(count)
    }

    fn delete_session(&self, session: &SessionId) -> StoreResult<usize> {
        let mut items = lock(&self.items)?;
        let before = items.len();
        items.retain(|i| &i.session_id != session);
        Ok(before - items.len())
    }
}

/// A clock tests can set and advance.
#[derive(Debug)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(start: Millis) -> Self {
        Self(AtomicI64::new(start))
    }

    pub fn set(&self, value: Millis) {
        self.0.store(value, Ordering::SeqCst);
    }

    pub fn advance(&self, by: Millis) {
        self.0.fetch_add(by, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_millis(&self) -> Millis {
        self.0.load(Ordering::SeqCst)
    }
}
