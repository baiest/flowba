//! What a session run inside Flowba is doing right now, built from the events
//! its Claude Code process reports.

use std::collections::{HashMap, VecDeque};

use crate::domain::{AgentEvent, SessionId};

/// A tool waiting for the person's yes or no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPrompt {
    pub request_id: String,
    pub tool: String,
    pub summary: String,
    pub input: String,
    /// "Allow from now on" options; `[]` when there are none.
    pub suggestions: String,
    /// The sub-agent asking (its description), if it is not the main agent.
    pub subagent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentStatus {
    Running,
    Done,
    Failed,
}

/// A sub-agent Claude launched (Agent/Task tool), as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    /// The tool call that launched it.
    pub id: String,
    pub description: String,
    /// `general-purpose`, `Explore`...
    pub kind: String,
    /// What it is doing now (Claude's short description).
    pub activity: String,
    pub tool_uses: u32,
    pub tokens: u64,
    pub duration_ms: u64,
    /// The last thing it wrote.
    pub last_text: String,
    pub status: SubagentStatus,
    /// Its report, once done.
    pub summary: String,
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
    /// Requests waiting for an answer, oldest first. Each one blocks its
    /// agent, so none may be dropped.
    pub permissions: VecDeque<PermissionPrompt>,
    /// Sub-agents of the current turn, in launch order; running ones stay
    /// across turns.
    pub subagents: Vec<Subagent>,
    /// Tool call id -> the sub-agent that made it.
    subagent_tools: HashMap<String, String>,
    /// The process is gone.
    pub ended: bool,
    /// The last turn ended in an error.
    pub failed: bool,
    /// Messages written while a turn ran, oldest first: they go together
    /// once it ends.
    pub queued: Vec<String>,
}

impl PermissionPrompt {
    /// Claude offered a way to stop asking for this kind of action.
    pub fn can_allow_always(&self) -> bool {
        self.suggestions.trim() != "[]" && !self.suggestions.trim().is_empty()
    }
}

impl LiveState {
    /// A conversation that already has its id (a resumed one).
    pub fn for_session(session: SessionId) -> Self {
        Self {
            session: Some(session),
            ..Self::default()
        }
    }

    /// The person sent a message: a new turn begins.
    pub fn begin_turn(&mut self) {
        self.busy = true;
        self.text.clear();
        self.tool = None;
        self.permissions.clear();
        self.subagents
            .retain(|s| s.status == SubagentStatus::Running);
        self.failed = false;
    }

    /// Keeps a message for when the running turn ends.
    pub fn queue(&mut self, text: &str) {
        self.queued.push(text.to_string());
    }

    /// Drops the queued message at `index`. Returns whether there was one.
    pub fn unqueue(&mut self, index: usize) -> bool {
        (index < self.queued.len()) && {
            self.queued.remove(index);
            true
        }
    }

    /// Once the turn has ended (and the process lives), the queued messages
    /// as one, emptying the queue.
    pub fn take_queued(&mut self) -> Option<String> {
        if self.busy || self.ended || self.queued.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.queued).join(
            "

",
        ))
    }

    /// The request to show now (the oldest one).
    pub fn permission(&self) -> Option<&PermissionPrompt> {
        self.permissions.front()
    }

    /// Removes the request being answered.
    pub fn take_permission(&mut self) -> Option<PermissionPrompt> {
        self.permissions.pop_front()
    }

    /// Sub-agents still working.
    pub fn running_subagents(&self) -> usize {
        self.subagents
            .iter()
            .filter(|s| s.status == SubagentStatus::Running)
            .count()
    }

    /// Claude itself started a turn (for example when a background sub-agent
    /// finished): what the last turn said is replaced, not continued.
    fn ensure_turn(&mut self) {
        if !self.busy {
            self.busy = true;
            self.text.clear();
            self.tool = None;
        }
    }

    fn subagent(&mut self, id: &str) -> Option<&mut Subagent> {
        self.subagents.iter_mut().find(|s| s.id == id)
    }

    pub fn apply(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Started { session } => self.session = Some(session.clone()),
            AgentEvent::Text(piece) => {
                self.ensure_turn();
                self.text.push_str(piece);
            }
            AgentEvent::ToolStarted { id, summary } => {
                self.ensure_turn();
                self.tool = Some((id.clone(), summary.clone()));
            }
            AgentEvent::ToolFinished { id, .. } => {
                if self.tool.as_ref().is_some_and(|(tool_id, _)| tool_id == id) {
                    self.tool = None;
                }
            }
            AgentEvent::PermissionAsked {
                request_id,
                tool_use_id,
                tool,
                summary,
                input,
                suggestions,
            } => {
                let subagent = self
                    .subagent_tools
                    .get(tool_use_id)
                    .and_then(|agent| self.subagents.iter().find(|s| &s.id == agent))
                    .map(|s| s.description.clone());
                self.permissions.push_back(PermissionPrompt {
                    request_id: request_id.clone(),
                    tool: tool.clone(),
                    summary: summary.clone(),
                    input: input.clone(),
                    suggestions: suggestions.clone(),
                    subagent,
                });
            }
            AgentEvent::SubagentStarted {
                id,
                description,
                kind,
            } => {
                if self.subagent(id).is_none() {
                    self.subagents.push(Subagent {
                        id: id.clone(),
                        description: description.clone(),
                        kind: kind.clone(),
                        activity: String::new(),
                        tool_uses: 0,
                        tokens: 0,
                        duration_ms: 0,
                        last_text: String::new(),
                        status: SubagentStatus::Running,
                        summary: String::new(),
                    });
                }
            }
            AgentEvent::SubagentProgress {
                id,
                activity,
                tool_uses,
                tokens,
                duration_ms,
            } => {
                if let Some(agent) = self.subagent(id) {
                    agent.activity.clone_from(activity);
                    agent.tool_uses = *tool_uses;
                    agent.tokens = *tokens;
                    agent.duration_ms = *duration_ms;
                }
            }
            AgentEvent::SubagentTool { id, tool_use_id } => {
                self.subagent_tools.insert(tool_use_id.clone(), id.clone());
            }
            AgentEvent::SubagentText { id, text } => {
                if let Some(agent) = self.subagent(id) {
                    agent.last_text.clone_from(text);
                }
            }
            AgentEvent::SubagentFinished { id, ok, summary } => {
                if let Some(agent) = self.subagent(id) {
                    agent.status = if *ok {
                        SubagentStatus::Done
                    } else {
                        SubagentStatus::Failed
                    };
                    agent.summary.clone_from(summary);
                    agent.activity.clear();
                }
                self.subagent_tools.retain(|_, agent| agent != id);
            }
            AgentEvent::TurnEnded { ok, .. } => {
                self.busy = false;
                self.tool = None;
                // Requests of the main agent die with its turn; a background
                // sub-agent may still be waiting for one.
                if self.running_subagents() == 0 {
                    self.permissions.clear();
                }
                self.failed = !ok;
            }
            // The options live with the process (see `LiveSessions`), the
            // plan with the timeline.
            AgentEvent::ModeChanged { .. }
            | AgentEvent::WorktreeEntered { .. }
            | AgentEvent::PlanToolDone { .. } => {}
            AgentEvent::Exited => {
                self.busy = false;
                self.tool = None;
                self.permissions.clear();
                for agent in &mut self.subagents {
                    if agent.status == SubagentStatus::Running {
                        agent.status = SubagentStatus::Failed;
                    }
                }
                self.ended = true;
            }
        }
    }
}
