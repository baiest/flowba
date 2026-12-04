//! Sessions Flowba runs itself (no terminal): the processes, their events and
//! what each one is doing. Lives on the Slint thread.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use flowba::application::live::{LiveState, PermissionPrompt};
use flowba::application::ports::{AgentControl, AgentHost, HostError};
use flowba::domain::{AgentEvent, PermissionAnswer, SessionId};

struct Entry {
    /// Stands for the session until Claude Code names it (first message).
    local: String,
    cwd: PathBuf,
    control: Box<dyn AgentControl>,
    events: Receiver<AgentEvent>,
    state: LiveState,
}

impl Entry {
    fn is(&self, selected: &str) -> bool {
        self.local == selected
            || self
                .state
                .session
                .as_ref()
                .is_some_and(|s| s.as_str() == selected)
    }
}

/// What the detail view needs to know about a live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveView {
    pub cwd: PathBuf,
    pub busy: bool,
    pub ended: bool,
    pub failed: bool,
    pub text: String,
    /// The tool running now.
    pub tool: Option<String>,
    pub permission: Option<PermissionPrompt>,
}

pub struct LiveSessions {
    host: Arc<dyn AgentHost>,
    entries: RefCell<Vec<Entry>>,
    next: Cell<u32>,
}

impl LiveSessions {
    pub fn new(host: Arc<dyn AgentHost>) -> Self {
        Self {
            host,
            entries: RefCell::default(),
            next: Cell::new(1),
        }
    }

    /// Starts a new conversation in `cwd`; returns the key to select it by.
    pub fn start(&self, cwd: &Path) -> Result<String, HostError> {
        let handle = self.host.start(cwd, None)?;
        let local = format!("new-{}", self.next.get());
        self.next.set(self.next.get() + 1);
        self.entries.borrow_mut().push(Entry {
            local: local.clone(),
            cwd: cwd.to_path_buf(),
            control: handle.control,
            events: handle.events,
            state: LiveState::default(),
        });
        Ok(local)
    }

    /// Whether Flowba already runs this session.
    pub fn runs(&self, session: &str) -> bool {
        self.entries.borrow().iter().any(|e| e.is(session))
    }

    /// Reopens an existing conversation inside Flowba. Its id is known from
    /// the start, so it is selected by that id.
    pub fn resume(&self, cwd: &Path, session: &SessionId) -> Result<(), HostError> {
        if self.runs(session.as_str()) {
            return Ok(());
        }
        let handle = self.host.start(cwd, Some(session))?;
        self.entries.borrow_mut().push(Entry {
            local: session.as_str().to_string(),
            cwd: cwd.to_path_buf(),
            control: handle.control,
            events: handle.events,
            state: LiveState {
                session: Some(session.clone()),
                ..LiveState::default()
            },
        });
        Ok(())
    }

    /// Takes in what the processes reported. Returns `(local key, session id)`
    /// for sessions Claude Code just named, so a selection can follow.
    pub fn pump(&self) -> Vec<(String, SessionId)> {
        let mut named = Vec::new();
        for entry in self.entries.borrow_mut().iter_mut() {
            while let Ok(event) = entry.events.try_recv() {
                if let AgentEvent::Started { session } = &event {
                    named.push((entry.local.clone(), session.clone()));
                }
                entry.state.apply(&event);
            }
        }
        named
    }

    pub fn view(&self, selected: &str) -> Option<LiveView> {
        let entries = self.entries.borrow();
        let entry = entries.iter().find(|e| e.is(selected))?;
        Some(LiveView {
            cwd: entry.cwd.clone(),
            busy: entry.state.busy,
            ended: entry.state.ended,
            failed: entry.state.failed,
            text: entry.state.text.clone(),
            tool: entry.state.tool.as_ref().map(|(_, s)| s.clone()),
            permission: entry.state.permission.clone(),
        })
    }

    pub fn send(&self, selected: &str, text: &str) -> Result<(), HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        entry.control.send(text)?;
        entry.state.begin_turn();
        Ok(())
    }

    pub fn interrupt(&self, selected: &str) -> Result<(), HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        entry.control.interrupt()
    }

    pub fn answer(&self, selected: &str, answer: PermissionAnswer) -> Result<(), HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        let Some(prompt) = entry.state.permission.take() else {
            return Ok(());
        };
        entry.control.answer_permission(
            &prompt.request_id,
            answer,
            &prompt.input,
            &prompt.suggestions,
        )
    }

    /// Ends the process of the selected session and forgets it.
    pub fn stop(&self, selected: &str) {
        let mut entries = self.entries.borrow_mut();
        if let Some(i) = entries.iter().position(|e| e.is(selected)) {
            entries.remove(i).control.stop();
        }
    }

    /// Closes every process (Flowba is quitting).
    pub fn stop_all(&self) {
        for mut entry in self.entries.borrow_mut().drain(..) {
            entry.control.stop();
        }
    }
}
