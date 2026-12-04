//! Built-in observers of the event bus.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::normalize::truncate;
use super::observer::EventObserver;
use super::ports::{AttentionStore, EventStore, SessionStore, StoreError};
use super::timeline::Timeline;
use crate::domain::{
    AttentionKind, Event, EventKind, NewAttention, Session, SessionStatus, TitleSource,
    project_name_from_cwd,
};

/// Subtype the normalizer gives a tool call the user cancelled (Esc).
const INTERRUPT: &str = "interrupt";
/// How far back [`BlockDetector`] looks for the turn's last tool call.
const BLOCK_LOOKBACK_EVENTS: usize = 50;
const BLOCK_ERROR_MAX_CHARS: usize = 160;
/// Claude's final message is kept up to this size (the payload has the rest).
const LAST_MESSAGE_MAX_CHARS: usize = 2000;
/// A session titled after its first prompt is cut to this size.
const PROMPT_TITLE_MAX_CHARS: usize = 60;

/// Keeps each session's status, project and timestamps up to date.
pub struct SessionTracker {
    sessions: Arc<dyn SessionStore>,
}

impl SessionTracker {
    pub fn new(sessions: Arc<dyn SessionStore>) -> Self {
        Self { sessions }
    }
}

impl EventObserver for SessionTracker {
    fn name(&self) -> &'static str {
        "session_tracker"
    }

    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        let e = &event.data;
        let mut session = self
            .sessions
            .get(&e.session_id)?
            .unwrap_or_else(|| Session {
                id: e.session_id.clone(),
                cwd: e.cwd.clone(),
                project: project_name_from_cwd(&e.cwd),
                status: SessionStatus::Active,
                started_at: e.occurred_at,
                last_event_at: e.occurred_at,
                ended_at: None,
                digest: Default::default(),
            });

        if session.cwd.is_empty() && !e.cwd.is_empty() {
            session.cwd = e.cwd.clone();
            session.project = project_name_from_cwd(&e.cwd);
        }
        let interrupted =
            e.kind == EventKind::ToolFailed && e.subtype.as_deref() == Some(INTERRUPT);
        if interrupted {
            // Esc hands control back to the user; nothing broke.
            session.status = SessionStatus::Waiting;
        } else if let Some(status) = SessionStatus::after(&e.kind) {
            session.status = status;
        }
        session.last_event_at = session.last_event_at.max(e.occurred_at);
        session.ended_at = match e.kind {
            EventKind::SessionEnded => Some(e.occurred_at),
            EventKind::SessionStarted => None,
            _ => session.ended_at,
        };

        self.sessions.save(&session)
    }
}

/// Keeps what a session is about and its latest word: the title Claude Code
/// sends (`session_title`), the first prompt as a fallback title, and Claude's
/// final message of each finished turn (`last_assistant_message` of `Stop`).
/// Subscribe it after [`SessionTracker`], which creates the session. A payload
/// without these fields is simply ignored.
pub struct DigestRecorder {
    sessions: Arc<dyn SessionStore>,
}

impl DigestRecorder {
    pub fn new(sessions: Arc<dyn SessionStore>) -> Self {
        Self { sessions }
    }

    fn text_field(payload: &serde_json::Value, key: &str) -> Option<String> {
        let value = payload.get(key)?.as_str()?.trim();
        (!value.is_empty()).then(|| value.to_string())
    }
}

impl EventObserver for DigestRecorder {
    fn name(&self) -> &'static str {
        "digest_recorder"
    }

    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        let e = &event.data;
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(&e.raw_json) else {
            return Ok(());
        };
        if let Some(title) = Self::text_field(&payload, "session_title") {
            self.sessions
                .set_title(&e.session_id, &title, TitleSource::Claude, e.occurred_at)?;
        }
        match e.kind {
            EventKind::PromptSubmitted => {
                let untitled = self
                    .sessions
                    .get(&e.session_id)?
                    .is_some_and(|s| s.digest.title.is_none());
                if let Some(prompt) = Self::text_field(&payload, "prompt").filter(|_| untitled) {
                    let first_line = prompt.lines().next().unwrap_or_default();
                    let title = truncate(first_line, PROMPT_TITLE_MAX_CHARS);
                    self.sessions.set_title(
                        &e.session_id,
                        &title,
                        TitleSource::Prompt,
                        e.occurred_at,
                    )?;
                }
            }
            EventKind::TurnStopped => {
                if let Some(message) = Self::text_field(&payload, "last_assistant_message") {
                    let message = truncate(&message, LAST_MESSAGE_MAX_CHARS);
                    self.sessions
                        .set_last_message(&e.session_id, &message, e.occurred_at)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Feeds the in-memory [`Timeline`] projection and flags when it changed, so
/// the GUI re-renders only when needed. Holds no UI types.
pub struct TimelineFeed {
    timeline: Arc<Mutex<Timeline>>,
    dirty: AtomicBool,
}

impl TimelineFeed {
    pub fn new(timeline: Arc<Mutex<Timeline>>) -> Self {
        Self {
            timeline,
            dirty: AtomicBool::new(false),
        }
    }

    /// True if the timeline changed since the last call.
    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::SeqCst)
    }
}

impl EventObserver for TimelineFeed {
    fn name(&self) -> &'static str {
        "timeline_feed"
    }

    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        let mut timeline = self
            .timeline
            .lock()
            .map_err(|_| StoreError::new("timeline lock poisoned"))?;
        if timeline.apply(event) {
            self.dirty.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// Raises a `Blocked` item when Claude ends its turn right after a tool
/// failed: the work stopped on an error and a human has to look. Only
/// observed facts are used (the turn's last tool call failed); a user
/// interrupt (Esc) is not a block. Resolved like any other item, when the
/// session gets a new prompt or ends.
pub struct BlockDetector {
    events: Arc<dyn EventStore>,
    attention: Arc<dyn AttentionStore>,
}

impl BlockDetector {
    pub fn new(events: Arc<dyn EventStore>, attention: Arc<dyn AttentionStore>) -> Self {
        Self { events, attention }
    }

    /// The failed call that ended the current turn, if any.
    fn failure_ending_turn(&self, stop: &Event) -> Result<Option<Event>, StoreError> {
        let session = &stop.data.session_id;
        let recent = self
            .events
            .recent_in_session(session, BLOCK_LOOKBACK_EVENTS)?;
        for e in recent.into_iter().rev().filter(|e| e.id < stop.id) {
            match e.data.kind {
                EventKind::PromptSubmitted => return Ok(None),
                EventKind::ToolFailed if e.data.subtype.as_deref() == Some(INTERRUPT) => {
                    return Ok(None);
                }
                EventKind::ToolFailed => return Ok(Some(e)),
                EventKind::ToolStarted
                | EventKind::ToolFinished
                | EventKind::PermissionRequested => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    }
}

impl EventObserver for BlockDetector {
    fn name(&self) -> &'static str {
        "block_detector"
    }

    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        if event.data.kind != EventKind::TurnStopped {
            return Ok(());
        }
        let session = &event.data.session_id;
        if self
            .attention
            .has_pending(session, AttentionKind::Blocked)?
        {
            return Ok(());
        }
        let Some(failed) = self.failure_ending_turn(event)? else {
            return Ok(());
        };
        let what = failed
            .data
            .summary
            .strip_prefix("Falló · ")
            .unwrap_or(&failed.data.summary);
        let mut message = format!("Claude terminó su turno tras un fallo en {what}");
        if let Some(error) = failed.data.result.as_deref().and_then(|r| r.lines().next()) {
            let error: String = error.chars().take(BLOCK_ERROR_MAX_CHARS).collect();
            message.push_str(&format!(": {error}"));
        }
        self.attention
            .raise(&NewAttention {
                session_id: session.clone(),
                event_id: failed.id,
                kind: AttentionKind::Blocked,
                message,
                created_at: event.data.occurred_at,
            })
            .map(|_| ())
    }
}

/// Raises attention items when Claude needs a human, and resolves them when
/// the session moves on (the human answered in the terminal) or ends.
pub struct AttentionDetector {
    attention: Arc<dyn AttentionStore>,
}

impl AttentionDetector {
    pub fn new(attention: Arc<dyn AttentionStore>) -> Self {
        Self { attention }
    }

    fn raise(&self, event: &Event, kind: AttentionKind, message: String) -> Result<(), StoreError> {
        let e = &event.data;
        if self.attention.has_pending(&e.session_id, kind)? {
            return Ok(());
        }
        self.attention
            .raise(&NewAttention {
                session_id: e.session_id.clone(),
                event_id: event.id,
                kind,
                message,
                created_at: e.occurred_at,
            })
            .map(|_| ())
    }
}

impl EventObserver for AttentionDetector {
    fn name(&self) -> &'static str {
        "attention_detector"
    }

    fn on_event(&self, event: &Event) -> Result<(), StoreError> {
        let e = &event.data;
        match &e.kind {
            EventKind::PermissionRequested => {
                let tool = e.tool_name.as_deref().unwrap_or("una herramienta");
                // One short line; the full command is in the timeline.
                let what = crate::application::normalize::short_action(
                    tool,
                    e.command.as_deref(),
                    e.files.first().map(String::as_str),
                    None,
                );
                self.raise(event, AttentionKind::Permission, format!("Permiso: {what}"))
            }
            EventKind::Notification => match e.subtype.as_deref() {
                Some("permission_prompt") => {
                    self.raise(event, AttentionKind::Permission, e.summary.clone())
                }
                Some("idle_prompt") | Some("elicitation_dialog") => {
                    self.raise(event, AttentionKind::Input, e.summary.clone())
                }
                _ => Ok(()),
            },
            // The session moved on: whatever it was waiting for was answered.
            EventKind::PromptSubmitted
            | EventKind::ToolFinished
            | EventKind::ToolFailed
            | EventKind::SessionEnded => self
                .attention
                .resolve_session(&e.session_id, e.occurred_at)
                .map(|_| ()),
            _ => Ok(()),
        }
    }
}
