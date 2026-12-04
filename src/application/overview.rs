//! One card per session: what it is about, what it needs from the human and
//! its latest word. Pure projection of sessions, timeline and attention items;
//! no store and no UI toolkit. Text for the user is Spanish (like `view`).

use std::collections::HashMap;

use super::normalize::truncate;
use super::plan::{Plan, Step, StepStatus};
use super::timeline::{EntryKind, EntryStatus, Timeline, TimelineEntry};
use super::view::relative_time_es;
use crate::domain::{
    AttentionItem, AttentionKind, Millis, Session, SessionId, SessionStatus, Worktree,
    project_name_from_cwd,
};

const SHORT_ID_CHARS: usize = 8;
const HEADLINE_DETAIL_MAX_CHARS: usize = 100;
/// The thing an activity acts on ("cargo test", "main.rs").
const DOING_OBJECT_MAX_CHARS: usize = 48;

/// Why a session is where it is in the list. The order of the variants is the
/// order of the list: what needs the human first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Need {
    /// A permission, a question or a block is pending.
    WaitsForYou,
    /// Claude finished a turn and the human has not opened the session since.
    FinishedUnseen,
    Working,
    /// Waiting with nothing new, or closed.
    Idle,
}

impl Need {
    pub fn as_ui(self) -> &'static str {
        match self {
            Self::WaitsForYou => "needs-you",
            Self::FinishedUnseen => "finished",
            Self::Working => "working",
            Self::Idle => "idle",
        }
    }
}

/// What a session is doing, as one icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Activity {
    Thinking,
    Editing,
    Running,
    Reading,
    Searching,
    /// Waits for the human (permission, question).
    Waiting,
    /// Blocked or failed.
    Error,
    /// Finished a turn.
    Done,
    Idle,
}

impl Activity {
    pub fn as_ui(self) -> &'static str {
        match self {
            Self::Thinking => "thinking",
            Self::Editing => "editing",
            Self::Running => "running",
            Self::Reading => "reading",
            Self::Searching => "searching",
            Self::Waiting => "waiting",
            Self::Error => "error",
            Self::Done => "done",
            Self::Idle => "idle",
        }
    }

    /// One or two words for people, instead of a sentence.
    pub fn label_es(self) -> &'static str {
        match self {
            Self::Thinking => "Pensando",
            Self::Editing => "Editando",
            Self::Running => "Ejecutando",
            Self::Reading => "Leyendo",
            Self::Searching => "Buscando",
            Self::Waiting => "Te espera",
            Self::Error => "Bloqueada",
            Self::Done => "Lista",
            Self::Idle => "En pausa",
        }
    }
}

fn working_activity(tool: Option<&str>) -> Activity {
    match tool {
        Some(t) if EDIT_TOOLS.contains(&t) => Activity::Editing,
        Some("Bash") => Activity::Running,
        Some("Read") => Activity::Reading,
        Some("Grep" | "Glob" | "WebSearch" | "WebFetch") => Activity::Searching,
        _ => Activity::Thinking,
    }
}

fn activity_of(
    need: Need,
    status: SessionStatus,
    waiting_on: Option<&AttentionItem>,
    tool: Option<&str>,
) -> Activity {
    match need {
        Need::WaitsForYou => match waiting_on {
            Some(item) if item.kind == AttentionKind::Blocked => Activity::Error,
            _ => Activity::Waiting,
        },
        Need::FinishedUnseen => Activity::Done,
        Need::Working if status == SessionStatus::Error => Activity::Error,
        Need::Working => working_activity(tool),
        Need::Idle => Activity::Idle,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCard {
    pub id: SessionId,
    pub project: String,
    pub cwd: String,
    /// The folder it is listed under: its own, or for a session on a
    /// worktree, the repository's.
    pub group: String,
    /// The branch it works on (`worktree-<task>`), when it has its own worktree.
    pub branch: Option<String>,
    pub title: String,
    pub status: SessionStatus,
    pub need: Need,
    pub activity: Activity,
    /// What the current activity acts on: the command's first line, the
    /// file name or the description. `None` when there is nothing to name.
    pub doing_object: Option<String>,
    /// How long the current step has been going, while it works.
    pub doing_for: Option<Millis>,
    /// The person's latest message to it, so a glance tells what it is on.
    pub asked: Option<String>,
    /// A few steps of its plan around the one under way (see `plan_window`).
    pub steps: Vec<Step>,
    /// Steps done and in all, when it keeps a plan.
    pub plan_done: usize,
    pub plan_total: usize,
    /// One line: what it needs, or how it ended (empty while it works: the
    /// activity and `doing_object` say it).
    pub headline: String,
    pub last_message: Option<String>,
    /// When Claude's latest message arrived, i.e. when its turn ended.
    pub finished_at: Option<Millis>,
    /// Unattended attention items.
    pub pending: u32,
    pub last_event_at: Millis,
    /// "hace 5 min".
    pub ago: String,
}

pub fn short_id(id: &SessionId) -> String {
    id.as_str().chars().take(SHORT_ID_CHARS).collect()
}

/// The title the user sees: the best one stored, else the first prompt seen by
/// the timeline (sessions from before titles were stored), else a short id.
pub fn display_title(session: &Session, timeline: &Timeline) -> String {
    session
        .digest
        .title
        .clone()
        .or_else(|| timeline.session_title(&session.id).map(str::to_string))
        .unwrap_or_else(|| format!("sesión {}", short_id(&session.id)))
}

/// A prompt the person did not type: a tagged message their tools add to
/// the conversation (`<task-notification>`, `<system-reminder>`, a slash
/// command's `<command-name>`...).
pub fn is_injected(prompt: &str) -> bool {
    let Some(rest) = prompt.trim_start().strip_prefix('<') else {
        return false;
    };
    let name_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(rest.len());
    name_len > 0 && matches!(rest[name_len..].chars().next(), Some('>' | ' '))
}

/// Markdown read as plain text: `[text](url)` keeps the text; `**`, `__` and
/// backticks go.
pub fn plain_text(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let url = &after[close + 2..];
            url.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, next)) if !after[..close].contains('[') => {
                out.push_str(&after[..close]);
                rest = &after[next..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn need_of(session: &Session, pending: u32) -> Need {
    if pending > 0 {
        return Need::WaitsForYou;
    }
    match session.status {
        SessionStatus::Active | SessionStatus::Error => Need::Working,
        SessionStatus::Waiting | SessionStatus::Done => {
            if session.digest.has_unseen_message() {
                Need::FinishedUnseen
            } else {
                Need::Idle
            }
        }
    }
}

fn headline(session: &Session, need: Need, waiting_on: Option<&AttentionItem>) -> String {
    let detail = |text: &str| truncate(&plain_text(first_line(text)), HEADLINE_DETAIL_MAX_CHARS);
    let last = session.digest.last_message.as_deref().map(detail);
    match need {
        Need::WaitsForYou => match waiting_on {
            Some(item) if item.kind == AttentionKind::Blocked => {
                format!("Bloqueada: {}", detail(&item.message))
            }
            Some(item) => format!("Te espera: {}", detail(&item.message)),
            None => "Te espera".to_string(),
        },
        Need::FinishedUnseen => match last {
            Some(text) => format!("Terminó: {text}"),
            None => "Terminó".to_string(),
        },
        // The activity and `doing_object` say it.
        Need::Working => String::new(),
        // The activity says it is closed; what it left is still worth a line.
        Need::Idle if session.status == SessionStatus::Done => last.unwrap_or_default(),
        Need::Idle => match last {
            Some(text) => format!("Lista · {text}"),
            None => "En pausa".to_string(),
        },
    }
}

/// What the activity acts on, from the session's latest step.
fn object_of(activity: Activity, latest: Option<&TimelineEntry>) -> Option<String> {
    let acts_on = matches!(
        activity,
        Activity::Editing | Activity::Running | Activity::Reading | Activity::Searching
    );
    latest.filter(|_| acts_on).and_then(|e| {
        let name = |path: &str| {
            let trimmed = path.trim_end_matches(['/', '\\']);
            trimmed
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(trimmed)
                .to_string()
        };
        e.command
            .as_deref()
            .map(|c| first_line(c).to_string())
            .or_else(|| e.files.first().map(|f| name(f)))
            .or_else(|| {
                let d = e.description.as_str();
                let d = d.split_once(": ").map_or(d, |(_, rest)| rest);
                (!d.trim().is_empty()).then(|| first_line(d).to_string())
            })
            .map(|o| truncate(o.trim(), DOING_OBJECT_MAX_CHARS))
    })
}

/// How many plan steps a card shows.
pub const PLAN_STEPS_SHOWN: usize = 4;

/// Up to `PLAN_STEPS_SHOWN` steps around the one under way (else the next to
/// do, else the last ones): one before it for context, then what follows.
pub fn plan_window(plan: &Plan) -> Vec<Step> {
    let steps = &plan.steps;
    let focus = steps
        .iter()
        .position(|s| s.status == StepStatus::Active)
        .or_else(|| steps.iter().position(|s| s.status == StepStatus::Pending))
        .unwrap_or(steps.len().saturating_sub(1));
    let start = focus
        .saturating_sub(1)
        .min(steps.len().saturating_sub(PLAN_STEPS_SHOWN));
    steps
        .iter()
        .skip(start)
        .take(PLAN_STEPS_SHOWN)
        .cloned()
        .collect()
}

/// Cards for every session, ordered by what needs the human first, then the
/// most recent activity.
pub fn build_cards(
    sessions: &[Session],
    timeline: &Timeline,
    attention: &[AttentionItem],
    now: Millis,
) -> Vec<SessionCard> {
    let mut oldest_pending: HashMap<&SessionId, (&AttentionItem, u32)> = HashMap::new();
    for item in attention.iter().filter(|a| a.resolved_at.is_none()) {
        oldest_pending
            .entry(&item.session_id)
            .and_modify(|(_, n)| *n += 1)
            .or_insert((item, 1));
    }
    let mut last_tool: HashMap<&SessionId, Option<&str>> = HashMap::new();
    let mut latest: HashMap<&SessionId, &TimelineEntry> = HashMap::new();
    let mut asked: HashMap<&SessionId, &str> = HashMap::new();
    for entry in timeline.newest_first() {
        last_tool
            .entry(&entry.session_id)
            .or_insert(entry.tool.as_deref());
        latest.entry(&entry.session_id).or_insert(entry);
        if entry.kind == EntryKind::Prompt {
            let text = entry
                .description
                .strip_prefix("Prompt: ")
                .unwrap_or(&entry.description);
            if !is_injected(text) {
                asked.entry(&entry.session_id).or_insert(text);
            }
        }
    }

    let mut cards: Vec<SessionCard> = sessions
        .iter()
        .map(|s| {
            let (waiting_on, pending) = match oldest_pending.get(&s.id) {
                Some((item, n)) => (Some(*item), *n),
                None => (None, 0),
            };
            let need = need_of(s, pending);
            // Seen, but it did leave a result: still "ready", not "paused".
            let ready = need == Need::Idle
                && s.status == SessionStatus::Waiting
                && s.digest.last_message.is_some();
            let activity = if ready {
                Activity::Done
            } else {
                activity_of(
                    need,
                    s.status,
                    waiting_on,
                    last_tool.get(&s.id).copied().flatten(),
                )
            };
            let plan = timeline.plan(&s.id);
            let doing_for = latest
                .get(&s.id)
                .filter(|_| need == Need::Working)
                .map(|e| (now - e.started_at).max(0));
            let title = display_title(s, timeline);
            // Not when the title already is that message.
            let asked = asked
                .get(&s.id)
                .map(|a| truncate(&plain_text(first_line(a)), HEADLINE_DETAIL_MAX_CHARS))
                .filter(|a| a.trim() != title.trim());
            SessionCard {
                id: s.id.clone(),
                project: s.project.clone(),
                cwd: s.cwd.clone(),
                group: s.cwd.clone(),
                branch: None,
                title,
                status: s.status,
                need,
                activity,
                doing_object: object_of(activity, latest.get(&s.id).copied()),
                doing_for,
                steps: plan.map(plan_window).unwrap_or_default(),
                plan_done: plan.map_or(0, Plan::done),
                plan_total: plan.map_or(0, |p| p.steps.len()),
                asked,
                headline: headline(s, need, waiting_on),
                last_message: s.digest.last_message.clone(),
                finished_at: s.digest.last_message_at,
                pending,
                last_event_at: s.last_event_at,
                ago: relative_time_es(now, s.last_event_at),
            }
        })
        .collect();
    cards.sort_by(|a, b| {
        a.need
            .cmp(&b.need)
            .then_with(|| b.last_event_at.cmp(&a.last_event_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    cards
}

/// Lowercase and without Spanish accents, so "sesion" finds "sesión".
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Cards whose title, project or folder contain every word of `query`
/// (case and accents ignored). An empty query keeps them all, in order.
pub fn filter_cards(cards: &[SessionCard], query: &str) -> Vec<SessionCard> {
    let terms: Vec<String> = query.split_whitespace().map(fold).collect();
    cards
        .iter()
        .filter(|c| {
            let haystack = fold(&format!("{} {} {}", c.title, c.project, c.cwd));
            terms.iter().all(|t| haystack.contains(t.as_str()))
        })
        .cloned()
        .collect()
}

/// When the session's latest turn began (its last prompt), if known.
pub fn latest_turn_started_at(timeline: &Timeline, session: &SessionId) -> Option<Millis> {
    timeline
        .newest_first()
        .filter(|e| &e.session_id == session)
        .find(|e| e.kind == EntryKind::Prompt)
        .map(|e| e.started_at)
}

/// A turn that ended and is worth a nudge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedTurn {
    pub session: SessionId,
    pub title: String,
    pub took_secs: Option<u64>,
}

/// Spots turns that finished since the last look. The first look only learns
/// what already happened, so opening Flowba never announces old turns.
#[derive(Debug, Default)]
pub struct FinishNotifier {
    seen: HashMap<SessionId, Millis>,
    primed: bool,
}

impl FinishNotifier {
    /// Turns that ended since the previous call, not yet opened, and that took
    /// at least `min_secs` (turns of unknown length count as long).
    pub fn observe(
        &mut self,
        cards: &[SessionCard],
        timeline: &Timeline,
        min_secs: u64,
    ) -> Vec<FinishedTurn> {
        let mut out = Vec::new();
        for card in cards {
            let Some(finished_at) = card.finished_at else {
                continue;
            };
            let known = self.seen.insert(card.id.clone(), finished_at);
            if !self.primed || known.is_some_and(|k| k >= finished_at) {
                continue;
            }
            if card.need != Need::FinishedUnseen {
                continue;
            }
            let took_secs = latest_turn_started_at(timeline, &card.id)
                .map(|start| u64::try_from(finished_at - start).unwrap_or(0) / 1000);
            if took_secs.is_none_or(|s| s >= min_secs) {
                out.push(FinishedTurn {
                    session: card.id.clone(),
                    title: card.title.clone(),
                    took_secs,
                });
            }
        }
        self.primed = true;
        out
    }
}

/// What Claude did in a session's latest turn (since its last prompt).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActivitySummary {
    pub files_edited: u32,
    pub commands: u32,
    pub reads: u32,
    pub errors: u32,
}

const EDIT_TOOLS: &[&str] = &["Edit", "MultiEdit", "Write", "NotebookEdit"];

pub fn summarize_latest_turn(timeline: &Timeline, session: &SessionId) -> ActivitySummary {
    let mut summary = ActivitySummary::default();
    let mut edited: Vec<&str> = Vec::new();
    for entry in timeline.newest_first().filter(|e| &e.session_id == session) {
        if entry.kind == EntryKind::Prompt {
            break;
        }
        if entry.status == EntryStatus::Failed {
            summary.errors += entry.count;
        }
        match (entry.kind, entry.tool.as_deref()) {
            (EntryKind::Tool, Some(tool)) if EDIT_TOOLS.contains(&tool) => {
                edited.extend(entry.files.iter().map(String::as_str));
            }
            (EntryKind::Tool, Some("Bash")) => summary.commands += entry.count,
            (EntryKind::Tool, Some("Read")) => summary.reads += entry.count,
            _ => {}
        }
    }
    edited.sort_unstable();
    edited.dedup();
    summary.files_edited = u32::try_from(edited.len()).unwrap_or(u32::MAX);
    summary
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "3 archivos editados · 2 comandos · 1 error"; empty when nothing happened.
pub fn activity_text_es(a: &ActivitySummary) -> String {
    let parts = [
        (a.files_edited, "archivo editado", "archivos editados"),
        (a.commands, "comando", "comandos"),
        (a.reads, "archivo leído", "archivos leídos"),
        (a.errors, "error", "errores"),
    ];
    let shown: Vec<String> = parts
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(*n, one, many))
        .collect();
    shown.join(" · ")
}

/// Lists sessions that run on a worktree under their repository (named after
/// it) and tells which branch each one is on.
pub fn apply_worktrees(cards: &mut [SessionCard], worktrees: &[(SessionId, Worktree)]) {
    for (id, worktree) in worktrees {
        // Spell the folder like the sessions already listed under it.
        let group = cards
            .iter()
            .find(|c| same_folder(&c.cwd, &worktree.repo_root))
            .map_or_else(|| native_path(&worktree.repo_root), |c| c.cwd.clone());
        if let Some(card) = cards.iter_mut().find(|c| &c.id == id) {
            card.project = project_name_from_cwd(&group);
            card.group = group;
            card.branch = Some(worktree.branch.clone());
        }
    }
}

/// Two spellings of one folder (`C:/dev/app` from git, `C:\dev\app` from
/// Claude Code, any case on Windows).
pub fn same_folder(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        let unified = p.replace('\\', "/");
        let trimmed = unified.trim_end_matches('/');
        if cfg!(windows) {
            trimmed.to_lowercase()
        } else {
            trimmed.to_string()
        }
    };
    norm(a) == norm(b)
}

fn native_path(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}
