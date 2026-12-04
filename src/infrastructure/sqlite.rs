//! SQLite adapter. One connection, WAL mode so the GUI can read while the hook
//! process writes. Implements every store port; inject it as each `Arc<dyn _>`.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::application::ports::{
    AppendOutcome, AttentionStore, EventStore, SessionStore, StoreError, StoreResult,
};
use crate::domain::{
    AttentionId, AttentionItem, AttentionKind, Event, EventId, EventKind, Millis, NewAttention,
    NewEvent, Origin, Session, SessionDigest, SessionId, SessionOptions, SessionStatus,
    TitleSource, Worktree,
};

/// Ordered schema migrations; index + 1 is the resulting `user_version`.
/// Never edit an existing entry: append a new one.
const MIGRATIONS: &[&str] = &[
    // 1: first schema.
    r#"
CREATE TABLE events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id   TEXT    NOT NULL,
    cwd          TEXT    NOT NULL,
    occurred_at  INTEGER NOT NULL,
    hook_event   TEXT    NOT NULL,
    kind         TEXT    NOT NULL,
    subtype      TEXT,
    tool_name    TEXT,
    tool_use_id  TEXT,
    summary      TEXT    NOT NULL,
    command      TEXT,
    files_json   TEXT    NOT NULL DEFAULT '[]',
    result       TEXT,
    origin       TEXT    NOT NULL,
    raw_json     TEXT    NOT NULL,
    dedupe_key   TEXT    NOT NULL UNIQUE
);
CREATE INDEX idx_events_session ON events(session_id, id);

CREATE TABLE sessions (
    id            TEXT    PRIMARY KEY,
    cwd           TEXT    NOT NULL,
    project       TEXT    NOT NULL,
    status        TEXT    NOT NULL,
    started_at    INTEGER NOT NULL,
    last_event_at INTEGER NOT NULL,
    ended_at      INTEGER
);
CREATE INDEX idx_sessions_recent ON sessions(last_event_at DESC);

CREATE TABLE attention (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id  TEXT    NOT NULL,
    event_id    INTEGER NOT NULL,
    kind        TEXT    NOT NULL,
    message     TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE INDEX idx_attention_open ON attention(session_id, kind) WHERE resolved_at IS NULL;
"#,
    // 2: session title and latest message (beta.4).
    r#"
ALTER TABLE sessions ADD COLUMN title            TEXT;
ALTER TABLE sessions ADD COLUMN title_source     TEXT;
ALTER TABLE sessions ADD COLUMN title_updated_at INTEGER;
ALTER TABLE sessions ADD COLUMN last_message     TEXT;
ALTER TABLE sessions ADD COLUMN last_message_at  INTEGER;
ALTER TABLE sessions ADD COLUMN seen_at          INTEGER;
"#,
    // 3: model, effort and permission mode of sessions Flowba runs (beta.5).
    r#"
CREATE TABLE session_options (
    session_id TEXT PRIMARY KEY,
    model      TEXT NOT NULL DEFAULT '',
    effort     TEXT NOT NULL DEFAULT '',
    mode       TEXT NOT NULL DEFAULT 'default'
);
"#,
    // 4: the worktree + branch each session works on (beta.5).
    r#"
CREATE TABLE session_worktrees (
    session_id TEXT PRIMARY KEY,
    repo_root  TEXT NOT NULL,
    path       TEXT NOT NULL,
    branch     TEXT NOT NULL,
    base       TEXT NOT NULL
);
"#,
];

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::new(format!("sqlite: {e}"))
    }
}

pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    /// Opens (creating if needed) the database file and runs pending migrations.
    pub fn open(path: impl AsRef<Path>) -> StoreResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| StoreError::new(format!("create {}: {e}", parent.display())))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> StoreResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> StoreResult<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        // Returns the resulting mode; in-memory databases stay "memory".
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> StoreResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| StoreError::new("sqlite connection poisoned"))
    }
}

fn migrate(conn: &Connection) -> StoreResult<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate() {
        let version = index as i64 + 1;
        if version <= current {
            continue;
        }
        conn.execute_batch(&format!(
            "BEGIN;\n{sql}\nPRAGMA user_version = {version};\nCOMMIT;"
        ))?;
    }
    Ok(())
}

fn conversion_error(column: usize, message: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        rusqlite::types::Type::Text,
        Box::<dyn std::error::Error + Send + Sync>::from(message),
    )
}

fn session_id_at(row: &Row<'_>, column: usize) -> rusqlite::Result<SessionId> {
    let raw: String = row.get(column)?;
    SessionId::new(raw).map_err(|e| conversion_error(column, e.to_string()))
}

const EVENT_COLUMNS: &str = "id, session_id, cwd, occurred_at, hook_event, kind, subtype, \
     tool_name, tool_use_id, summary, command, files_json, result, origin, raw_json, dedupe_key";

fn event_from_row(row: &Row<'_>) -> rusqlite::Result<Event> {
    let files_json: String = row.get(11)?;
    let files: Vec<String> =
        serde_json::from_str(&files_json).map_err(|e| conversion_error(11, e.to_string()))?;
    let origin: String = row.get(13)?;
    Ok(Event {
        id: EventId(row.get(0)?),
        data: NewEvent {
            session_id: session_id_at(row, 1)?,
            cwd: row.get(2)?,
            occurred_at: row.get(3)?,
            hook_event: row.get(4)?,
            kind: EventKind::parse(&row.get::<_, String>(5)?),
            subtype: row.get(6)?,
            tool_name: row.get(7)?,
            tool_use_id: row.get(8)?,
            summary: row.get(9)?,
            command: row.get(10)?,
            files,
            result: row.get(12)?,
            origin: Origin::parse(&origin)
                .ok_or_else(|| conversion_error(13, format!("unknown origin {origin}")))?,
            raw_json: row.get(14)?,
            dedupe_key: row.get(15)?,
        },
    })
}

impl EventStore for SqliteStore {
    fn append(&self, e: &NewEvent) -> StoreResult<AppendOutcome> {
        let conn = self.conn()?;
        let files_json =
            serde_json::to_string(&e.files).map_err(|err| StoreError::new(err.to_string()))?;
        let inserted = conn.execute(
            "INSERT INTO events (session_id, cwd, occurred_at, hook_event, kind, subtype, \
             tool_name, tool_use_id, summary, command, files_json, result, origin, raw_json, \
             dedupe_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
             ON CONFLICT(dedupe_key) DO NOTHING",
            params![
                e.session_id.as_str(),
                e.cwd,
                e.occurred_at,
                e.hook_event,
                e.kind.as_str(),
                e.subtype,
                e.tool_name,
                e.tool_use_id,
                e.summary,
                e.command,
                files_json,
                e.result,
                e.origin.as_str(),
                e.raw_json,
                e.dedupe_key,
            ],
        )?;
        if inserted == 0 {
            return Ok(AppendOutcome::Duplicate);
        }
        Ok(AppendOutcome::Inserted(Box::new(Event {
            id: EventId(conn.last_insert_rowid()),
            data: e.clone(),
        })))
    }

    fn since(&self, after: EventId, limit: usize) -> StoreResult<Vec<Event>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS} FROM events WHERE id > ?1 ORDER BY id LIMIT ?2"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(params![after.0, limit], event_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn recent(&self, limit: usize) -> StoreResult<Vec<Event>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT * FROM (SELECT {EVENT_COLUMNS} FROM events ORDER BY id DESC LIMIT ?1) ORDER BY id"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(params![limit], event_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn by_session(&self, session: &SessionId) -> StoreResult<Vec<Event>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS} FROM events WHERE session_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![session.as_str()], event_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn recent_in_session(&self, session: &SessionId, limit: usize) -> StoreResult<Vec<Event>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT * FROM (SELECT {EVENT_COLUMNS} FROM events WHERE session_id = ?1 \
             ORDER BY id DESC LIMIT ?2) ORDER BY id"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(params![session.as_str(), limit], event_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn delete_session(&self, session: &SessionId) -> StoreResult<usize> {
        // AUTOINCREMENT: ids of deleted rows are never handed out again.
        Ok(self.conn()?.execute(
            "DELETE FROM events WHERE session_id = ?1",
            params![session.as_str()],
        )?)
    }
}

fn session_from_row(row: &Row<'_>) -> rusqlite::Result<Session> {
    let status: String = row.get(3)?;
    Ok(Session {
        id: session_id_at(row, 0)?,
        cwd: row.get(1)?,
        project: row.get(2)?,
        status: SessionStatus::parse(&status)
            .ok_or_else(|| conversion_error(3, format!("unknown status {status}")))?,
        started_at: row.get(4)?,
        last_event_at: row.get(5)?,
        ended_at: row.get(6)?,
        digest: digest_from_row(row)?,
    })
}

fn digest_from_row(row: &Row<'_>) -> rusqlite::Result<SessionDigest> {
    let source: Option<String> = row.get(8)?;
    Ok(SessionDigest {
        title: row.get(7)?,
        title_source: match source {
            None => None,
            Some(s) => Some(
                TitleSource::parse(&s)
                    .ok_or_else(|| conversion_error(8, format!("unknown title source {s}")))?,
            ),
        },
        title_updated_at: row.get(9)?,
        last_message: row.get(10)?,
        last_message_at: row.get(11)?,
        seen_at: row.get(12)?,
    })
}

const SESSION_COLUMNS: &str = "id, cwd, project, status, started_at, last_event_at, ended_at,      title, title_source, title_updated_at, last_message, last_message_at, seen_at";

fn worktree_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Worktree> {
    Ok(Worktree {
        repo_root: r.get(0)?,
        path: r.get(1)?,
        branch: r.get(2)?,
        base: r.get(3)?,
    })
}

impl SessionStore for SqliteStore {
    fn get(&self, id: &SessionId) -> StoreResult<Option<Session>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"),
                params![id.as_str()],
                session_from_row,
            )
            .optional()?)
    }

    fn save(&self, s: &Session) -> StoreResult<()> {
        self.conn()?.execute(
            "INSERT INTO sessions (id, cwd, project, status, started_at, last_event_at, ended_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET cwd = excluded.cwd, project = excluded.project, \
             status = excluded.status, started_at = excluded.started_at, \
             last_event_at = excluded.last_event_at, ended_at = excluded.ended_at",
            params![
                s.id.as_str(),
                s.cwd,
                s.project,
                s.status.as_str(),
                s.started_at,
                s.last_event_at,
                s.ended_at,
            ],
        )?;
        Ok(())
    }

    fn list(&self) -> StoreResult<Vec<Session>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions ORDER BY last_event_at DESC, id"
        ))?;
        let rows = stmt.query_map([], session_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn delete(&self, id: &SessionId) -> StoreResult<bool> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM session_options WHERE session_id = ?1",
            params![id.as_str()],
        )?;
        conn.execute(
            "DELETE FROM session_worktrees WHERE session_id = ?1",
            params![id.as_str()],
        )?;
        let removed = conn.execute("DELETE FROM sessions WHERE id = ?1", params![id.as_str()])?;
        Ok(removed == 1)
    }

    fn options(&self, id: &SessionId) -> StoreResult<Option<SessionOptions>> {
        Ok(self
            .conn()?
            .query_row(
                "SELECT model, effort, mode FROM session_options WHERE session_id = ?1",
                params![id.as_str()],
                |r| {
                    Ok(SessionOptions {
                        model: r.get(0)?,
                        effort: r.get(1)?,
                        mode: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    fn worktree(&self, id: &SessionId) -> StoreResult<Option<Worktree>> {
        Ok(self
            .conn()?
            .query_row(
                "SELECT repo_root, path, branch, base FROM session_worktrees WHERE session_id = ?1",
                params![id.as_str()],
                worktree_from_row,
            )
            .optional()?)
    }

    fn worktrees(&self) -> StoreResult<Vec<(SessionId, Worktree)>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT repo_root, path, branch, base, session_id FROM session_worktrees              ORDER BY session_id",
        )?;
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(4)?;
            Ok((id, worktree_from_row(r)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, worktree) = row?;
            if let Ok(id) = SessionId::new(id) {
                out.push((id, worktree));
            }
        }
        Ok(out)
    }

    fn save_worktree(&self, id: &SessionId, w: &Worktree) -> StoreResult<()> {
        self.conn()?.execute(
            "INSERT INTO session_worktrees (session_id, repo_root, path, branch, base)              VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(session_id) DO UPDATE SET              repo_root = excluded.repo_root, path = excluded.path,              branch = excluded.branch, base = excluded.base",
            params![id.as_str(), w.repo_root, w.path, w.branch, w.base],
        )?;
        Ok(())
    }

    fn delete_worktree(&self, id: &SessionId) -> StoreResult<bool> {
        let removed = self.conn()?.execute(
            "DELETE FROM session_worktrees WHERE session_id = ?1",
            params![id.as_str()],
        )?;
        Ok(removed == 1)
    }

    fn save_options(&self, id: &SessionId, options: &SessionOptions) -> StoreResult<()> {
        self.conn()?.execute(
            "INSERT INTO session_options (session_id, model, effort, mode) VALUES (?1, ?2, ?3, ?4)              ON CONFLICT(session_id) DO UPDATE SET model = excluded.model,              effort = excluded.effort, mode = excluded.mode",
            params![
                id.as_str(),
                options.model,
                options.effort,
                options.mode
            ],
        )?;
        Ok(())
    }

    fn set_title(
        &self,
        id: &SessionId,
        title: &str,
        source: TitleSource,
        at: Millis,
    ) -> StoreResult<bool> {
        // One statement, so the priority check and the write cannot race with
        // the hook process.
        let changed = self.conn()?.execute(
            "UPDATE sessions SET title = ?2, title_source = ?3, title_updated_at = ?4              WHERE id = ?1 AND (CASE COALESCE(title_source, '')                  WHEN 'user' THEN 3 WHEN 'claude' THEN 2 WHEN 'generated' THEN 1 ELSE 0 END)                  <= (CASE ?3 WHEN 'user' THEN 3 WHEN 'claude' THEN 2 WHEN 'generated' THEN 1 ELSE 0 END)",
            params![id.as_str(), title, source.as_str(), at],
        )?;
        Ok(changed == 1)
    }

    fn set_last_message(&self, id: &SessionId, message: &str, at: Millis) -> StoreResult<bool> {
        let changed = self.conn()?.execute(
            "UPDATE sessions SET last_message = ?2, last_message_at = ?3 WHERE id = ?1",
            params![id.as_str(), message, at],
        )?;
        Ok(changed == 1)
    }

    fn mark_seen(&self, id: &SessionId, at: Millis) -> StoreResult<bool> {
        let changed = self.conn()?.execute(
            "UPDATE sessions SET seen_at = ?2 WHERE id = ?1",
            params![id.as_str(), at],
        )?;
        Ok(changed == 1)
    }
}

fn attention_from_row(row: &Row<'_>) -> rusqlite::Result<AttentionItem> {
    let kind: String = row.get(3)?;
    Ok(AttentionItem {
        id: AttentionId(row.get(0)?),
        session_id: session_id_at(row, 1)?,
        event_id: EventId(row.get(2)?),
        kind: AttentionKind::parse(&kind)
            .ok_or_else(|| conversion_error(3, format!("unknown attention kind {kind}")))?,
        message: row.get(4)?,
        created_at: row.get(5)?,
        resolved_at: row.get(6)?,
    })
}

impl AttentionStore for SqliteStore {
    fn raise(&self, a: &NewAttention) -> StoreResult<AttentionId> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO attention (session_id, event_id, kind, message, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                a.session_id.as_str(),
                a.event_id.0,
                a.kind.as_str(),
                a.message,
                a.created_at,
            ],
        )?;
        Ok(AttentionId(conn.last_insert_rowid()))
    }

    fn pending(&self) -> StoreResult<Vec<AttentionItem>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, session_id, event_id, kind, message, created_at, resolved_at \
             FROM attention WHERE resolved_at IS NULL ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], attention_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn has_pending(&self, session: &SessionId, kind: AttentionKind) -> StoreResult<bool> {
        Ok(self.conn()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM attention \
             WHERE session_id = ?1 AND kind = ?2 AND resolved_at IS NULL)",
            params![session.as_str(), kind.as_str()],
            |r| r.get(0),
        )?)
    }

    fn resolve(&self, id: AttentionId, at: Millis) -> StoreResult<bool> {
        let changed = self.conn()?.execute(
            "UPDATE attention SET resolved_at = ?2 WHERE id = ?1 AND resolved_at IS NULL",
            params![id.0, at],
        )?;
        Ok(changed == 1)
    }

    fn resolve_session(&self, session: &SessionId, at: Millis) -> StoreResult<usize> {
        Ok(self.conn()?.execute(
            "UPDATE attention SET resolved_at = ?2 WHERE session_id = ?1 AND resolved_at IS NULL",
            params![session.as_str(), at],
        )?)
    }

    fn delete_session(&self, session: &SessionId) -> StoreResult<usize> {
        Ok(self.conn()?.execute(
            "DELETE FROM attention WHERE session_id = ?1",
            params![session.as_str()],
        )?)
    }
}
