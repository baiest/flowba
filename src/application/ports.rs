//! Ports: the interfaces the application needs from the outside world.
//! Adapters (SQLite, in-memory, ...) implement them and are injected by the
//! composition roots, so the storage backend can change without touching
//! use cases.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use crate::domain::{
    AgentEvent, AttentionId, AttentionItem, AttentionKind, Event, EventId, Millis, NewAttention,
    NewEvent, PermissionAnswer, Session, SessionId, SessionOptions, TitleSource, Worktree,
    WorktreeStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(String);

impl StoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "store error: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppendOutcome {
    Inserted(Box<Event>),
    /// An event with the same dedupe key already exists; nothing changed.
    Duplicate,
}

pub trait EventStore: Send + Sync {
    fn append(&self, event: &NewEvent) -> StoreResult<AppendOutcome>;
    /// Events with id greater than `after`, oldest first, at most `limit`.
    fn since(&self, after: EventId, limit: usize) -> StoreResult<Vec<Event>>;
    /// The newest `limit` events, oldest first.
    fn recent(&self, limit: usize) -> StoreResult<Vec<Event>>;
    /// All events of one session, oldest first.
    fn by_session(&self, session: &SessionId) -> StoreResult<Vec<Event>>;
    /// The newest `limit` events of one session, oldest first.
    fn recent_in_session(&self, session: &SessionId, limit: usize) -> StoreResult<Vec<Event>>;
    /// Removes every event of one session; returns how many. Ids are never
    /// reused, and a removed event is no longer a duplicate.
    fn delete_session(&self, session: &SessionId) -> StoreResult<usize>;
}

pub trait SessionStore: Send + Sync {
    fn get(&self, id: &SessionId) -> StoreResult<Option<Session>>;
    /// Insert or replace.
    fn save(&self, session: &Session) -> StoreResult<()>;
    /// All sessions, most recent activity first.
    fn list(&self) -> StoreResult<Vec<Session>>;
    /// Returns false if there was no such session.
    fn delete(&self, id: &SessionId) -> StoreResult<bool>;
    /// Sets the title unless the current one comes from a higher-priority
    /// source (see `TitleSource`). Returns whether it was applied.
    fn set_title(
        &self,
        id: &SessionId,
        title: &str,
        source: TitleSource,
        at: Millis,
    ) -> StoreResult<bool>;
    /// Stores Claude's last message of a finished turn. False if no such session.
    fn set_last_message(&self, id: &SessionId, message: &str, at: Millis) -> StoreResult<bool>;
    /// The user opened the session. False if no such session.
    fn mark_seen(&self, id: &SessionId, at: Millis) -> StoreResult<bool>;
    /// How Flowba last ran this session (none if it never did).
    fn options(&self, id: &SessionId) -> StoreResult<Option<SessionOptions>>;
    /// Insert or replace; kept even before the hook records the session.
    fn save_options(&self, id: &SessionId, options: &SessionOptions) -> StoreResult<()>;
    /// The worktree Flowba made for this session, if any.
    fn worktree(&self, id: &SessionId) -> StoreResult<Option<Worktree>>;
    /// Every session that has a worktree.
    fn worktrees(&self) -> StoreResult<Vec<(SessionId, Worktree)>>;
    /// Insert or replace.
    fn save_worktree(&self, id: &SessionId, worktree: &Worktree) -> StoreResult<()>;
    /// The worktree is gone. False if there was none.
    fn delete_worktree(&self, id: &SessionId) -> StoreResult<bool>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeError {
    GitNotFound,
    NotARepo,
    /// git ran and refused; its message.
    Failed(String),
}

impl fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GitNotFound => f.write_str("git is not installed or not on PATH"),
            Self::NotARepo => f.write_str("the folder is not in a git repository"),
            Self::Failed(e) => write!(f, "git failed: {e}"),
        }
    }
}

impl std::error::Error for WorktreeError {}

/// Looks after the worktree + branch a session works on (Claude Code makes
/// them, with EnterWorktree).
pub trait WorktreeManager: Send + Sync {
    /// The top folder of the repository `dir` is in; `None` outside git.
    fn repo_root(&self, dir: &Path) -> Option<PathBuf>;
    fn status(&self, worktree: &Worktree) -> Result<WorktreeStatus, WorktreeError>;
    /// Removes the folder and deletes the branch. Without `force`, refuses
    /// when [`WorktreeStatus::is_clean`] is false.
    fn remove(&self, worktree: &Worktree, force: bool) -> Result<(), WorktreeError>;
}

pub trait AttentionStore: Send + Sync {
    fn raise(&self, item: &NewAttention) -> StoreResult<AttentionId>;
    /// Unresolved items, oldest first.
    fn pending(&self) -> StoreResult<Vec<AttentionItem>>;
    fn has_pending(&self, session: &SessionId, kind: AttentionKind) -> StoreResult<bool>;
    /// Returns false if the item does not exist or was already resolved.
    fn resolve(&self, id: AttentionId, at: Millis) -> StoreResult<bool>;
    /// Resolves every pending item of a session; returns how many.
    fn resolve_session(&self, session: &SessionId, at: Millis) -> StoreResult<usize>;
    /// Removes every item of a session, resolved or not; returns how many.
    fn delete_session(&self, session: &SessionId) -> StoreResult<usize>;
}

pub trait Clock: Send + Sync {
    fn now_millis(&self) -> Millis;
}

/// Why a Claude Code process could not be started or reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// `claude` is not installed or not on PATH.
    ClaudeNotFound,
    /// The process could not be started.
    Spawn(String),
    /// The session's process is no longer running.
    Closed,
    /// Writing to the process failed.
    Io(String),
    /// A model, effort or mode Flowba does not offer.
    InvalidOption(String),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClaudeNotFound => f.write_str("the `claude` command was not found on PATH"),
            Self::Spawn(e) => write!(f, "could not start Claude Code: {e}"),
            Self::Closed => f.write_str("the session is no longer running"),
            Self::Io(e) => write!(f, "could not talk to Claude Code: {e}"),
            Self::InvalidOption(v) => write!(f, "option not offered: {v}"),
        }
    }
}

impl std::error::Error for HostError {}

/// A running session: what to say to it and what it says back.
pub struct AgentHandle {
    pub control: Box<dyn AgentControl>,
    pub events: Receiver<AgentEvent>,
}

/// Runs Claude Code sessions without a terminal.
pub trait AgentHost: Send + Sync {
    /// A new conversation in `cwd`, or `resume` an existing one. `isolate`:
    /// Claude moves to a worktree and branch of its own before it changes code.
    fn start(
        &self,
        cwd: &Path,
        resume: Option<&SessionId>,
        options: &SessionOptions,
        isolate: bool,
    ) -> Result<AgentHandle, HostError>;
}

pub trait AgentControl: Send {
    fn send(&mut self, text: &str) -> Result<(), HostError>;
    /// Answers a `PermissionAsked`; `input` and `suggestions` are the ones
    /// that came with it.
    fn answer_permission(
        &mut self,
        request_id: &str,
        answer: PermissionAnswer,
        input: &str,
        suggestions: &str,
    ) -> Result<(), HostError>;
    /// Cuts the running turn short; the process stays alive.
    fn interrupt(&mut self) -> Result<(), HostError>;
    /// Changes how the session asks for permission (see
    /// [`crate::domain::PERMISSION_MODES`]).
    fn set_permission_mode(&mut self, mode: &str) -> Result<(), HostError>;
    /// Changes the model (an alias like `opus`; `default` for Claude's own).
    fn set_model(&mut self, model: &str) -> Result<(), HostError>;
    /// Changes the effort level (empty for Claude's own default).
    fn set_effort(&mut self, effort: &str) -> Result<(), HostError>;
    /// Ends the process (closing its input first, then forcing it).
    fn stop(&mut self);
}

/// Why the pull requests of a session could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrError {
    /// The GitHub CLI (`gh`) is not installed.
    GhNotFound,
    /// `gh` is not signed in.
    NotSignedIn,
    Failed(String),
}

/// Reads pull requests from GitHub.
pub trait PullRequestSource: Send + Sync {
    /// The pull requests at `urls` and those whose head is `branch` (in the
    /// repository of `cwd`), any state.
    fn find(
        &self,
        cwd: &std::path::Path,
        urls: &[String],
        branch: Option<&str>,
    ) -> Result<Vec<crate::application::pull_requests::PullRequest>, PrError>;
}
