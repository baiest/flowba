//! Timeline projection: turns the stream of stored events into the entries the
//! user reads. Pure and incremental (`apply` one event at a time), so the UI
//! only renders and tests can pin down every grouping rule.
//!
//! Rules:
//! * `PreToolUse` + `PostToolUse`/`PostToolUseFailure` with the same
//!   `tool_use_id` are one entry (running → done / failed).
//! * Consecutive reads, searches or edits of the same session collapse into
//!   one entry ("Leyó 3 archivos"), even if other sessions interleave.
//! * Permission requests and "waiting for input" notices stay `Waiting` until
//!   that session does something else.
//! * Tools that only state intent (TodoWrite, ExitPlanMode) are `Intention`
//!   entries with `Origin::Declared`. No progress percentages are invented.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::plan::{Plan, is_plan_tool};
use super::pull_requests::pr_urls;
use crate::domain::{Event, EventKind, Millis, Origin, SessionId};

const TITLE_MAX_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    Session,
    Prompt,
    Tool,
    Intention,
    Permission,
    Notice,
    Turn,
    Other,
}

impl EntryKind {
    /// Spanish tag shown on the card.
    pub fn label(self) -> &'static str {
        match self {
            Self::Session => "sesión",
            Self::Prompt => "prompt",
            Self::Tool => "herramienta",
            Self::Intention => "intención",
            Self::Permission => "permiso",
            Self::Notice => "aviso",
            Self::Turn => "turno",
            Self::Other => "otro",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryStatus {
    Running,
    Done,
    Failed,
    Waiting,
}

impl EntryStatus {
    /// Status key understood by the UI theme.
    pub fn as_ui(self) -> &'static str {
        match self {
            Self::Running => "active",
            Self::Done => "done",
            Self::Failed => "error",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    /// Stable identity across updates (key of the first event).
    pub key: String,
    pub session_id: SessionId,
    pub started_at: Millis,
    pub updated_at: Millis,
    pub kind: EntryKind,
    pub status: EntryStatus,
    pub origin: Origin,
    pub description: String,
    pub tool: Option<String>,
    pub command: Option<String>,
    pub files: Vec<String>,
    pub result: Option<String>,
    /// How many tool calls this entry stands for.
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Read,
    Search,
    Edit,
}

fn family(tool: &str) -> Option<Family> {
    match tool {
        "Read" => Some(Family::Read),
        "Grep" | "Glob" => Some(Family::Search),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Some(Family::Edit),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct Timeline {
    entries: Vec<TimelineEntry>,
    by_tool_use: HashMap<(SessionId, String), usize>,
    /// Unfinished tool calls per entry.
    pending: HashMap<usize, u32>,
    family_of: HashMap<usize, Family>,
    last_of_session: HashMap<SessionId, usize>,
    waiting: HashMap<SessionId, Vec<usize>>,
    titles: HashMap<SessionId, String>,
    /// Each session's step list (see [`super::plan`]).
    plans: HashMap<SessionId, Plan>,
    /// Plan tool calls already applied, by session: the hook and the
    /// stream of a session Flowba runs both report them.
    plan_calls: HashMap<SessionId, HashSet<String>>,
    /// Pull request links each session's tools printed or Claude wrote,
    /// oldest first.
    pr_links: HashMap<SessionId, Vec<String>>,
}

/// Pull request links kept per session.
const PR_LINKS_KEPT: usize = 10;

impl Timeline {
    /// Oldest first.
    pub fn entries(&self) -> &[TimelineEntry] {
        &self.entries
    }

    pub fn newest_first(&self) -> impl Iterator<Item = &TimelineEntry> {
        self.entries.iter().rev()
    }

    /// The session's step list, if Claude keeps one.
    pub fn plan(&self, id: &SessionId) -> Option<&Plan> {
        self.plans.get(id).filter(|p| !p.steps.is_empty())
    }

    /// Pull request links the session's tools printed or Claude wrote,
    /// oldest first.
    pub fn pr_links(&self, id: &SessionId) -> &[String] {
        self.pr_links.get(id).map_or(&[], Vec::as_slice)
    }

    /// Short title for a session: the start of its first prompt.
    pub fn session_title(&self, id: &SessionId) -> Option<&str> {
        self.titles.get(id).map(String::as_str)
    }

    /// Drops everything about one session (after it was deleted) and
    /// re-indexes the rest; returns whether anything was removed.
    pub fn forget(&mut self, session: &SessionId) -> bool {
        let mut next = 0;
        let new_index: Vec<Option<usize>> = self
            .entries
            .iter()
            .map(|e| {
                (&e.session_id != session).then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
        let had_title = self.titles.remove(session).is_some();
        self.plans.remove(session);
        self.plan_calls.remove(session);
        self.pr_links.remove(session);
        if next == self.entries.len() && !had_title {
            return false;
        }
        let moved = |i: usize| new_index.get(i).copied().flatten();

        self.entries.retain(|e| &e.session_id != session);
        self.by_tool_use = std::mem::take(&mut self.by_tool_use)
            .into_iter()
            .filter_map(|(k, i)| moved(i).map(|n| (k, n)))
            .collect();
        self.pending = std::mem::take(&mut self.pending)
            .into_iter()
            .filter_map(|(i, v)| moved(i).map(|n| (n, v)))
            .collect();
        self.family_of = std::mem::take(&mut self.family_of)
            .into_iter()
            .filter_map(|(i, v)| moved(i).map(|n| (n, v)))
            .collect();
        self.last_of_session.remove(session);
        self.last_of_session = std::mem::take(&mut self.last_of_session)
            .into_iter()
            .filter_map(|(s, i)| moved(i).map(|n| (s, n)))
            .collect();
        self.waiting.remove(session);
        for list in self.waiting.values_mut() {
            *list = list.iter().filter_map(|&i| moved(i)).collect();
        }
        true
    }

    /// Applies one event; returns whether anything visible changed.
    pub fn apply(&mut self, event: &Event) -> bool {
        let d = &event.data;
        let plan_changed = self.track_plan(event);
        if matches!(d.kind, EventKind::ToolFinished | EventKind::TurnStopped) {
            let found = pr_urls(&d.raw_json);
            if !found.is_empty() {
                let links = self.pr_links.entry(d.session_id.clone()).or_default();
                for url in found {
                    links.retain(|l| *l != url);
                    links.push(url);
                }
                let extra = links.len().saturating_sub(PR_LINKS_KEPT);
                links.drain(..extra);
            }
        }
        let at = d.occurred_at;
        let changed = match &d.kind {
            EventKind::PermissionRequested => {
                let idx = self.push(event, EntryKind::Permission, EntryStatus::Waiting);
                self.waiting
                    .entry(d.session_id.clone())
                    .or_default()
                    .push(idx);
                true
            }
            EventKind::Notification => {
                let subtype = d.subtype.as_deref();
                if subtype == Some("permission_prompt")
                    && self.has_waiting(&d.session_id, EntryKind::Permission)
                {
                    return false; // same request, already on screen
                }
                let waits = matches!(
                    subtype,
                    Some("permission_prompt" | "idle_prompt" | "elicitation_dialog")
                );
                let status = if waits {
                    EntryStatus::Waiting
                } else {
                    EntryStatus::Done
                };
                let idx = self.push(event, EntryKind::Notice, status);
                if waits {
                    self.waiting
                        .entry(d.session_id.clone())
                        .or_default()
                        .push(idx);
                }
                true
            }
            kind => {
                // Anything else means the session moved on.
                self.resolve_waiting(&d.session_id, at);
                match kind {
                    EventKind::ToolStarted => self.tool_started(event),
                    EventKind::ToolFinished => self.tool_finished(event, false),
                    EventKind::ToolFailed => self.tool_finished(event, true),
                    EventKind::PromptSubmitted => {
                        self.remember_title(event);
                        self.push(event, EntryKind::Prompt, EntryStatus::Done);
                    }
                    EventKind::SessionStarted | EventKind::SessionEnded => {
                        self.push(event, EntryKind::Session, EntryStatus::Done);
                    }
                    EventKind::TurnStopped => {
                        self.push(event, EntryKind::Turn, EntryStatus::Done);
                    }
                    _ => {
                        self.push(event, EntryKind::Other, EntryStatus::Done);
                    }
                }
                true
            }
        };
        changed || plan_changed
    }

    /// A finished call of a step-list tool updates the session's plan.
    fn track_plan(&mut self, event: &Event) -> bool {
        let d = &event.data;
        // A new request after a finished plan starts from a clean slate.
        if d.kind == EventKind::PromptSubmitted {
            return self.new_request(&d.session_id);
        }
        if d.kind == EventKind::TurnStopped {
            return self
                .plans
                .get_mut(&d.session_id)
                .is_some_and(Plan::turn_ended);
        }
        if d.kind != EventKind::ToolFinished {
            return false;
        }
        let Some(tool) = d.tool_name.as_deref().filter(|t| is_plan_tool(t)) else {
            return false;
        };
        let Ok(raw) = serde_json::from_str::<Value>(&d.raw_json) else {
            return false;
        };
        let input = raw.get("tool_input").cloned().unwrap_or(Value::Null);
        self.apply_plan_call(
            &d.session_id,
            d.tool_use_id.as_deref(),
            tool,
            &input,
            raw.get("tool_response"),
        )
    }

    /// The session got a new request: a finished plan is cleared, so the
    /// next one starts from a clean slate. Returns whether it was.
    pub fn new_request(&mut self, session: &SessionId) -> bool {
        let finished = self
            .plans
            .get(session)
            .is_some_and(|p| p.done() == p.steps.len());
        finished && self.plans.remove(session).is_some()
    }

    /// Applies one finished call of a step-list tool, however it was
    /// reported (hook or the stream of a session Flowba runs). `call` is the
    /// tool call id: a call already applied is skipped. Returns whether the
    /// plan changed.
    pub fn apply_plan_call(
        &mut self,
        session: &SessionId,
        call: Option<&str>,
        tool: &str,
        input: &Value,
        response: Option<&Value>,
    ) -> bool {
        if let Some(call) = call
            && !self
                .plan_calls
                .entry(session.clone())
                .or_default()
                .insert(call.to_string())
        {
            return false;
        }
        self.plans
            .entry(session.clone())
            .or_default()
            .apply(tool, input, response)
    }

    fn push(&mut self, event: &Event, kind: EntryKind, status: EntryStatus) -> usize {
        let d = &event.data;
        let idx = self.entries.len();
        self.entries.push(TimelineEntry {
            key: format!("e{}", event.id.0),
            session_id: d.session_id.clone(),
            started_at: d.occurred_at,
            updated_at: d.occurred_at,
            kind,
            status,
            origin: d.origin,
            description: d.summary.clone(),
            tool: d.tool_name.clone(),
            command: d.command.clone(),
            files: d.files.clone(),
            result: d.result.clone(),
            count: 1,
        });
        self.last_of_session.insert(d.session_id.clone(), idx);
        if let Some(id) = &d.tool_use_id {
            self.by_tool_use
                .insert((d.session_id.clone(), id.clone()), idx);
        }
        idx
    }

    fn tool_started(&mut self, event: &Event) {
        let d = &event.data;
        if d.origin == Origin::Declared {
            self.push(event, EntryKind::Intention, EntryStatus::Done);
            return;
        }
        let fam = d.tool_name.as_deref().and_then(family);
        if let (Some(fam), Some(&last)) = (fam, self.last_of_session.get(&d.session_id))
            && self.family_of.get(&last) == Some(&fam)
            && self.entries[last].status != EntryStatus::Failed
        {
            self.merge_into(last, fam, event);
            return;
        }
        let idx = self.push(event, EntryKind::Tool, EntryStatus::Running);
        self.pending.insert(idx, 1);
        if let Some(fam) = fam {
            self.family_of.insert(idx, fam);
        }
    }

    fn merge_into(&mut self, idx: usize, fam: Family, event: &Event) {
        let d = &event.data;
        let entry = &mut self.entries[idx];
        entry.count += 1;
        entry.status = EntryStatus::Running;
        entry.updated_at = d.occurred_at;
        for file in &d.files {
            if !entry.files.contains(file) {
                entry.files.push(file.clone());
            }
        }
        let n = entry.files.len();
        match fam {
            Family::Read if n > 1 => entry.description = format!("Leyó {n} archivos"),
            Family::Edit if n > 1 => entry.description = format!("Editó {n} archivos"),
            Family::Search => entry.description = format!("{} búsquedas", entry.count),
            _ => {}
        }
        *self.pending.entry(idx).or_insert(0) += 1;
        if let Some(id) = &d.tool_use_id {
            self.by_tool_use
                .insert((d.session_id.clone(), id.clone()), idx);
        }
    }

    fn tool_finished(&mut self, event: &Event, failed: bool) {
        let d = &event.data;
        let found = d
            .tool_use_id
            .as_ref()
            .and_then(|id| self.by_tool_use.get(&(d.session_id.clone(), id.clone())))
            .copied();

        let Some(idx) = found else {
            // Missed the PreToolUse (e.g. Flowba started mid-session).
            let (kind, status) = if d.origin == Origin::Declared {
                (EntryKind::Intention, EntryStatus::Done)
            } else if failed {
                (EntryKind::Tool, EntryStatus::Failed)
            } else {
                (EntryKind::Tool, EntryStatus::Done)
            };
            let idx = self.push(event, kind, status);
            if let Some(fam) = d.tool_name.as_deref().and_then(family) {
                self.family_of.insert(idx, fam);
            }
            return;
        };

        let entry = &mut self.entries[idx];
        entry.updated_at = d.occurred_at;
        if entry.kind == EntryKind::Intention {
            return;
        }
        if d.result.is_some() {
            entry.result = d.result.clone();
        }
        let left = self.pending.entry(idx).or_insert(1);
        *left = left.saturating_sub(1);
        if failed {
            entry.status = EntryStatus::Failed;
        } else if *left == 0 && entry.status != EntryStatus::Failed {
            entry.status = EntryStatus::Done;
        }
    }

    fn has_waiting(&self, session: &SessionId, kind: EntryKind) -> bool {
        self.waiting
            .get(session)
            .is_some_and(|list| list.iter().any(|&i| self.entries[i].kind == kind))
    }

    fn resolve_waiting(&mut self, session: &SessionId, at: Millis) {
        for idx in self.waiting.remove(session).unwrap_or_default() {
            let entry = &mut self.entries[idx];
            if entry.status == EntryStatus::Waiting {
                entry.status = EntryStatus::Done;
                entry.updated_at = at;
            }
        }
    }

    fn remember_title(&mut self, event: &Event) {
        let d = &event.data;
        if self.titles.contains_key(&d.session_id) {
            return;
        }
        let text = d
            .summary
            .strip_prefix("Prompt: ")
            .unwrap_or(&d.summary)
            .trim();
        if text.is_empty() {
            return;
        }
        let title = match text.char_indices().nth(TITLE_MAX_CHARS) {
            Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
            None => text.to_string(),
        };
        self.titles.insert(d.session_id.clone(), title);
    }
}
