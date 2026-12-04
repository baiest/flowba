// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Composition root of the GUI: picks the store adapters, wires the event
//! source (poller) to the observers, and hands projections to Slint.

mod gui;
mod live;
mod updates;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::Local;
use flowba::application::changes::{ChangeSource, ChangesResult, FileChange, proposed_change};
use flowba::application::forget::forget_session;
use flowba::application::live::PermissionPrompt;
use flowba::application::normalize::short_prompt;
use flowba::application::observer::EventBus;
use flowba::application::observers::TimelineFeed;
use flowba::application::overview::{
    Activity, FinishNotifier, Need, SessionCard, apply_worktrees, build_cards, filter_cards,
    same_folder, summarize_latest_turn,
};
use flowba::application::poller::StorePoller;
use flowba::application::ports::{
    AttentionStore, Clock, EventStore, PrError, PullRequestSource, SessionStore, WorktreeManager,
};
use flowba::application::pull_requests::PullRequest;
use flowba::application::timeline::Timeline;
use flowba::application::titles::{
    self as titles, STARTUP_LOOKBACK_MS, TITLE_MAX_CHARS, TitleRefresher, TitleRequest,
    generate_and_store,
};
use flowba::domain::{
    AttentionId, AttentionItem, PermissionAnswer, Session, SessionId, TitleSource,
};
use flowba::infrastructure::claude_host::ClaudeHost;
use flowba::infrastructure::claude_settings::read_settings;
use flowba::infrastructure::claude_titles::ClaudeTitleGenerator;
use flowba::infrastructure::clock::SystemClock;
use flowba::infrastructure::data_move::{DataMove, move_legacy_data};
use flowba::infrastructure::desktop;
use flowba::infrastructure::error_log::{
    self, APP_LOG_FILE, CLAUDE_LOG_FILE, ErrorLog, PreviousRun, panic_message, panic_report,
};
use flowba::infrastructure::git_changes::GitChanges;
use flowba::infrastructure::git_worktrees::GitWorktrees;
use flowba::infrastructure::github_prs::GhPullRequests;
use flowba::infrastructure::github_releases::GitHubReleases;
use flowba::infrastructure::hook_setup::{HookSetup, HookState, shipped_hook};
use flowba::infrastructure::memory::{
    InMemoryAttentionStore, InMemoryEventStore, InMemorySessionStore,
};
use flowba::infrastructure::paths::{
    claude_settings_path, data_dir, db_path, legacy_data_dir, logs_dir, no_project_dir, system_env,
};
use flowba::infrastructure::preferences::{PREFERENCES_FILE, Preferences};
use flowba::infrastructure::sqlite::SqliteStore;
use flowba::infrastructure::terminal;
use flowba::infrastructure::updater::{self, UpdaterArgs, install_kind};
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::UserAttentionType;
use slint::{Model, ModelRc, Timer, TimerMode, VecModel};
use updates::UpdateFlow;

use gui::Filter;

// Generated from ui/app.slint: the complexity lint is for our own code.
#[allow(clippy::cognitive_complexity)]
mod ui {
    slint::include_modules!();
}
use ui::*;

/// Events replayed into the timeline on startup.
const HISTORY_EVENTS: usize = 2000;
/// Max events taken from the store per poll.
const POLL_BATCH: usize = 500;
const POLL_EVERY: Duration = Duration::from_millis(500);
const LIVE_NOTE: &str = "en vivo · SQLite";
/// Re-check the Claude Code connection every 10 s (20 × 500 ms).
const HOOK_CHECK_EVERY_TICKS: u32 = 20;

struct Stores {
    events: Arc<dyn EventStore>,
    sessions: Arc<dyn SessionStore>,
    attention: Arc<dyn AttentionStore>,
    note: String,
}

/// SQLite when it opens; otherwise empty in-memory stores so the window
/// still shows up and says why.
fn open_stores() -> Stores {
    match SqliteStore::open(db_path(system_env)) {
        Ok(store) => {
            let store = Arc::new(store);
            Stores {
                events: store.clone(),
                sessions: store.clone(),
                attention: store,
                note: LIVE_NOTE.into(),
            }
        }
        Err(e) => Stores {
            events: Arc::new(InMemoryEventStore::default()),
            sessions: Arc::new(InMemorySessionStore::default()),
            attention: Arc::new(InMemoryAttentionStore::default()),
            note: format!("sin base de datos: {}", e.message()),
        },
    }
}

fn local_offset_secs() -> i32 {
    Local::now().offset().local_minus_utc()
}

/// UI state that lives on the Slint thread.
/// How often the open Cambios view re-reads `git diff`.
const CHANGES_EVERY: Duration = Duration::from_secs(2);
/// How often the selected session's folder is checked for changes, to show
/// "Cambios" only when there is something to see.
const DIRTY_EVERY: Duration = Duration::from_secs(5);
/// How often a session's pull requests are read again: the one looked at,
/// and the others.
const PRS_SELECTED_EVERY: Duration = Duration::from_secs(30);
const PRS_EVERY: Duration = Duration::from_secs(180);

/// A session's pull requests, as the background lookup found them.
type PrsAnswer = (String, Result<Vec<PullRequest>, PrError>);

struct Screen {
    app: slint::Weak<AppWindow>,
    timeline: Arc<Mutex<Timeline>>,
    events: Arc<dyn EventStore>,
    sessions: Arc<dyn SessionStore>,
    attention: Arc<dyn AttentionStore>,
    clock: SystemClock,
    rows: Rc<VecModel<TimelineRow>>,
    sidebar: Rc<VecModel<SidebarRow>>,
    folders: Rc<VecModel<FolderRow>>,
    inbox: Rc<VecModel<AttentionRow>>,
    expanded: RefCell<HashSet<String>>,
    labels: RefCell<HashMap<SessionId, String>>,
    note: RefCell<String>,
    /// Highest attention id seen; `None` until the first refresh.
    newest_attention: Cell<Option<i64>>,
    /// Where the Claude Code hook gets installed; `None` without a home dir.
    hook: Option<HookSetup>,
    /// Result of the last connect/disconnect, shown under the banner.
    hook_detail: RefCell<String>,
    updates: UpdateFlow,
    live: live::LiveSessions,
    prefs_path: PathBuf,
    /// Where Flowba's naming calls run; sessions there are its own, not the user's.
    titles_dir: PathBuf,
    finishes: RefCell<FinishNotifier>,
    changes: Arc<dyn ChangeSource>,
    worktrees: Arc<dyn WorktreeManager>,
    /// The answer of the running `git diff`, if any.
    changes_rx: RefCell<Option<Receiver<ChangesResult>>>,
    change_data: RefCell<Vec<FileChange>>,
    /// The diff of the change a permission asks for, and whose it is.
    perm_lines: Rc<VecModel<DiffRow>>,
    subagents: Rc<VecModel<SubagentRow>>,
    /// Messages waiting for the selected session's turn to end.
    queued: Rc<VecModel<slint::SharedString>>,
    perm_shown: RefCell<String>,
    /// The file whose diff is shown, so a refresh keeps it.
    change_path: RefCell<String>,
    /// When `git diff` last started; the open view re-asks every few seconds.
    changes_at: Cell<Option<std::time::Instant>>,
    change_files: Rc<VecModel<ChangeFile>>,
    change_lines: Rc<VecModel<DiffRow>>,
    /// The background check for uncommitted changes: (session, has changes).
    dirty_rx: RefCell<Option<Receiver<(String, bool)>>>,
    dirty_at: Cell<Option<std::time::Instant>>,
    /// Last known answer per session.
    dirty: RefCell<HashMap<String, bool>>,
    pull_requests: Arc<dyn PullRequestSource>,
    /// The running `gh` lookup: (session, its pull requests).
    prs_rx: RefCell<Option<Receiver<PrsAnswer>>>,
    /// Last known pull requests per session, and when they were read.
    prs: RefCell<HashMap<String, (std::time::Instant, Vec<PullRequest>)>>,
    /// Why they cannot be read (no `gh`, not signed in), once known.
    prs_error: RefCell<Option<PrError>>,
    detail_prs: Rc<VecModel<PrRow>>,
    titles: RefCell<TitleRefresher>,
    /// Requests for the thread that asks Claude Code for session names.
    title_requests: Sender<(SessionId, TitleRequest)>,
    /// A message written to a session Flowba was not running: (session,
    /// text), sent once it is reopened (after "Continuar igual" if it seemed
    /// open elsewhere).
    pending_message: RefCell<Option<(String, String)>>,
    /// Claude Code's own model and effort as labels, with the settings
    /// file's modification time they were read at.
    claude_defaults: RefCell<Option<(std::time::SystemTime, (String, String))>>,
}

impl Screen {
    /// Re-reads whether Claude Code calls this Flowba's hook.
    fn refresh_hook(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (state, error) = match &self.hook {
            None => (
                "error",
                Some("No se encontró tu carpeta de usuario.".to_string()),
            ),
            Some(hook) => match hook.state() {
                Ok(HookState::Connected) => ("connected", None),
                Ok(HookState::NotConnected) => ("missing", None),
                Ok(HookState::Outdated) => ("outdated", None),
                Err(e) => ("error", Some(gui::es_hook_error(&e))),
            },
        };
        if state == "connected" {
            self.hook_detail.borrow_mut().clear();
        }
        let detail = error.unwrap_or_else(|| self.hook_detail.borrow().clone());
        app.set_hook_state(state.into());
        app.set_hook_detail(detail.into());
    }

    fn connect_hook(&self) {
        let now = self.clock.now_millis();
        let result = match (&self.hook, shipped_hook()) {
            (Some(hook), Some(source)) => hook
                .connect(&source, now)
                .map(|_| ())
                .map_err(|e| gui::es_hook_error(&e)),
            _ => Err("no se encontró la carpeta de usuario o el ejecutable".to_string()),
        };
        *self.hook_detail.borrow_mut() = match result {
            Ok(()) => String::new(),
            Err(e) => format!("No se pudo conectar: {e}"),
        };
        self.refresh_hook();
    }

    /// "Continuar": resumes the selected session in a new terminal. While
    /// the session still looks open it asks first, unless `force`.
    fn continue_session(&self, force: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let sessions = match self.sessions.list() {
            Ok(sessions) => sessions,
            Err(e) => {
                show_launch(
                    &app,
                    format!("No se pudieron leer las sesiones: {}", e.message()),
                    false,
                );
                return;
            }
        };
        let Some(target) = gui::continue_target(&sessions, &app.get_selected_session()) else {
            show_launch(&app, "La sesión seleccionada ya no existe.".into(), false);
            return;
        };
        if let Some(warning) = target.open_warning.filter(|_| !force) {
            app.set_delete_warning("".into());
            app.set_continue_warning(warning.into());
            return;
        }
        app.set_continue_warning("".into());
        let selected = app.get_selected_session().to_string();
        let Ok(id) = SessionId::new(selected) else {
            return;
        };
        let prefs = Preferences::load(&self.prefs_path);
        // A session that moved to its own worktree is resumed from its
        // repository, where Claude Code keeps the conversation; Claude goes
        // back into the worktree by itself.
        let cwd = match self.sessions.worktree(&id) {
            Ok(Some(w)) if Path::new(&w.repo_root).is_dir() => PathBuf::from(w.repo_root),
            _ => target.cwd.clone(),
        };
        let isolate = self.wants_isolation(&cwd, true, &prefs);
        match self
            .live
            .resume(&cwd, &id, prefs.session_defaults(), isolate)
        {
            Ok(()) => {
                app.set_show_activity(false);
                let pending = self.pending_message.borrow_mut().take();
                match pending.filter(|(session, _)| session == id.as_str()) {
                    Some((_, text)) => match self.live.send(id.as_str(), &text) {
                        Ok(_) => show_launch(&app, "Sesión reabierta.".into(), true),
                        Err(e) => show_launch(
                            &app,
                            format!("No se pudo enviar: {}", gui::es_host_error(&e)),
                            false,
                        ),
                    },
                    None => {
                        show_launch(&app, "Sesión reabierta. Escribe tu mensaje.".into(), true);
                    }
                }
                self.refresh(true);
            }
            Err(e) => show_launch(
                &app,
                format!("No se pudo abrir Claude Code: {}", gui::es_host_error(&e)),
                false,
            ),
        }
    }

    /// "Cambios": shows the view and asks git for what differs in the
    /// session's folder.
    fn open_changes(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.change_data.borrow_mut().clear();
        self.change_path.borrow_mut().clear();
        self.change_files.set_vec(Vec::new());
        self.change_lines.set_vec(Vec::new());
        app.set_changes_error("".into());
        app.set_changes_loading(true);
        app.set_changes_open(true);
        self.ask_git(&app);
    }

    /// Starts `git diff` on its own thread; `poll_changes` picks the answer up.
    fn ask_git(&self, app: &AppWindow) {
        if self.changes_rx.borrow().is_some() {
            return;
        }
        let selected = app.get_selected_session().to_string();
        let Some(cwd) = self.session_cwd(&selected) else {
            return;
        };
        app.set_changes_folder(cwd.display().to_string().into());
        self.changes_at.set(Some(std::time::Instant::now()));
        let source = self.changes.clone();
        let (tx, rx) = channel();
        *self.changes_rx.borrow_mut() = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(source.changes(&cwd));
        });
    }

    /// Where a session works: its live process's folder, or the stored one.
    fn session_cwd(&self, selected: &str) -> Option<PathBuf> {
        match self.live.view(selected) {
            Some(view) => Some(view.cwd),
            None => self
                .sessions
                .list()
                .unwrap_or_default()
                .into_iter()
                .find(|s| s.id.as_str() == selected)
                .map(|s| PathBuf::from(s.cwd)),
        }
    }

    /// "Cambios" shows only when the selected session's folder has changes;
    /// `git` runs on its own thread every few seconds.
    /// Reads, one session at a time in the background, the pull requests
    /// each session linked to or opened from its branch: the selected one
    /// often, the others now and then.
    fn keep_prs_fresh(&self, app: &AppWindow, cards: &[SessionCard], timeline: &Timeline) {
        let answer = match self.prs_rx.borrow().as_ref().map(Receiver::try_recv) {
            Some(Ok(answer)) => Some(Ok(answer)),
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Some(Err(())),
            _ => None,
        };
        if let Some(answer) = answer {
            *self.prs_rx.borrow_mut() = None;
            if let Ok((session, found)) = answer {
                let list = match found {
                    Ok(list) => {
                        *self.prs_error.borrow_mut() = None;
                        list
                    }
                    Err(e) => {
                        if matches!(e, PrError::Failed(_)) {
                            log_error(format!("cannot read the pull requests of {session}: {e:?}"));
                        }
                        *self.prs_error.borrow_mut() = Some(e);
                        // Keep what was known; try again later.
                        self.prs
                            .borrow()
                            .get(&session)
                            .map(|(_, l)| l.clone())
                            .unwrap_or_default()
                    }
                };
                self.prs
                    .borrow_mut()
                    .insert(session, (std::time::Instant::now(), list));
            }
        }
        let selected = app.get_selected_session().to_string();
        self.show_prs(app, &selected, cards, timeline);
        if self.prs_rx.borrow().is_some() {
            return;
        }
        // Without `gh` (or its sign-in) only the session looked at retries.
        let blocked = matches!(
            *self.prs_error.borrow(),
            Some(PrError::GhNotFound | PrError::NotSignedIn)
        );
        let due = |card: &SessionCard| {
            let every = if card.id.as_str() == selected {
                PRS_SELECTED_EVERY
            } else {
                PRS_EVERY
            };
            self.prs
                .borrow()
                .get(card.id.as_str())
                .is_none_or(|(at, _)| at.elapsed() >= every)
        };
        let next = cards
            .iter()
            .filter(|c| c.id.as_str() == selected)
            .chain(
                cards
                    .iter()
                    .filter(|c| !blocked && c.id.as_str() != selected),
            )
            .find(|c| (c.branch.is_some() || !timeline.pr_links(&c.id).is_empty()) && due(c));
        let Some(card) = next else {
            return;
        };
        let session = card.id.as_str().to_string();
        let cwd = PathBuf::from(&card.cwd);
        let urls = timeline.pr_links(&card.id).to_vec();
        let branch = card.branch.clone();
        let source = self.pull_requests.clone();
        let (tx, rx) = channel();
        *self.prs_rx.borrow_mut() = Some(rx);
        std::thread::spawn(move || {
            let found = source.find(&cwd, &urls, branch.as_deref());
            let _ = tx.send((session, found));
        });
    }

    /// The selected session's pull requests in its detail.
    fn show_prs(
        &self,
        app: &AppWindow,
        selected: &str,
        cards: &[SessionCard],
        timeline: &Timeline,
    ) {
        let card = cards.iter().find(|c| c.id.as_str() == selected);
        let rows: Vec<PrRow> = self
            .prs
            .borrow()
            .get(selected)
            .map(|(_, list)| list.iter().map(gui::pr_row).collect())
            .unwrap_or_default();
        let has_sources =
            card.is_some_and(|c| c.branch.is_some() || !timeline.pr_links(&c.id).is_empty());
        let note = match &*self.prs_error.borrow() {
            Some(e) if rows.is_empty() && has_sources => gui::es_pr_error(e),
            _ => String::new(),
        };
        app.set_detail_prs_note(note.into());
        gui::sync_in_place(&self.detail_prs, rows);
    }

    fn keep_dirty_fresh(&self, app: &AppWindow) {
        let answer = match self.dirty_rx.borrow().as_ref().map(Receiver::try_recv) {
            Some(Ok(answer)) => Some(Ok(answer)),
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Some(Err(())),
            _ => None,
        };
        if let Some(answer) = answer {
            *self.dirty_rx.borrow_mut() = None;
            if let Ok((session, dirty)) = answer {
                self.dirty.borrow_mut().insert(session, dirty);
            }
        }
        let selected = app.get_selected_session().to_string();
        let known = self.dirty.borrow().get(&selected).copied();
        app.set_has_changes(known.unwrap_or(false));
        if selected.is_empty() || self.dirty_rx.borrow().is_some() {
            return;
        }
        let due = known.is_none()
            || self
                .dirty_at
                .get()
                .is_none_or(|at| at.elapsed() >= DIRTY_EVERY);
        if !due {
            return;
        }
        let Some(cwd) = self.session_cwd(&selected) else {
            return;
        };
        self.dirty_at.set(Some(std::time::Instant::now()));
        let source = self.changes.clone();
        let (tx, rx) = channel();
        *self.dirty_rx.borrow_mut() = Some(rx);
        std::thread::spawn(move || {
            // Outside git there is nothing to show either.
            let dirty = source.changes(&cwd).is_ok_and(|files| !files.is_empty());
            let _ = tx.send((selected, dirty));
        });
    }

    /// Removes the branch of every session in `folder` that would lose
    /// nothing; sessions open in Flowba keep theirs.
    fn clean_branches(&self, folder: &str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let worktrees = match self.sessions.worktrees() {
            Ok(w) => w,
            Err(e) => {
                show_launch(
                    &app,
                    format!("No se pudieron leer las ramas: {}", e.message()),
                    false,
                );
                return;
            }
        };
        let (mut removed, mut kept) = (0, 0);
        for (id, w) in worktrees
            .iter()
            .filter(|(_, w)| same_folder(&w.repo_root, folder))
        {
            let clean = self.worktrees.status(w).is_ok_and(|s| s.is_clean());
            if !clean || self.live.view(id.as_str()).is_some() {
                kept += 1;
                continue;
            }
            match self.worktrees.remove(w, false) {
                Ok(()) => {
                    removed += 1;
                    if let Err(e) = self.sessions.delete_worktree(id) {
                        log_error(format!(
                            "cannot forget the worktree of {}: {}",
                            id.as_str(),
                            e.message()
                        ));
                    }
                }
                Err(e) => {
                    kept += 1;
                    log_error(format!("cannot remove the worktree {}: {e}", w.path));
                }
            }
        }
        show_launch(&app, gui::cleaned_branches(removed, kept), true);
        self.refresh(true);
    }

    /// While the view is open the changes follow the files on their own.
    fn keep_changes_fresh(&self, app: &AppWindow) {
        if !app.get_changes_open() {
            return;
        }
        let due = self
            .changes_at
            .get()
            .is_none_or(|at| at.elapsed() >= CHANGES_EVERY);
        if due {
            self.ask_git(app);
        }
    }

    fn poll_changes(&self, app: &AppWindow) {
        let answer = self
            .changes_rx
            .borrow()
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        let Some(answer) = answer else {
            return;
        };
        *self.changes_rx.borrow_mut() = None;
        app.set_changes_loading(false);
        match answer {
            Ok(files) => {
                app.set_changes_error("".into());
                self.dirty
                    .borrow_mut()
                    .insert(app.get_selected_session().to_string(), !files.is_empty());
                if *self.change_data.borrow() == files {
                    return;
                }
                self.change_files.set_vec(gui::change_files(&files));
                let (added, removed) = gui::change_totals(&files);
                app.set_changes_added(added);
                app.set_changes_removed(removed);
                let path = self.change_path.borrow().clone();
                let keep = files.iter().position(|f| f.path == path);
                // The open file is untouched: leave its lines (and scroll) alone.
                let same_file = keep.is_some_and(|i| {
                    self.change_data.borrow().iter().find(|f| f.path == path) == files.get(i)
                });
                *self.change_data.borrow_mut() = files;
                match keep {
                    Some(i) if same_file => {
                        app.set_change_selected(i32::try_from(i).unwrap_or(0));
                    }
                    _ => self.select_change(keep.map_or(0, |i| i32::try_from(i).unwrap_or(0))),
                }
            }
            Err(e) => {
                self.change_data.borrow_mut().clear();
                self.change_files.set_vec(Vec::new());
                self.change_lines.set_vec(Vec::new());
                app.set_changes_error(gui::es_changes_error(&e).into());
            }
        }
    }

    fn select_change(&self, index: i32) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.set_change_selected(index);
        let data = self.change_data.borrow();
        let Some(file) = usize::try_from(index).ok().and_then(|i| data.get(i)) else {
            self.change_lines.set_vec(Vec::new());
            app.set_change_note("".into());
            return;
        };
        *self.change_path.borrow_mut() = file.path.clone();
        let (rows, note) = gui::diff_rows(file);
        app.set_change_width(gui::diff_width(&rows));
        self.change_lines.set_vec(rows);
        app.set_change_note(note.into());
    }

    /// "Abrir en terminal": the old way, a terminal window on the session.
    fn open_in_terminal(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let sessions = self.sessions.list().unwrap_or_default();
        let Some(target) = gui::continue_target(&sessions, &app.get_selected_session()) else {
            show_launch(&app, "La sesión seleccionada ya no existe.".into(), false);
            return;
        };
        let (note, ok) = gui::launch_note(
            &target.cwd,
            &target.launch,
            terminal::open_claude(&target.cwd, &target.launch),
        );
        show_launch(&app, note, ok);
    }

    /// The message box: to the session being looked at (reopening it if
    /// Flowba does not run it), or, over a folder's cards, to a new session
    /// in that folder.
    fn write(&self, text: &str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let selected = app.get_selected_session().to_string();
        if selected.is_empty() {
            let folder = PathBuf::from(app.get_compose_folder().as_str());
            if folder.as_os_str().is_empty() {
                return;
            }
            // The scratch folder: nothing there to keep apart.
            let scratch = no_project_dir(system_env).is_some_and(|d| d == folder);
            self.start_session(&folder, !scratch, Some(text));
        } else if self.live.runs(&selected) {
            if let Err(e) = self.live.send(&selected, text) {
                show_launch(
                    &app,
                    format!("No se pudo enviar: {}", gui::es_host_error(&e)),
                    false,
                );
            }
            self.refresh(false);
        } else {
            *self.pending_message.borrow_mut() = Some((selected, text.to_string()));
            self.continue_session(false);
        }
    }

    /// Flowba's own naming calls are not sessions. The hook skips them, but
    /// one installed by an older Flowba does not: forget what it recorded.
    fn forget_naming_calls(&self, sessions: &mut Vec<Session>, timeline: &mut Timeline) {
        let dir = self.titles_dir.to_string_lossy();
        sessions.retain(|s| {
            if !titles::is_inside(&dir, &s.cwd) {
                return true;
            }
            if let Err(e) = forget_session(&*self.events, &*self.sessions, &*self.attention, &s.id)
            {
                log_error(format!(
                    "cannot forget naming call {}: {}",
                    s.id.as_str(),
                    e.message()
                ));
            }
            timeline.forget(&s.id);
            false
        });
    }

    /// What a session that picks no model or effort gets, as Claude Code's
    /// settings say; re-read only when the file changes.
    fn show_claude_defaults(&self, app: &AppWindow) {
        let Some(path) = claude_settings_path(system_env) else {
            return;
        };
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let mut cache = self.claude_defaults.borrow_mut();
        if cache.as_ref().is_some_and(|(at, _)| *at == modified) {
            return;
        }
        let settings = read_settings(&path).ok();
        let (model, effort) = gui::claude_default_labels(settings.as_ref());
        app.set_claude_model_label(model.as_str().into());
        app.set_claude_effort_label(effort.as_str().into());
        *cache = Some((modified, (model, effort)));
    }

    /// "+" on a project: a new Claude Code session in its folder.
    fn new_session(&self, cwd: &Path) {
        self.start_session(cwd, true, None);
    }

    /// `isolate`: may get its own worktree (never for the scratch folder).
    /// `first`: a message to send at once (written over the folder's cards).
    fn start_session(&self, cwd: &Path, isolate: bool, first: Option<&str>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !cwd.is_dir() {
            show_launch(
                &app,
                format!("La carpeta ya no existe: {}", cwd.display()),
                false,
            );
            return;
        }
        let prefs = Preferences::load(&self.prefs_path);
        let isolate = self.wants_isolation(cwd, isolate, &prefs);
        match self.live.start(cwd, prefs.session_defaults(), isolate) {
            Ok(key) => {
                app.set_continue_warning("".into());
                app.set_delete_warning("".into());
                app.set_worktree_warning("".into());
                app.set_show_activity(false);
                app.set_renaming(false);
                app.set_selected_session(key.as_str().into());
                let branch_note = if isolate {
                    " Cuando empiece a cambiar código, Claude abrirá su propia rama."
                } else {
                    ""
                };
                let sent = first.map(|text| self.live.send(&key, text));
                match sent {
                    Some(Err(e)) => show_launch(
                        &app,
                        format!("No se pudo enviar: {}", gui::es_host_error(&e)),
                        false,
                    ),
                    Some(Ok(_)) => show_launch(
                        &app,
                        format!("Sesión nueva en {}.{branch_note}", cwd.display()),
                        true,
                    ),
                    None => show_launch(
                        &app,
                        format!(
                            "Sesión nueva en {}. Escribe tu primer mensaje.{branch_note}",
                            cwd.display()
                        ),
                        true,
                    ),
                }
                self.refresh(true);
            }
            Err(e) => show_launch(
                &app,
                format!("No se pudo abrir Claude Code: {}", gui::es_host_error(&e)),
                false,
            ),
        }
    }

    /// Whether Claude should move to a branch of its own before changing code:
    /// the setting is on and `cwd` is in a git repository.
    fn wants_isolation(&self, cwd: &Path, allowed: bool, prefs: &Preferences) -> bool {
        allowed && prefs.isolate_sessions() && self.worktrees.repo_root(cwd).is_some()
    }

    /// "Eliminar rama": stops the session, removes its worktree folder and
    /// deletes its branch. Asks first when that would lose work.
    fn remove_worktree(&self, confirmed: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Ok(id) = SessionId::new(app.get_selected_session().as_str()) else {
            return;
        };
        let worktree = match self.sessions.worktree(&id) {
            Ok(Some(w)) => w,
            Ok(None) => return,
            Err(e) => {
                show_launch(
                    &app,
                    format!("No se pudo leer la rama: {}", e.message()),
                    false,
                );
                return;
            }
        };
        if !confirmed {
            match self.worktrees.status(&worktree) {
                Ok(status) if !status.is_clean() => {
                    app.set_worktree_warning(gui::worktree_warning(&worktree, status).into());
                    return;
                }
                Ok(_) => {}
                Err(e) => {
                    app.set_worktree_warning(
                        format!(
                            "No se pudo revisar la rama {} ({}). ¿Eliminarla igual?",
                            worktree.branch,
                            gui::es_worktree_error(&e)
                        )
                        .into(),
                    );
                    return;
                }
            }
        }
        app.set_worktree_warning("".into());
        // Claude must not keep working in a folder that is going away.
        self.live.stop(id.as_str());
        match self.worktrees.remove(&worktree, true) {
            Ok(()) => {
                if let Err(e) = self.sessions.delete_worktree(&id) {
                    log_error(format!(
                        "cannot forget the worktree of {}: {}",
                        id.as_str(),
                        e.message()
                    ));
                }
                show_launch(
                    &app,
                    format!("Rama {} y su carpeta eliminadas.", worktree.branch),
                    true,
                );
            }
            Err(e) => show_launch(
                &app,
                format!(
                    "No se pudo eliminar la rama {}: {}",
                    worktree.branch,
                    gui::es_worktree_error(&e)
                ),
                false,
            ),
        }
        self.refresh(true);
    }

    /// "Elegir carpeta…": the system folder dialog, then a new session.
    fn new_session_pick(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let dialog = rfd::FileDialog::new().set_title("Carpeta del proyecto");
        let picked = app
            .window()
            .with_winit_window(|w| dialog.clone().set_parent(w).pick_folder())
            .unwrap_or_else(|| dialog.pick_folder());
        if let Some(folder) = picked {
            self.new_session(&folder);
        }
    }

    /// "Sin proyecto": a shared folder in the user's home.
    fn new_session_no_project(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(dir) = no_project_dir(system_env) else {
            show_launch(&app, "No se encontró tu carpeta de usuario.".into(), false);
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            show_launch(
                &app,
                format!("No se pudo crear {}: {e}", dir.display()),
                false,
            );
            return;
        }
        // A scratch folder: nothing there to keep apart.
        self.start_session(&dir, false, None);
    }

    /// "Eliminar": asks first, then forgets the selected session in the
    /// stores and in the timeline.
    fn delete_session(&self, confirmed: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let selected = app.get_selected_session().to_string();
        let worktree = SessionId::new(selected.as_str())
            .ok()
            .and_then(|id| self.sessions.worktree(&id).ok().flatten());
        if !confirmed {
            let sessions = self.sessions.list().unwrap_or_default();
            let mut warning = gui::delete_warning(&sessions, &self.labels.borrow(), &selected)
                .unwrap_or_default();
            if let Some(w) = &worktree {
                let status = self.worktrees.status(w).unwrap_or_default();
                warning.push_str(&gui::delete_branch_note(w, status));
            }
            app.set_continue_warning("".into());
            app.set_delete_warning(warning.into());
            return;
        }
        app.set_delete_warning("".into());
        let Ok(id) = SessionId::new(selected) else {
            return;
        };
        // A session Flowba runs must not outlive its deletion.
        self.live.stop(id.as_str());
        // Nor its branch: nothing in Flowba would point to it anymore.
        if let Some(w) = &worktree
            && let Err(e) = self.worktrees.remove(w, true)
        {
            log_error(format!("cannot remove the worktree {}: {e}", w.path));
        }
        match forget_session(&*self.events, &*self.sessions, &*self.attention, &id) {
            Ok(_) => {
                if let Ok(mut timeline) = self.timeline.lock() {
                    timeline.forget(&id);
                }
                app.set_selected_session("".into());
                show_launch(&app, "Sesión eliminada de Flowba.".into(), true);
            }
            Err(e) => show_launch(&app, format!("No se pudo eliminar: {}", e.message()), false),
        }
        self.refresh(true);
    }

    fn disconnect_hook(&self) {
        let Some(hook) = &self.hook else {
            return;
        };
        *self.hook_detail.borrow_mut() = match hook.disconnect(self.clock.now_millis()) {
            Ok(Some(backup)) => format!(
                "Desconectado. Copia de seguridad de tu configuración: {}",
                backup.display()
            ),
            Ok(None) => "Desconectado.".to_string(),
            Err(e) => format!("No se pudo desconectar: {}", gui::es_hook_error(&e)),
        };
        self.refresh_hook();
    }

    /// Pulls sessions and attention from the stores and re-renders. The
    /// timeline rows are rebuilt only when `timeline_changed` (or a session
    /// label changed); models are patched, not replaced.
    fn refresh(&self, timeline_changed: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Ok(mut timeline) = self.timeline.lock() else {
            return;
        };
        let now = self.clock.now_millis();
        let offset = local_offset_secs();
        let mut problems = Vec::new();

        let mut sessions = self.sessions.list().unwrap_or_else(|e| {
            problems.push(e.message().to_string());
            Vec::new()
        });
        self.forget_naming_calls(&mut sessions, &mut timeline);
        self.poll_changes(&app);
        self.keep_changes_fresh(&app);
        let pumped = self.live.pump();
        for (local, session) in pumped.named {
            if app.get_selected_session() == local.as_str() {
                app.set_selected_session(session.as_str().into());
            }
        }
        // Hosted sessions report their plan in their own output too, so it
        // shows without the hook (the timeline skips calls it already has).
        for news in pumped.plans {
            match news {
                live::PlanNews::NewRequest(session) => {
                    timeline.new_request(&session);
                }
                live::PlanNews::Call {
                    session,
                    id,
                    tool,
                    input,
                    response,
                } => {
                    timeline.apply_plan_call(&session, Some(&id), &tool, &input, response.as_ref());
                }
            }
        }
        let labels = gui::session_labels(&sessions, &timeline);
        let labels_changed = *self.labels.borrow() != labels;

        if timeline_changed || labels_changed {
            let selected = app.get_selected_session();
            let rows = gui::timeline_rows(
                &timeline,
                &labels,
                &selected,
                Filter::parse(&app.get_filter()),
                &self.expanded.borrow(),
                offset,
            );
            gui::sync_timeline(&self.rows, rows);
            app.set_timeline_title(gui::timeline_title(&labels, &selected).into());
        }

        let pending = self.attention.pending().unwrap_or_else(|e| {
            problems.push(e.message().to_string());
            Vec::new()
        });
        let mut cards = build_cards(&sessions, &timeline, &pending, now);
        let worktrees = self.sessions.worktrees().unwrap_or_else(|e| {
            problems.push(e.message().to_string());
            Vec::new()
        });
        apply_worktrees(&mut cards, &worktrees);
        self.mark_selected_seen(&app, &mut cards, now);
        gui::sync_attention(
            &self.inbox,
            gui::inbox_rows(&pending, &cards, &labels, &timeline, offset),
        );
        self.notify_new_attention(&app, &pending);
        let prefs = Preferences::load(&self.prefs_path);
        self.notify_finished_turns(&app, &prefs, &cards, &timeline);
        self.request_titles(&prefs, &sessions, &timeline);
        self.show_claude_defaults(&app);

        let every_folder = gui::folder_rows(&cards);
        let mut folder = app.get_selected_folder().to_string();
        let picked = every_folder.iter().find(|f| f.cwd.as_str() == folder);
        if picked.is_none() && !folder.is_empty() {
            // Its last session was deleted.
            folder.clear();
            app.set_selected_folder("".into());
        }
        app.set_folder_title(picked.map(|f| f.title.clone()).unwrap_or_default());
        app.set_folder_branches(picked.map_or(0, |f| f.branches));
        let (compose_cwd, compose_title) = gui::compose_folder(&cards, &folder).unwrap_or_default();
        app.set_compose_folder(compose_cwd.into());
        app.set_compose_folder_title(compose_title.into());
        let visible = filter_cards(&cards, &app.get_search());
        gui::sync_in_place(&self.folders, gui::folder_rows(&visible));
        self.keep_prs_fresh(&app, &visible, &timeline);
        let mut tiles = gui::folder_cards(&visible, &folder);
        {
            let prs = self.prs.borrow();
            for tile in &mut tiles {
                if let Some((_, list)) = prs.get(tile.session_id.as_str()) {
                    let (label, state) = gui::card_pr(list);
                    tile.pr_label = label.into();
                    tile.pr_state = state.into();
                }
            }
        }
        app.set_cards_with_plan(tiles.iter().any(|t| t.plan_total > 0));
        gui::sync_in_place(&self.sidebar, tiles);
        self.show_detail(&app, &cards, &timeline);
        self.keep_dirty_fresh(&app);
        let counts = gui::status_counts(&sessions);
        app.set_total_sessions(i32::try_from(sessions.len()).unwrap_or(i32::MAX));
        app.set_count_active(counts.active);
        app.set_count_waiting(counts.waiting);
        app.set_count_error(counts.error);
        app.set_count_done(counts.done);

        let note = match problems.first() {
            Some(p) => format!("error: {p}"),
            None => self.note.borrow().clone(),
        };
        app.set_data_note(note.into());
        *self.labels.borrow_mut() = labels;
    }

    /// The user is looking at the selected session: whatever it finished is
    /// no longer news. Only while Flowba has the focus.
    fn mark_selected_seen(&self, app: &AppWindow, cards: &mut [SessionCard], now: i64) {
        let selected = app.get_selected_session();
        let focused = app
            .window()
            .with_winit_window(|w| w.has_focus())
            .unwrap_or(true);
        if !focused {
            return;
        }
        for card in cards
            .iter_mut()
            .filter(|c| c.id.as_str() == selected.as_str() && c.need == Need::FinishedUnseen)
        {
            card.need = Need::Idle;
            self.mark_seen(&selected, now);
        }
    }

    /// Records that the user opened a session.
    fn mark_seen(&self, session: &str, now: i64) {
        let Ok(id) = SessionId::new(session) else {
            return;
        };
        if let Err(e) = self.sessions.mark_seen(&id, now) {
            *self.note.borrow_mut() = format!("could not mark as seen: {}", e.message());
        }
    }

    /// The selected session's latest word, what its latest turn did and where
    /// it runs.
    fn show_detail(&self, app: &AppWindow, cards: &[SessionCard], timeline: &Timeline) {
        let selected = app.get_selected_session();
        let card = cards.iter().find(|c| c.id.as_str() == selected.as_str());
        let summary = card.map(|c| summarize_latest_turn(timeline, &c.id));
        app.set_detail_message(
            card.and_then(|c| c.last_message.clone())
                .unwrap_or_default()
                .into(),
        );
        app.set_detail_headline(card.map(|c| c.headline.clone()).unwrap_or_default().into());
        app.set_detail_title(card.map(|c| c.title.clone()).unwrap_or_default().into());
        app.set_detail_cwd(card.map(|c| c.cwd.clone()).unwrap_or_default().into());
        app.set_detail_branch(
            card.and_then(|c| c.branch.clone())
                .unwrap_or_default()
                .into(),
        );
        let count = |n: Option<u32>| i32::try_from(n.unwrap_or(0)).unwrap_or(i32::MAX);
        app.set_detail_edits(count(summary.map(|s| s.files_edited)));
        app.set_detail_commands(count(summary.map(|s| s.commands)));
        app.set_detail_reads(count(summary.map(|s| s.reads)));
        app.set_detail_errors(count(summary.map(|s| s.errors)));
        let activity = card.map_or(Activity::Idle, |c| c.activity);
        app.set_detail_kind(activity.as_ui().into());
        app.set_detail_label(activity.label_es().into());
        app.set_detail_tool("".into());
        self.show_live(app, &selected);
    }

    /// For a session Flowba runs itself: what it is doing now, the permission
    /// it waits on, and the writing box.
    /// For a permission that changes a file: the change, drawn as a diff.
    fn show_permission_diff(&self, app: &AppWindow, view: &live::LiveView) {
        let Some(prompt) = &view.permission else {
            self.perm_shown.borrow_mut().clear();
            self.perm_lines.set_vec(Vec::new());
            return;
        };
        // Once per request: the file does not change while it waits.
        if *self.perm_shown.borrow() == prompt.request_id {
            return;
        }
        *self.perm_shown.borrow_mut() = prompt.request_id.clone();
        app.set_permission_expanded(false);
        let cwd = view.cwd.clone();
        let read = |path: &str| {
            let p = Path::new(path);
            let full = if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            };
            std::fs::read_to_string(full).ok()
        };
        match proposed_change(&prompt.tool, &prompt.input, &read) {
            Some(change) => {
                let (rows, _) = gui::diff_rows(&change);
                app.set_perm_width(gui::diff_width(&rows));
                app.set_perm_file(change.path.as_str().into());
                app.set_perm_added(i32::try_from(change.added).unwrap_or(i32::MAX));
                app.set_perm_removed(i32::try_from(change.removed).unwrap_or(i32::MAX));
                self.perm_lines.set_vec(rows);
            }
            None => self.perm_lines.set_vec(Vec::new()),
        }
    }

    fn show_live(&self, app: &AppWindow, selected: &str) {
        let view = self.live.view(selected);
        app.set_live(view.is_some());
        let Some(view) = view else {
            // The box still writes here: show what it will start with.
            let defaults = Preferences::load(&self.prefs_path).session_defaults();
            let options = self
                .live
                .idle_options(SessionId::new(selected).ok().as_ref(), defaults);
            app.set_live_mode(options.mode.as_str().into());
            app.set_live_model(options.model.as_str().into());
            app.set_live_effort(options.effort.as_str().into());
            app.set_draft(false);
            app.set_live_busy(false);
            app.set_live_permission("".into());
            gui::sync_in_place(&self.subagents, Vec::new());
            gui::sync_in_place(&self.queued, Vec::new());
            return;
        };
        app.set_live_busy(view.busy);
        gui::sync_in_place(
            &self.queued,
            view.queued.iter().map(|q| q.as_str().into()).collect(),
        );
        app.set_live_mode(view.options.mode.as_str().into());
        app.set_live_model(view.options.model.as_str().into());
        app.set_live_effort(view.options.effort.as_str().into());
        app.set_live_can_always(
            view.permission
                .as_ref()
                .is_some_and(PermissionPrompt::can_allow_always),
        );
        self.show_permission_diff(app, &view);
        let (short, detail) = view
            .permission
            .as_ref()
            .map(|p| {
                let input: serde_json::Value = serde_json::from_str(&p.input).unwrap_or_default();
                let detail = input
                    .get("command")
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(|| p.summary.clone(), str::to_string);
                (short_prompt(&p.tool, &input), detail)
            })
            .unwrap_or_default();
        app.set_live_permission(short.into());
        app.set_live_permission_detail(detail.into());
        app.set_live_permission_agent(
            view.permission
                .as_ref()
                .and_then(|p| p.subagent.clone())
                .unwrap_or_default()
                .into(),
        );
        app.set_live_queued(i32::try_from(view.queued_permissions).unwrap_or(i32::MAX));
        gui::sync_in_place(
            &self.subagents,
            view.subagents.iter().map(gui::subagent_row).collect(),
        );
        if !view.text.is_empty() {
            app.set_detail_message(view.text.clone().into());
        }
        let headline = if view.ended {
            "La sesión terminó.".to_string()
        } else if view.permission.is_some() {
            "Te espera: permiso".to_string()
        } else if let Some(tool) = &view.tool {
            format!("Trabajando · {tool}")
        } else if view.busy {
            "Claude está pensando…".to_string()
        } else if view.failed {
            "El último turno falló.".to_string()
        } else if view.text.is_empty() {
            "Escribe tu mensaje.".to_string()
        } else {
            "Lista. Escribe tu siguiente mensaje.".to_string()
        };
        app.set_detail_headline(headline.into());
        app.set_detail_tool(view.tool.clone().unwrap_or_default().into());
        // What it is doing right now, ahead of what the hooks last said.
        if view.permission.is_some() {
            app.set_detail_kind("waiting".into());
            app.set_detail_label(Activity::Waiting.label_es().into());
        } else if view.busy && app.get_detail_kind() == "idle" {
            app.set_detail_kind("thinking".into());
            app.set_detail_label(Activity::Thinking.label_es().into());
        }
        if app.get_detail_cwd().is_empty() {
            app.set_detail_cwd(view.cwd.display().to_string().into());
        }
        // Not named yet: Claude Code names the session after the first message.
        let draft = app.get_detail_title().is_empty();
        app.set_draft(draft);
        if draft {
            app.set_detail_title("Sesión nueva".into());
            app.set_timeline_title("Sesión nueva".into());
            app.set_detail_label("Sesión nueva".into());
        }
    }

    /// Hands sessions that are due for a generated name to the worker (only
    /// when the person turned that on).
    fn request_titles(&self, prefs: &Preferences, sessions: &[Session], timeline: &Timeline) {
        if !prefs.generate_titles() {
            return;
        }
        for request in self.titles.borrow_mut().due(sessions, timeline) {
            if self.title_requests.send(request).is_err() {
                log_error("title worker is gone; titles will not be generated");
                return;
            }
        }
    }

    /// Flashes the taskbar button when a long turn ends while Flowba is in
    /// the background (if the user did not turn this off).
    fn notify_finished_turns(
        &self,
        app: &AppWindow,
        prefs: &Preferences,
        cards: &[SessionCard],
        timeline: &Timeline,
    ) {
        let finished =
            self.finishes
                .borrow_mut()
                .observe(cards, timeline, prefs.notify_after_secs());
        if finished.is_empty() || !prefs.notify_finished() {
            return;
        }
        app.window().with_winit_window(|w| {
            if !w.has_focus() {
                w.request_user_attention(Some(UserAttentionType::Informational));
            }
        });
    }

    /// Flashes the taskbar button when an item arrives while Flowba is in
    /// the background. Items already pending at startup don't flash.
    fn notify_new_attention(&self, app: &AppWindow, pending: &[AttentionItem]) {
        let newest = pending.iter().map(|a| a.id.0).max();
        let previous = self.newest_attention.replace(Some(newest.unwrap_or(0)));
        let arrived = matches!((previous, newest), (Some(before), Some(now)) if now > before);
        if arrived {
            app.window().with_winit_window(|w| {
                if !w.has_focus() {
                    w.request_user_attention(Some(UserAttentionType::Informational));
                }
            });
        }
    }
}

/// Asks Claude Code for names one at a time, off the UI thread. A failure
/// only means the session keeps the name it has.
fn spawn_title_worker(
    sessions: Arc<dyn SessionStore>,
    work_dir: PathBuf,
) -> Sender<(SessionId, TitleRequest)> {
    let (tx, rx) = channel::<(SessionId, TitleRequest)>();
    std::thread::spawn(move || {
        let generator = ClaudeTitleGenerator::new(work_dir);
        for (id, request) in rx {
            if let Err(e) = generate_and_store(
                &generator,
                &*sessions,
                &id,
                &request,
                SystemClock.now_millis(),
            ) {
                log_error(format!("title for session {}: {e}", id.as_str()));
            }
        }
    });
    tx
}

/// Flowba's own log file, set once at startup (see [`start_logging`]).
static APP_LOG: OnceLock<Arc<ErrorLog>> = OnceLock::new();

/// Writes a problem nobody sees on screen to `logs/flowba.log`.
fn log_error(message: impl AsRef<str>) {
    if let Some(log) = APP_LOG.get() {
        log.append(message.as_ref());
    }
}

/// Opens the log, records every panic (any thread) with its location and
/// backtrace, and tells how the previous run ended.
fn start_logging(logs: &Path) -> PreviousRun {
    let log = APP_LOG.get_or_init(|| Arc::new(ErrorLog::new(logs.join(APP_LOG_FILE))));
    let previous_hook = std::panic::take_hook();
    let hook_log = log.clone();
    let hook_logs = logs.to_path_buf();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let message = panic_message(info.payload());
        // For the notice on the next start: what and where, in one line.
        error_log::record_panic(
            &hook_logs,
            &error_log::panic_summary(&message, location.as_deref()),
        );
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        hook_log.append(&panic_report(
            std::thread::current().name(),
            &message,
            location,
            Some(&backtrace),
        ));
        previous_hook(info);
    }));
    let previous = error_log::begin_run(logs);
    log.append(&format!(
        "Flowba {} started{}",
        flowba::VERSION,
        match &previous {
            PreviousRun::Clean => String::new(),
            PreviousRun::Panicked(what) => format!(" (the previous run panicked: {what})"),
            PreviousRun::Vanished => " (the previous run ended without closing and logged no \
                 panic: closed from outside, e.g. Task Manager or shutdown, or a native crash)"
                .to_string(),
        }
    ));
    previous
}

/// Debug builds only: `FLOWBA_TEST_PANIC=1` panics on the UI thread two
/// seconds after start, to check the crash log and the banner by hand.
#[cfg(debug_assertions)]
fn schedule_test_panic() {
    if std::env::var_os("FLOWBA_TEST_PANIC").is_some() {
        Timer::single_shot(Duration::from_secs(2), || {
            panic!("FLOWBA_TEST_PANIC: deliberate panic to test the crash log")
        });
    }
}

#[cfg(not(debug_assertions))]
fn schedule_test_panic() {}

fn show_launch(app: &AppWindow, note: String, ok: bool) {
    app.set_launch_ok(ok);
    app.set_launch_note(note.into());
}

fn main() -> Result<(), slint::PlatformError> {
    // Started by a previous Flowba to install an update: no window.
    if let Some(args) = UpdaterArgs::parse(std::env::args_os().skip(1)) {
        updater::run(&args);
        return Ok(());
    }

    let data = data_dir(system_env);
    // Before anything opens the database: earlier versions kept it in
    // AppData, where Claude Desktop's sessions write to a private copy.
    let moved = legacy_data_dir(system_env).map_or(DataMove::NotNeeded, |legacy| {
        move_legacy_data(&legacy, &data, &db_path(system_env))
    });
    let logs = logs_dir(system_env);
    let previous_run = start_logging(&logs);
    match &moved {
        DataMove::NotNeeded => {}
        DataMove::Moved { from, to } => log_error(format!(
            "data moved from {} to {} (the old folder stays as a backup)",
            from.display(),
            to.display()
        )),
        DataMove::Failed(e) => log_error(format!("cannot move the data out of AppData: {e}")),
    }
    updater::clean_updates(&data);
    let install = std::env::current_exe()
        .map(|exe| install_kind(&exe))
        .unwrap_or(updater::InstallKind::Portable);

    let app =
        AppWindow::new().inspect_err(|e| log_error(format!("cannot create the window: {e}")))?;
    let stores = open_stores();
    let title_requests = spawn_title_worker(stores.sessions.clone(), data.join("titles"));

    // Observer wiring: the poller is the event source, the timeline feed
    // keeps the in-memory projection the screen renders.
    let timeline = Arc::new(Mutex::new(Timeline::default()));
    let feed = Arc::new(TimelineFeed::new(timeline.clone()));
    let mut bus = EventBus::new();
    bus.subscribe(feed.clone());
    let poller = StorePoller::new(stores.events.clone(), bus);

    let mut note = stores.note;
    if let Err(e) = poller.prime(HISTORY_EVENTS) {
        note = format!("error leyendo historial: {}", e.message());
    }
    feed.take_dirty();

    let screen = Rc::new(Screen {
        app: app.as_weak(),
        timeline,
        events: stores.events.clone(),
        sessions: stores.sessions.clone(),
        attention: stores.attention,
        clock: SystemClock,
        rows: Rc::new(VecModel::default()),
        sidebar: Rc::new(VecModel::default()),
        folders: Rc::new(VecModel::default()),
        inbox: Rc::new(VecModel::default()),
        expanded: RefCell::default(),
        labels: RefCell::default(),
        note: RefCell::new(note),
        newest_attention: Cell::default(),
        hook: HookSetup::from_env(system_env),
        hook_detail: RefCell::default(),
        updates: UpdateFlow::start(Arc::new(GitHubReleases::default()), install.clone(), &data),
        live: live::LiveSessions::new(
            Arc::new(ClaudeHost::with_log(Arc::new(ErrorLog::new(
                logs.join(CLAUDE_LOG_FILE),
            )))),
            stores.sessions.clone(),
        ),
        prefs_path: data.join(PREFERENCES_FILE),
        titles_dir: data.join("titles"),
        finishes: RefCell::default(),
        changes: Arc::new(GitChanges),
        pull_requests: Arc::new(GhPullRequests),
        prs_rx: RefCell::default(),
        prs: RefCell::default(),
        prs_error: RefCell::default(),
        detail_prs: Rc::new(VecModel::default()),
        worktrees: Arc::new(GitWorktrees),
        changes_rx: RefCell::default(),
        change_data: RefCell::default(),
        perm_lines: Rc::new(VecModel::default()),
        subagents: Rc::new(VecModel::default()),
        queued: Rc::new(VecModel::default()),
        perm_shown: RefCell::default(),
        change_path: RefCell::default(),
        changes_at: Cell::new(None),
        change_files: Rc::new(VecModel::default()),
        change_lines: Rc::new(VecModel::default()),
        dirty_rx: RefCell::default(),
        dirty_at: Cell::new(None),
        dirty: RefCell::default(),
        titles: RefCell::new(TitleRefresher::new(
            SystemClock.now_millis() - STARTUP_LOOKBACK_MS,
        )),
        title_requests,
        pending_message: RefCell::default(),
        claude_defaults: RefCell::default(),
    });
    app.set_version(flowba::VERSION.into());
    app.set_check_updates(screen.updates.checks_enabled());
    {
        let prefs = Preferences::load(&screen.prefs_path);
        app.set_notify_finished(prefs.notify_finished());
        app.set_generate_titles(prefs.generate_titles());
    }
    app.set_data_path(db_path(system_env).display().to_string().into());

    // After an update the registered hook is the previous version's: an
    // installed Flowba refreshes its own entry (with a backup) by itself.
    let outdated = screen
        .hook
        .as_ref()
        .is_some_and(|h| matches!(h.state(), Ok(HookState::Outdated)));
    // Same after the data moved: the registered hook still writes to the
    // old folder.
    let data_moved = matches!(moved, DataMove::Moved { .. });
    if outdated && (install.updates_in_place() || data_moved) {
        screen.connect_hook();
    }
    screen.refresh_hook();
    if let Some((note, good)) = gui::es_data_move(&moved) {
        show_launch(&app, note, good);
    }

    app.on_install_update({
        let screen = screen.clone();
        move || {
            if let Some(app) = screen.app.upgrade() {
                screen.updates.install(&app);
            }
        }
    });
    app.on_check_updates_now({
        let screen = screen.clone();
        move || {
            if let Some(app) = screen.app.upgrade() {
                screen.updates.check_now(&app);
            }
        }
    });
    app.on_send_message({
        let screen = screen.clone();
        move |text| screen.write(text.as_str())
    });
    app.on_answer_permission({
        let screen = screen.clone();
        move |answer| {
            let Some(app) = screen.app.upgrade() else {
                return;
            };
            let answer = match answer.as_str() {
                "always" => PermissionAnswer::AllowAlways,
                "deny" => PermissionAnswer::Deny,
                _ => PermissionAnswer::Allow,
            };
            let selected = app.get_selected_session();
            if let Err(e) = screen.live.answer(selected.as_str(), answer) {
                show_launch(
                    &app,
                    format!("No se pudo responder: {}", gui::es_host_error(&e)),
                    false,
                );
            }
            // Answered here: the item in the inbox is settled, whatever the
            // answer (a denial leaves no later event to clear it).
            if let Ok(id) = SessionId::new(selected.as_str())
                && let Err(e) = screen
                    .attention
                    .resolve_session(&id, screen.clock.now_millis())
            {
                log_error(format!(
                    "cannot settle the inbox of {}: {}",
                    id.as_str(),
                    e.message()
                ));
            }
            screen.refresh(false);
        }
    });
    app.set_isolate_sessions(Preferences::load(&screen.prefs_path).isolate_sessions());
    app.on_set_isolate_sessions({
        let screen = screen.clone();
        move |on| {
            let mut prefs = Preferences::load(&screen.prefs_path);
            prefs.set_isolate_sessions(on);
            if let Err(e) = prefs.save() {
                log_error(format!("cannot save preferences: {e}"));
            }
            if let Some(app) = screen.app.upgrade() {
                app.set_isolate_sessions(on);
            }
        }
    });
    app.on_remove_worktree({
        let screen = screen.clone();
        move |confirmed| screen.remove_worktree(confirmed)
    });
    app.on_set_live_option({
        let screen = screen.clone();
        move |kind, value| {
            let Some(app) = screen.app.upgrade() else {
                return;
            };
            let Some(kind) = live::OptionKind::parse(kind.as_str()) else {
                return;
            };
            let selected = app.get_selected_session().to_string();
            let changed = if screen.live.runs(&selected) {
                screen.live.set_option(&selected, kind, value.as_str())
            } else {
                // Not running (or not started): for when it starts.
                let defaults = Preferences::load(&screen.prefs_path).session_defaults();
                let session = SessionId::new(selected).ok();
                screen
                    .live
                    .set_idle_option(session.as_ref(), defaults, kind, value.as_str())
            };
            match changed {
                // The last choice becomes the default for new sessions.
                Ok(options) => {
                    let mut prefs = Preferences::load(&screen.prefs_path);
                    prefs.set_session_defaults(&options);
                    if let Err(e) = prefs.save() {
                        log_error(format!("cannot save the session defaults: {e}"));
                    }
                }
                Err(e) => show_launch(
                    &app,
                    format!("No se pudo cambiar la opción: {}", gui::es_host_error(&e)),
                    false,
                ),
            }
            screen.refresh(false);
        }
    });
    app.on_send_queued_now({
        let screen = screen.clone();
        move || {
            let Some(app) = screen.app.upgrade() else {
                return;
            };
            if let Err(e) = screen
                .live
                .send_queued_now(app.get_selected_session().as_str())
            {
                show_launch(&app, gui::es_interrupt_failed(&e), false);
            }
            screen.refresh(false);
        }
    });
    app.on_unqueue({
        let screen = screen.clone();
        move |index| {
            let Some(app) = screen.app.upgrade() else {
                return;
            };
            if let Ok(index) = usize::try_from(index) {
                screen
                    .live
                    .unqueue(app.get_selected_session().as_str(), index);
            }
            screen.refresh(false);
        }
    });
    app.on_interrupt_live({
        let screen = screen.clone();
        move || {
            let Some(app) = screen.app.upgrade() else {
                return;
            };
            if let Err(e) = screen.live.interrupt(app.get_selected_session().as_str()) {
                show_launch(
                    &app,
                    format!("No se pudo interrumpir: {}", gui::es_host_error(&e)),
                    false,
                );
            }
            screen.refresh(false);
        }
    });
    app.on_rename_session({
        let screen = screen.clone();
        move |session_id, title| {
            let title = title.trim();
            if let (Ok(id), false) = (SessionId::new(session_id.as_str()), title.is_empty()) {
                let title: String = title.chars().take(TITLE_MAX_CHARS).collect();
                if let Err(e) = screen.sessions.set_title(
                    &id,
                    &title,
                    TitleSource::User,
                    screen.clock.now_millis(),
                ) {
                    log_error(format!("cannot rename {}: {}", id.as_str(), e.message()));
                    *screen.note.borrow_mut() = format!("no se pudo renombrar: {}", e.message());
                }
            }
            screen.refresh(true);
        }
    });
    app.on_set_generate_titles({
        let screen = screen.clone();
        move |on| {
            let mut prefs = Preferences::load(&screen.prefs_path);
            prefs.set_generate_titles(on);
            if let Err(e) = prefs.save()
                && let Some(app) = screen.app.upgrade()
            {
                show_launch(
                    &app,
                    format!("No se pudo guardar la preferencia: {e}"),
                    false,
                );
            }
        }
    });
    app.on_set_notify_finished({
        let screen = screen.clone();
        move |on| {
            let mut prefs = Preferences::load(&screen.prefs_path);
            prefs.set_notify_finished(on);
            if let Err(e) = prefs.save()
                && let Some(app) = screen.app.upgrade()
            {
                show_launch(
                    &app,
                    format!("No se pudo guardar la preferencia: {e}"),
                    false,
                );
            }
        }
    });
    app.on_set_check_updates({
        let screen = screen.clone();
        move |on| {
            if let Some(app) = screen.app.upgrade() {
                screen.updates.set_checks_enabled(&app, on);
            }
        }
    });
    app.on_open_data_folder({
        let screen = screen.clone();
        move || {
            let db = db_path(system_env);
            let folder = db.parent().unwrap_or(Path::new("."));
            if let (Err(e), Some(app)) = (desktop::open_folder(folder), screen.app.upgrade()) {
                show_launch(
                    &app,
                    format!("No se pudo abrir la carpeta: {}", gui::es_desktop_error(&e)),
                    false,
                );
            }
        }
    });

    app.on_connect_hook({
        let screen = screen.clone();
        move || screen.connect_hook()
    });
    app.on_disconnect_hook({
        let screen = screen.clone();
        move || screen.disconnect_hook()
    });

    app.set_timeline(ModelRc::from(screen.rows.clone()));
    app.set_sidebar(ModelRc::from(screen.sidebar.clone()));
    app.set_folders(ModelRc::from(screen.folders.clone()));
    app.set_change_files(ModelRc::from(screen.change_files.clone()));
    app.set_change_lines(ModelRc::from(screen.change_lines.clone()));
    app.set_perm_lines(ModelRc::from(screen.perm_lines.clone()));
    app.set_subagents(ModelRc::from(screen.subagents.clone()));
    app.set_detail_prs(ModelRc::from(screen.detail_prs.clone()));
    app.on_open_link(|url| {
        if let Err(e) = desktop::open_url(url.as_str()) {
            log_error(format!("cannot open {url}: {e:?}"));
        }
    });
    app.set_live_messages(ModelRc::from(screen.queued.clone()));
    app.set_attention(ModelRc::from(screen.inbox.clone()));
    screen.refresh(true);

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, POLL_EVERY, {
        let screen = screen.clone();
        let ticks = Cell::new(0u32);
        move || {
            // The hook can also be (un)installed from a terminal.
            ticks.set(ticks.get().wrapping_add(1));
            if ticks.get().is_multiple_of(HOOK_CHECK_EVERY_TICKS) {
                screen.refresh_hook();
            }
            if let Err(e) = poller.poll(POLL_BATCH) {
                *screen.note.borrow_mut() = format!("error leyendo eventos: {}", e.message());
            }
            screen.refresh(feed.take_dirty());
            if let Some(app) = screen.app.upgrade() {
                screen.updates.poll(&app);
            }
        }
    });

    app.on_select_session({
        let screen = screen.clone();
        move |session_id| {
            if let Some(app) = screen.app.upgrade() {
                if app.get_selected_session() != session_id {
                    app.set_continue_warning("".into());
                    app.set_delete_warning("".into());
                    app.set_show_activity(false);
                    app.set_renaming(false);
                    app.set_message_expanded(false);
                }
                app.set_selected_session(session_id.clone());
                screen.mark_seen(session_id.as_str(), screen.clock.now_millis());
            }
            screen.refresh(true);
        }
    });

    app.on_search_changed({
        let screen = screen.clone();
        move |_| screen.refresh(false)
    });
    app.on_mark_seen({
        let screen = screen.clone();
        move |session_id| {
            screen.mark_seen(session_id.as_str(), screen.clock.now_millis());
            screen.refresh(false);
        }
    });

    app.on_continue_session({
        let screen = screen.clone();
        move |force| {
            // "Continuar" by itself carries no message; "Continuar igual"
            // keeps the one that was written.
            if !force {
                screen.pending_message.borrow_mut().take();
            }
            screen.continue_session(force)
        }
    });
    app.on_open_changes({
        let screen = screen.clone();
        move || screen.open_changes()
    });
    app.on_select_change({
        let screen = screen.clone();
        move |i| screen.select_change(i)
    });
    app.on_open_in_terminal({
        let screen = screen.clone();
        move || screen.open_in_terminal()
    });
    app.on_new_session({
        let screen = screen.clone();
        move |cwd| screen.new_session(Path::new(cwd.as_str()))
    });
    app.on_new_session_pick({
        let screen = screen.clone();
        move || screen.new_session_pick()
    });
    app.on_new_session_no_project({
        let screen = screen.clone();
        move || screen.new_session_no_project()
    });
    app.on_delete_session({
        let screen = screen.clone();
        move |confirmed| screen.delete_session(confirmed)
    });

    app.on_set_filter({
        let screen = screen.clone();
        move |filter| {
            if let Some(app) = screen.app.upgrade() {
                app.set_filter(filter);
            }
            screen.refresh(true);
        }
    });

    app.on_clean_branches({
        let screen = screen.clone();
        move |folder| screen.clean_branches(folder.as_str())
    });

    app.on_toggle_event({
        let screen = screen.clone();
        move |index| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            if let Some(mut row) = screen.rows.row_data(index) {
                row.expanded = !row.expanded;
                let key = row.key.to_string();
                let mut expanded = screen.expanded.borrow_mut();
                if row.expanded {
                    expanded.insert(key);
                } else {
                    expanded.remove(&key);
                }
                screen.rows.set_row_data(index, row);
            }
        }
    });

    app.on_resolve_attention({
        let screen = screen.clone();
        move |id| {
            let now = screen.clock.now_millis();
            if let Err(e) = screen.attention.resolve(AttentionId(i64::from(id)), now) {
                *screen.note.borrow_mut() = format!("no se pudo marcar: {}", e.message());
            }
            if let Some(pos) = screen.inbox.iter().position(|a| a.id == id) {
                screen.inbox.remove(pos);
            }
            screen.refresh(false);
        }
    });

    app.set_crashed(previous_run.crashed());
    app.set_crash_detail(gui::es_crash_detail(&previous_run).into());
    app.on_open_error_log({
        let screen = screen.clone();
        let file = logs.join(APP_LOG_FILE);
        move || {
            let opened = if file.is_file() {
                desktop::open_file(&file)
            } else {
                desktop::open_folder(file.parent().unwrap_or(Path::new(".")))
            };
            if let (Err(e), Some(app)) = (opened, screen.app.upgrade()) {
                show_launch(
                    &app,
                    format!(
                        "No se pudo abrir el registro: {}",
                        gui::es_desktop_error(&e)
                    ),
                    false,
                );
            }
        }
    });
    schedule_test_panic();

    let result = app.run();
    if let Err(e) = &result {
        log_error(format!("the window stopped with an error: {e}"));
    }
    // Close the Claude Code processes Flowba started.
    screen.live.stop_all();
    error_log::end_run(&logs);
    log_error("Flowba closed");
    result
}
