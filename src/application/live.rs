//! What a session run inside Flowba is doing right now, built from the events
//! its Claude Code process reports.

use crate::domain::{AgentEvent, SessionId};

/// A tool waiting for the person's yes or no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPrompt {
    pub request_id: String,
    pub summary: String,
    pub input: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LiveState {
    /// Known after the first message: Claude Code names the session then.
    pub session: Option<SessionId>,
    /// A turn is running.
    pub busy: bool,
    /// Claude's answer so far in the current turn.
    pub text: String,
    /// The tool running now, as a short description.
    pub tool: Option<(String, String)>,
    pub permission: Option<PermissionPrompt>,
    /// The process is gone.
    pub ended: bool,
    /// The last turn ended in an error.
    pub failed: bool,
}

impl LiveState {
    /// The person sent a message: a new turn begins.
    pub fn begin_turn(&mut self) {
        self.busy = true;
        self.text.clear();
        self.tool = None;
        self.permission = None;
        self.failed = false;
    }

    pub fn apply(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Started { session } => self.session = Some(session.clone()),
            AgentEvent::Text(piece) => {
                self.busy = true;
                self.text.push_str(piece);
            }
            AgentEvent::ToolStarted { id, summary } => {
                self.busy = true;
                self.tool = Some((id.clone(), summary.clone()));
            }
            AgentEvent::ToolFinished { id, .. } => {
                if self.tool.as_ref().is_some_and(|(tool_id, _)| tool_id == id) {
                    self.tool = None;
                }
            }
            AgentEvent::PermissionAsked {
                request_id,
                summary,
                input,
                ..
            } => {
                self.permission = Some(PermissionPrompt {
                    request_id: request_id.clone(),
                    summary: summary.clone(),
                    input: input.clone(),
                });
            }
            AgentEvent::TurnEnded { ok, .. } => {
                self.busy = false;
                self.tool = None;
                self.permission = None;
                self.failed = !ok;
            }
            AgentEvent::Exited => {
                self.busy = false;
                self.tool = None;
                self.permission = None;
                self.ended = true;
            }
        }
    }
}
