//! Pure domain model: sessions, events and attention items. No I/O here.

use std::fmt;

/// Unix time in milliseconds.
pub type Millis = i64;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSessionId;

impl fmt::Display for InvalidSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("session id must not be blank")
    }
}

impl std::error::Error for InvalidSessionId {}

impl SessionId {
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidSessionId> {
        let value = value.into();
        if value.trim().is_empty() {
            Err(InvalidSessionId)
        } else {
            Ok(Self(value))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AttentionId(pub i64);

/// What happened, independent of the hook's wire name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EventKind {
    SessionStarted,
    SessionEnded,
    PromptSubmitted,
    ToolStarted,
    ToolFinished,
    ToolFailed,
    PermissionRequested,
    Notification,
    TurnStopped,
    /// A hook event Flowba does not model yet; kept so no data is lost.
    Other(String),
}

impl EventKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::SessionStarted => "session_started",
            Self::SessionEnded => "session_ended",
            Self::PromptSubmitted => "prompt_submitted",
            Self::ToolStarted => "tool_started",
            Self::ToolFinished => "tool_finished",
            Self::ToolFailed => "tool_failed",
            Self::PermissionRequested => "permission_requested",
            Self::Notification => "notification",
            Self::TurnStopped => "turn_stopped",
            Self::Other(name) => name,
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "session_started" => Self::SessionStarted,
            "session_ended" => Self::SessionEnded,
            "prompt_submitted" => Self::PromptSubmitted,
            "tool_started" => Self::ToolStarted,
            "tool_finished" => Self::ToolFinished,
            "tool_failed" => Self::ToolFailed,
            "permission_requested" => Self::PermissionRequested,
            "notification" => Self::Notification,
            "turn_stopped" => Self::TurnStopped,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Whether Flowba saw something happen, or Claude said it intends to do it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    Observed,
    Declared,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Declared => "declared",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "observed" => Some(Self::Observed),
            "declared" => Some(Self::Declared),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionStatus {
    Active,
    Waiting,
    Error,
    Done,
}

impl SessionStatus {
    /// Status a session moves to after an event of `kind`; `None` keeps it.
    pub fn after(kind: &EventKind) -> Option<Self> {
        match kind {
            EventKind::SessionStarted
            | EventKind::PromptSubmitted
            | EventKind::ToolStarted
            | EventKind::ToolFinished => Some(Self::Active),
            EventKind::ToolFailed => Some(Self::Error),
            EventKind::PermissionRequested | EventKind::TurnStopped => Some(Self::Waiting),
            EventKind::SessionEnded => Some(Self::Done),
            EventKind::Notification | EventKind::Other(_) => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Waiting => "waiting",
            Self::Error => "error",
            Self::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "waiting" => Some(Self::Waiting),
            "error" => Some(Self::Error),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

/// A normalized hook event before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub session_id: SessionId,
    pub cwd: String,
    pub occurred_at: Millis,
    /// Hook name as Claude Code sent it, e.g. `PreToolUse`.
    pub hook_event: String,
    pub kind: EventKind,
    /// Secondary discriminator: notification type, session source/reason.
    pub subtype: Option<String>,
    pub tool_name: Option<String>,
    pub tool_use_id: Option<String>,
    pub summary: String,
    pub command: Option<String>,
    pub files: Vec<String>,
    pub result: Option<String>,
    pub origin: Origin,
    /// Original payload, untouched.
    pub raw_json: String,
    /// Idempotency key: equal keys mean the same real-world event.
    pub dedupe_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: EventId,
    pub data: NewEvent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub cwd: String,
    pub project: String,
    pub status: SessionStatus,
    pub started_at: Millis,
    pub last_event_at: Millis,
    pub ended_at: Option<Millis>,
    /// What the session is about and its latest word. Written through the
    /// dedicated `SessionStore` methods; `save` never touches it.
    pub digest: SessionDigest,
}

/// Where a session's title came from. Ordered by priority: a title can only be
/// replaced by one of the same or a higher source, so a name the user typed is
/// never overwritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TitleSource {
    /// The first prompt, trimmed. The fallback.
    Prompt,
    /// Made by Flowba (opt-in).
    Generated,
    /// Sent by Claude Code in the hook payload (`session_title`).
    Claude,
    /// Typed by the user in Flowba. Pinned.
    User,
}

impl TitleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Generated => "generated",
            Self::Claude => "claude",
            Self::User => "user",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "prompt" => Some(Self::Prompt),
            "generated" => Some(Self::Generated),
            "claude" => Some(Self::Claude),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDigest {
    pub title: Option<String>,
    pub title_source: Option<TitleSource>,
    pub title_updated_at: Option<Millis>,
    /// Claude's last message of its latest finished turn.
    pub last_message: Option<String>,
    pub last_message_at: Option<Millis>,
    /// When the user last opened the session in Flowba.
    pub seen_at: Option<Millis>,
}

impl SessionDigest {
    /// Claude said something the user has not looked at yet.
    pub fn has_unseen_message(&self) -> bool {
        self.last_message_at
            .is_some_and(|at| at > self.seen_at.unwrap_or(0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttentionKind {
    /// Claude asks to run a tool.
    Permission,
    /// Claude is idle, waiting for the human.
    Input,
    /// Something is stuck and needs a decision.
    Blocked,
}

impl AttentionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Input => "input",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "permission" => Some(Self::Permission),
            "input" => Some(Self::Input),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAttention {
    pub session_id: SessionId,
    pub event_id: EventId,
    pub kind: AttentionKind,
    pub message: String,
    pub created_at: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionItem {
    pub id: AttentionId,
    pub session_id: SessionId,
    pub event_id: EventId,
    pub kind: AttentionKind,
    pub message: String,
    pub created_at: Millis,
    pub resolved_at: Option<Millis>,
}

/// Project label for a working directory: its last path component.
pub fn project_name_from_cwd(cwd: &str) -> String {
    cwd.split(['\\', '/'])
        .rfind(|part| !part.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "(sin proyecto)".to_string())
}

/// How a Claude Code session Flowba runs is launched: model, effort and
/// permission mode, with Claude Code's own names. An empty model or effort
/// leaves Claude Code's default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionOptions {
    pub model: String,
    pub effort: String,
    pub mode: String,
}

/// Permission modes Flowba offers: asks first (manual), accepts file edits,
/// plans without touching anything, or lets Claude's classifier decide.
pub const PERMISSION_MODES: [&str; 4] = ["default", "acceptEdits", "plan", "auto"];
/// Model aliases Flowba offers; empty is Claude Code's default.
pub const MODELS: [&str; 6] = ["", "fable", "opus", "sonnet", "haiku", "opusplan"];
/// Effort levels Flowba offers; empty is Claude Code's default.
pub const EFFORTS: [&str; 6] = ["", "low", "medium", "high", "xhigh", "max"];

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            model: String::new(),
            effort: String::new(),
            mode: PERMISSION_MODES[0].to_string(),
        }
    }
}

impl SessionOptions {
    /// The same options with anything Flowba does not offer replaced by the
    /// default (stored values may come from another version).
    pub fn sanitized(&self) -> Self {
        let pick = |value: &str, allowed: &[&str], fallback: &str| {
            if allowed.contains(&value) {
                value.to_string()
            } else {
                fallback.to_string()
            }
        };
        Self {
            model: pick(&self.model, &MODELS, ""),
            effort: pick(&self.effort, &EFFORTS, ""),
            mode: pick(&self.mode, &PERMISSION_MODES, PERMISSION_MODES[0]),
        }
    }
}

/// A git worktree Flowba made so one session works on its own branch,
/// apart from the main checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// The repository it belongs to (its main working folder).
    pub repo_root: String,
    /// Where the worktree is checked out; the session runs there.
    pub path: String,
    /// Named by Claude after the task (`worktree-<task>`).
    pub branch: String,
    /// The branch (or commit) it started from; empty when not known.
    pub base: String,
}

/// What would be lost by removing a worktree and its branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorktreeStatus {
    /// Files changed and not committed.
    pub dirty_files: usize,
    /// Commits on the branch that no other local branch has.
    pub unmerged_commits: usize,
}

impl WorktreeStatus {
    pub fn is_clean(&self) -> bool {
        self.dirty_files == 0 && self.unmerged_commits == 0
    }
}

/// The person's answer to a permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
    Allow,
    /// Allow, and stop asking for this kind of action in this session.
    AllowAlways,
    Deny,
}

/// What a Claude Code process Flowba runs reports, independent of the wire
/// format (see `infrastructure::claude_stream`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    /// The conversation exists; its id is the session's.
    Started {
        session: SessionId,
    },
    /// A piece of Claude's answer, as it is written.
    Text(String),
    ToolStarted {
        id: String,
        summary: String,
    },
    ToolFinished {
        id: String,
        ok: bool,
    },
    /// A call of a step-list tool (see `application::plan`) went through.
    /// `input` and `response` are JSON; `response` is missing when Claude
    /// did not give a structured result.
    PlanToolDone {
        id: String,
        tool: String,
        input: String,
        response: Option<String>,
    },
    /// Claude waits for the person to allow or deny a tool.
    PermissionAsked {
        request_id: String,
        /// The tool call it is about (empty if Claude did not say).
        tool_use_id: String,
        tool: String,
        summary: String,
        /// The tool input as JSON, to hand back when allowing.
        input: String,
        /// The "allow from now on" options Claude offers, as a JSON array
        /// (`[]` when none).
        suggestions: String,
    },
    /// The turn is over; `interrupted` when it was cut short.
    TurnEnded {
        ok: bool,
        interrupted: bool,
    },
    /// Claude started a sub-agent; `id` is the tool call that launched it.
    SubagentStarted {
        id: String,
        description: String,
        /// Its type, e.g. `general-purpose`, `Explore`.
        kind: String,
    },
    /// What a sub-agent is doing now and how much it has done.
    SubagentProgress {
        id: String,
        activity: String,
        tool_uses: u32,
        tokens: u64,
        duration_ms: u64,
    },
    /// A sub-agent called a tool (tool call id), so a permission request
    /// for that call can say which sub-agent asks.
    SubagentTool {
        id: String,
        tool_use_id: String,
    },
    /// Text a sub-agent wrote.
    SubagentText {
        id: String,
        text: String,
    },
    /// A sub-agent is done; `summary` is its report.
    SubagentFinished {
        id: String,
        ok: bool,
        summary: String,
    },
    /// Claude Code switched the permission mode by itself (for example
    /// leaving plan mode once the plan is accepted).
    ModeChanged {
        mode: String,
    },
    /// Claude moved the session into a worktree of its own (EnterWorktree):
    /// its folder and the branch it named.
    WorktreeEntered {
        path: String,
        branch: String,
    },
    /// The process is gone.
    Exited,
}
