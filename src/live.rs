//! Sessions Flowba runs itself (no terminal): the processes, their events and
//! what each one is doing. Lives on the Slint thread.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use flowba::application::live::{LiveState, PermissionPrompt, Subagent};
use flowba::application::ports::{AgentControl, AgentHost, HostError, SessionStore};
use flowba::domain::{
    AgentEvent, EFFORTS, MODELS, PERMISSION_MODES, PermissionAnswer, SessionId, SessionOptions,
    Worktree,
};
use flowba::infrastructure::git_worktrees::{claude_worktree_repo, hide_claude_worktrees};

struct Entry {
    /// Stands for the session until Claude Code names it (first message).
    local: String,
    cwd: PathBuf,
    control: Box<dyn AgentControl>,
    events: Receiver<AgentEvent>,
    state: LiveState,
    options: SessionOptions,
    /// The worktree Claude moved into before Claude Code named the session;
    /// recorded once it does.
    worktree: Option<Worktree>,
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

/// What a live session tells about its step list, for the timeline's plans
/// (see `Timeline::new_request` and `Timeline::apply_plan_call`).
#[derive(Debug, Clone, PartialEq)]
pub enum PlanNews {
    /// Flowba sent the session a new request.
    NewRequest(SessionId),
    /// A call of a step-list tool went through.
    Call {
        session: SessionId,
        id: String,
        tool: String,
        input: serde_json::Value,
        response: Option<serde_json::Value>,
    },
}

/// What [`LiveSessions::pump`] took in.
#[derive(Debug, Default)]
pub struct Pumped {
    /// `(local key, session id)` of sessions Claude Code just named, so a
    /// selection can follow.
    pub named: Vec<(String, SessionId)>,
    /// In the order it happened.
    pub plans: Vec<PlanNews>,
}

/// What became of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Now,
    /// A turn was running: it goes when the turn ends.
    Queued,
}

/// Writes a message to the process: a new turn begins.
fn deliver(entry: &mut Entry, plans: &mut Vec<PlanNews>, text: &str) -> Result<(), HostError> {
    entry.control.send(text)?;
    entry.state.begin_turn();
    if let Some(session) = &entry.state.session {
        plans.push(PlanNews::NewRequest(session.clone()));
    }
    Ok(())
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
    /// Requests waiting behind the one shown.
    pub queued_permissions: usize,
    pub subagents: Vec<Subagent>,
    /// Messages waiting for the turn to end.
    pub queued: Vec<String>,
    pub options: SessionOptions,
}

/// One of the three things the composer's pickers change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    Mode,
    Model,
    Effort,
}

impl OptionKind {
    pub fn parse(kind: &str) -> Option<Self> {
        match kind {
            "mode" => Some(Self::Mode),
            "model" => Some(Self::Model),
            "effort" => Some(Self::Effort),
            _ => None,
        }
    }

    fn allowed(self) -> &'static [&'static str] {
        match self {
            Self::Mode => &PERMISSION_MODES,
            Self::Model => &MODELS,
            Self::Effort => &EFFORTS,
        }
    }
}

pub struct LiveSessions {
    host: Arc<dyn AgentHost>,
    /// Where each session's options are kept, so a resume runs it the same way.
    store: Arc<dyn SessionStore>,
    entries: RefCell<Vec<Entry>>,
    next: Cell<u32>,
    /// Plan news not yet handed out by `pump`.
    plans: RefCell<Vec<PlanNews>>,
}

impl LiveSessions {
    pub fn new(host: Arc<dyn AgentHost>, store: Arc<dyn SessionStore>) -> Self {
        Self {
            host,
            store,
            entries: RefCell::default(),
            next: Cell::new(1),
            plans: RefCell::default(),
        }
    }

    /// Starts a new conversation in `cwd`; returns the key to select it by.
    /// `isolate`: Claude moves to a branch of its own before changing code.
    pub fn start(
        &self,
        cwd: &Path,
        options: SessionOptions,
        isolate: bool,
    ) -> Result<String, HostError> {
        let options = options.sanitized();
        let handle = self.host.start(cwd, None, &options, isolate)?;
        let local = format!("new-{}", self.next.get());
        self.next.set(self.next.get() + 1);
        self.entries.borrow_mut().push(Entry {
            local: local.clone(),
            cwd: cwd.to_path_buf(),
            control: handle.control,
            events: handle.events,
            state: LiveState::default(),
            options,
            worktree: None,
        });
        Ok(local)
    }

    /// Whether Flowba already runs this session.
    pub fn runs(&self, session: &str) -> bool {
        self.entries.borrow().iter().any(|e| e.is(session))
    }

    /// Reopens an existing conversation inside Flowba, with the options it
    /// last ran with (`fallback` if Flowba never ran it). Its id is known from
    /// the start, so it is selected by that id.
    pub fn resume(
        &self,
        cwd: &Path,
        session: &SessionId,
        fallback: SessionOptions,
        isolate: bool,
    ) -> Result<(), HostError> {
        if self.runs(session.as_str()) {
            return Ok(());
        }
        let options = match self.store.options(session) {
            Ok(Some(stored)) => stored.sanitized(),
            Ok(None) => fallback.sanitized(),
            Err(e) => {
                crate::log_error(format!(
                    "cannot read the options of {}: {}",
                    session.as_str(),
                    e.message()
                ));
                fallback.sanitized()
            }
        };
        let handle = self.host.start(cwd, Some(session), &options, isolate)?;
        self.entries.borrow_mut().push(Entry {
            local: session.as_str().to_string(),
            cwd: cwd.to_path_buf(),
            control: handle.control,
            events: handle.events,
            state: LiveState::for_session(session.clone()),
            options,
            worktree: None,
        });
        Ok(())
    }

    /// Takes in what the processes reported.
    pub fn pump(&self) -> Pumped {
        let mut named = Vec::new();
        let mut plans = self.plans.borrow_mut();
        for entry in self.entries.borrow_mut().iter_mut() {
            while let Ok(event) = entry.events.try_recv() {
                match &event {
                    AgentEvent::PlanToolDone {
                        id,
                        tool,
                        input,
                        response,
                    } => {
                        if let Some(session) = &entry.state.session {
                            let json = |text: &str| serde_json::from_str(text).ok();
                            plans.push(PlanNews::Call {
                                session: session.clone(),
                                id: id.clone(),
                                tool: tool.clone(),
                                input: json(input).unwrap_or_default(),
                                response: response.as_deref().and_then(json),
                            });
                        }
                    }
                    AgentEvent::Started { session } => {
                        named.push((entry.local.clone(), session.clone()));
                        self.remember(session, &entry.options);
                        if let Some(worktree) = entry.worktree.take()
                            && let Err(e) = self.store.save_worktree(session, &worktree)
                        {
                            crate::log_error(format!(
                                "cannot record the worktree of {}: {}",
                                session.as_str(),
                                e.message()
                            ));
                        }
                    }
                    AgentEvent::WorktreeEntered { path, branch } => {
                        let repo_root = claude_worktree_repo(path)
                            .unwrap_or_else(|| entry.cwd.display().to_string());
                        // Its folder is inside the repository: keep it out of
                        // the main checkout's `git status`.
                        if let Err(e) = hide_claude_worktrees(Path::new(&repo_root)) {
                            crate::log_error(format!(
                                "cannot hide {repo_root}/.claude/worktrees: {e}"
                            ));
                        }
                        let worktree = Worktree {
                            repo_root,
                            path: path.clone(),
                            branch: branch.clone(),
                            base: String::new(),
                        };
                        entry.cwd = PathBuf::from(path);
                        match &entry.state.session {
                            Some(session) => {
                                if let Err(e) = self.store.save_worktree(session, &worktree) {
                                    crate::log_error(format!(
                                        "cannot record the worktree of {}: {}",
                                        session.as_str(),
                                        e.message()
                                    ));
                                }
                            }
                            None => entry.worktree = Some(worktree),
                        }
                    }
                    AgentEvent::ModeChanged { mode }
                        if *mode != entry.options.mode
                            && PERMISSION_MODES.contains(&mode.as_str()) =>
                    {
                        entry.options.mode = mode.clone();
                        if let Some(session) = &entry.state.session {
                            self.remember(session, &entry.options);
                        }
                    }
                    _ => {}
                }
                entry.state.apply(&event);
            }
            // The turn is over: what was written meanwhile goes now.
            if let Some(text) = entry.state.take_queued()
                && let Err(e) = deliver(entry, &mut plans, &text)
            {
                crate::log_error(format!("cannot send the queued messages: {e:?}"));
                entry.state.queue(&text);
            }
        }
        Pumped {
            named,
            plans: std::mem::take(&mut plans),
        }
    }

    /// Stores a session's options; a failure only costs the next resume them.
    fn remember(&self, session: &SessionId, options: &SessionOptions) {
        if let Err(e) = self.store.save_options(session, options) {
            crate::log_error(format!(
                "cannot save the options of {}: {}",
                session.as_str(),
                e.message()
            ));
        }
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
            permission: entry.state.permission().cloned(),
            queued_permissions: entry.state.permissions.len().saturating_sub(1),
            subagents: entry.state.subagents.clone(),
            queued: entry.state.queued.clone(),
            options: entry.options.clone(),
        })
    }

    /// Sends a message, or keeps it for the end of the turn while one runs.
    pub fn send(&self, selected: &str, text: &str) -> Result<Sent, HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        if entry.state.busy {
            entry.state.queue(text);
            return Ok(Sent::Queued);
        }
        deliver(entry, &mut self.plans.borrow_mut(), text)?;
        Ok(Sent::Now)
    }

    /// "Enviar ya": stops the turn; the queued messages go as soon as it
    /// has stopped.
    pub fn send_queued_now(&self, selected: &str) -> Result<(), HostError> {
        self.interrupt(selected)
    }

    /// Drops one queued message.
    pub fn unqueue(&self, selected: &str, index: usize) -> bool {
        self.entries
            .borrow_mut()
            .iter_mut()
            .find(|e| e.is(selected))
            .is_some_and(|e| e.state.unqueue(index))
    }

    pub fn interrupt(&self, selected: &str) -> Result<(), HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        entry.control.interrupt()
    }

    /// Changes the mode, model or effort of the selected session, on the
    /// running process and for its next resume. Returns the options now in
    /// force.
    pub fn set_option(
        &self,
        selected: &str,
        kind: OptionKind,
        value: &str,
    ) -> Result<SessionOptions, HostError> {
        if !kind.allowed().contains(&value) {
            return Err(HostError::InvalidOption(value.to_string()));
        }
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        match kind {
            OptionKind::Mode => {
                entry.control.set_permission_mode(value)?;
                entry.options.mode = value.to_string();
            }
            OptionKind::Model => {
                entry
                    .control
                    .set_model(if value.is_empty() { "default" } else { value })?;
                entry.options.model = value.to_string();
            }
            OptionKind::Effort => {
                entry.control.set_effort(value)?;
                entry.options.effort = value.to_string();
            }
        }
        if let Some(session) = &entry.state.session {
            self.remember(session, &entry.options);
        }
        Ok(entry.options.clone())
    }

    /// The options a session Flowba does not run will start with: its own
    /// stored ones, else `defaults` (also for a session not started yet).
    pub fn idle_options(
        &self,
        session: Option<&SessionId>,
        defaults: SessionOptions,
    ) -> SessionOptions {
        session
            .and_then(|s| self.store.options(s).ok().flatten())
            .unwrap_or(defaults)
            .sanitized()
    }

    /// Changes an option of a session Flowba does not run (`None`: the next
    /// new one), for when it starts. Returns the options it will start with.
    pub fn set_idle_option(
        &self,
        session: Option<&SessionId>,
        defaults: SessionOptions,
        kind: OptionKind,
        value: &str,
    ) -> Result<SessionOptions, HostError> {
        if !kind.allowed().contains(&value) {
            return Err(HostError::InvalidOption(value.to_string()));
        }
        let mut options = self.idle_options(session, defaults);
        match kind {
            OptionKind::Mode => options.mode = value.to_string(),
            OptionKind::Model => options.model = value.to_string(),
            OptionKind::Effort => options.effort = value.to_string(),
        }
        if let Some(session) = session {
            self.remember(session, &options);
        }
        Ok(options)
    }

    pub fn answer(&self, selected: &str, answer: PermissionAnswer) -> Result<(), HostError> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries
            .iter_mut()
            .find(|e| e.is(selected))
            .ok_or(HostError::Closed)?;
        let Some(prompt) = entry.state.take_permission() else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use flowba::application::ports::AgentHandle;
    use flowba::infrastructure::memory::InMemorySessionStore;

    struct NoHost;

    impl AgentHost for NoHost {
        fn start(
            &self,
            _: &Path,
            _: Option<&SessionId>,
            _: &SessionOptions,
            _: bool,
        ) -> Result<AgentHandle, HostError> {
            Err(HostError::Closed)
        }
    }

    fn live() -> LiveSessions {
        LiveSessions::new(Arc::new(NoHost), Arc::new(InMemorySessionStore::default()))
    }

    fn defaults() -> SessionOptions {
        SessionOptions {
            mode: "plan".into(),
            ..SessionOptions::default()
        }
    }

    /// A host whose one session records what it is sent and takes events
    /// from the test.
    struct FakeHost {
        sent: Arc<std::sync::Mutex<Vec<String>>>,
        events: std::sync::Mutex<Option<std::sync::mpsc::Receiver<AgentEvent>>>,
    }

    struct FakeControl(Arc<std::sync::Mutex<Vec<String>>>);

    impl AgentControl for FakeControl {
        fn send(&mut self, text: &str) -> Result<(), HostError> {
            self.0.lock().unwrap().push(text.to_string());
            Ok(())
        }
        fn answer_permission(
            &mut self,
            _: &str,
            _: PermissionAnswer,
            _: &str,
            _: &str,
        ) -> Result<(), HostError> {
            Ok(())
        }
        fn interrupt(&mut self) -> Result<(), HostError> {
            self.0.lock().unwrap().push("<interrupt>".into());
            Ok(())
        }
        fn set_permission_mode(&mut self, _: &str) -> Result<(), HostError> {
            Ok(())
        }
        fn set_model(&mut self, _: &str) -> Result<(), HostError> {
            Ok(())
        }
        fn set_effort(&mut self, _: &str) -> Result<(), HostError> {
            Ok(())
        }
        fn stop(&mut self) {}
    }

    impl AgentHost for FakeHost {
        fn start(
            &self,
            _: &Path,
            _: Option<&SessionId>,
            _: &SessionOptions,
            _: bool,
        ) -> Result<AgentHandle, HostError> {
            Ok(AgentHandle {
                control: Box::new(FakeControl(self.sent.clone())),
                events: self
                    .events
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or(HostError::Closed)?,
            })
        }
    }

    #[test]
    fn messages_written_during_a_turn_wait_for_it_and_go_together() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let host = FakeHost {
            sent: sent.clone(),
            events: std::sync::Mutex::new(Some(rx)),
        };
        let live = LiveSessions::new(Arc::new(host), Arc::new(InMemorySessionStore::default()));
        let key = live
            .start(Path::new("."), SessionOptions::default(), false)
            .unwrap();

        assert_eq!(live.send(&key, "uno").unwrap(), Sent::Now);
        assert_eq!(live.send(&key, "dos").unwrap(), Sent::Queued);
        assert_eq!(live.send(&key, "tres").unwrap(), Sent::Queued);
        assert_eq!(live.send(&key, "cuatro").unwrap(), Sent::Queued);
        assert!(live.unqueue(&key, 2), "drops \"cuatro\"");
        assert!(!live.unqueue(&key, 5));
        assert_eq!(live.view(&key).unwrap().queued, ["dos", "tres"]);
        live.pump();
        assert_eq!(*sent.lock().unwrap(), ["uno"], "the turn still runs");

        // "Enviar ya" stops the turn; once it has stopped, the queue goes.
        live.send_queued_now(&key).unwrap();
        tx.send(AgentEvent::TurnEnded {
            ok: false,
            interrupted: true,
        })
        .unwrap();
        live.pump();
        assert_eq!(
            *sent.lock().unwrap(),
            [
                "uno",
                "<interrupt>",
                "dos

tres"
            ]
        );
        let view = live.view(&key).unwrap();
        assert!(view.queued.is_empty());
        assert!(view.busy, "the queued messages started a new turn");
    }

    #[test]
    fn a_session_not_running_keeps_its_choice_for_when_it_starts() {
        let live = live();
        let id = SessionId::new("s1").unwrap();
        assert_eq!(live.idle_options(Some(&id), defaults()).mode, "plan");

        let options = live
            .set_idle_option(Some(&id), defaults(), OptionKind::Model, "haiku")
            .unwrap();
        assert_eq!(
            (options.mode.as_str(), options.model.as_str()),
            ("plan", "haiku")
        );
        assert_eq!(live.idle_options(Some(&id), defaults()).model, "haiku");
    }

    #[test]
    fn a_session_not_started_yet_only_changes_the_defaults_returned() {
        let live = live();
        let options = live
            .set_idle_option(None, defaults(), OptionKind::Effort, "high")
            .unwrap();
        assert_eq!(options.effort, "high");
        assert!(
            live.set_idle_option(None, defaults(), OptionKind::Mode, "bypassPermissions")
                .is_err()
        );
    }
}
