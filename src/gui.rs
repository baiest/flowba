//! Translates application projections (timeline, sessions, attention) into
//! Slint rows, and applies new rows to list models with minimal churn so
//! cards keep their state and only new ones animate in. Reads no store.

use std::collections::{HashMap, HashSet};

use flowba::application::timeline::{EntryKind, EntryStatus, Timeline, TimelineEntry};
use flowba::application::view::{
    SyncPlan, clock_hms, group_sessions_by_project, relative_time_es, sync_plan,
};
use flowba::domain::{AttentionItem, AttentionKind, Millis, Session, SessionId, SessionStatus};
use slint::{Model, VecModel};

use crate::{AttentionRow, SidebarRow, TimelineRow};

pub const GLOBAL_TITLE: &str = "Timeline global";
const SHORT_ID_CHARS: usize = 8;

/// Category chips above the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Tools,
    Permissions,
    Errors,
}

impl Filter {
    pub fn parse(value: &str) -> Self {
        match value {
            "tool" => Self::Tools,
            "permission" => Self::Permissions,
            "error" => Self::Errors,
            _ => Self::All,
        }
    }

    pub fn matches(self, e: &TimelineEntry) -> bool {
        match self {
            Self::All => true,
            Self::Tools => e.kind == EntryKind::Tool,
            Self::Permissions => e.kind == EntryKind::Permission,
            Self::Errors => e.status == EntryStatus::Failed,
        }
    }
}

fn short_id(id: &SessionId) -> String {
    id.as_str().chars().take(SHORT_ID_CHARS).collect()
}

/// Session title: its first prompt, or a short id before there is one.
pub fn session_title(timeline: &Timeline, id: &SessionId) -> String {
    timeline
        .session_title(id)
        .map(str::to_string)
        .unwrap_or_else(|| format!("sesión {}", short_id(id)))
}

/// "project · title" for every known session.
pub fn session_labels(sessions: &[Session], timeline: &Timeline) -> HashMap<SessionId, String> {
    sessions
        .iter()
        .map(|s| {
            let label = format!("{} · {}", s.project, session_title(timeline, &s.id));
            (s.id.clone(), label)
        })
        .collect()
}

fn label_of(labels: &HashMap<SessionId, String>, timeline: &Timeline, id: &SessionId) -> String {
    labels
        .get(id)
        .cloned()
        .unwrap_or_else(|| session_title(timeline, id))
}

pub fn timeline_title(labels: &HashMap<SessionId, String>, selected: &str) -> String {
    if selected.is_empty() {
        return GLOBAL_TITLE.to_string();
    }
    labels
        .iter()
        .find(|(id, _)| id.as_str() == selected)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| GLOBAL_TITLE.to_string())
}

/// Newest-first rows of one session (all when `selected` is empty) that
/// pass the category filter.
pub fn timeline_rows(
    timeline: &Timeline,
    labels: &HashMap<SessionId, String>,
    selected: &str,
    filter: Filter,
    expanded: &HashSet<String>,
    utc_offset_secs: i32,
) -> Vec<TimelineRow> {
    timeline
        .newest_first()
        .filter(|e| selected.is_empty() || e.session_id.as_str() == selected)
        .filter(|e| filter.matches(e))
        .map(|e| TimelineRow {
            key: e.key.as_str().into(),
            session_id: e.session_id.as_str().into(),
            session_label: label_of(labels, timeline, &e.session_id).into(),
            time: clock_hms(e.started_at, utc_offset_secs).into(),
            description: e.description.as_str().into(),
            kind: e.kind.label().into(),
            status: e.status.as_ui().into(),
            origin: e.origin.as_str().into(),
            tool: e.tool.clone().unwrap_or_default().into(),
            command: e.command.clone().unwrap_or_default().into(),
            files: e.files.join("\n").into(),
            result: e.result.clone().unwrap_or_default().into(),
            grouped: i32::try_from(e.count).unwrap_or(i32::MAX),
            expanded: expanded.contains(&e.key),
        })
        .collect()
}

/// Unattended items per session.
pub fn pending_by_session(items: &[AttentionItem]) -> HashMap<SessionId, i32> {
    let mut counts = HashMap::new();
    for a in items {
        *counts.entry(a.session_id.clone()).or_insert(0) += 1;
    }
    counts
}

/// Project headers, each followed by its sessions (most recent first).
pub fn sidebar_rows(
    sessions: &[Session],
    timeline: &Timeline,
    pending: &HashMap<SessionId, i32>,
    now: Millis,
) -> Vec<SidebarRow> {
    let mut latest: HashMap<&SessionId, &str> = HashMap::new();
    for e in timeline.newest_first() {
        latest.entry(&e.session_id).or_insert(&e.description);
    }

    let mut rows = Vec::new();
    for group in group_sessions_by_project(sessions) {
        rows.push(SidebarRow {
            is_header: true,
            label: group.project.as_str().into(),
            ..Default::default()
        });
        for s in &group.sessions {
            let detail = latest.get(&s.id).copied().unwrap_or(s.cwd.as_str());
            rows.push(SidebarRow {
                is_header: false,
                label: session_title(timeline, &s.id).into(),
                detail: detail.into(),
                ago: relative_time_es(now, s.last_event_at).into(),
                status: s.status.as_str().into(),
                session_id: s.id.as_str().into(),
                pending: pending.get(&s.id).copied().unwrap_or(0),
            });
        }
    }
    rows
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StatusCounts {
    pub active: i32,
    pub waiting: i32,
    pub error: i32,
    pub done: i32,
}

pub fn status_counts(sessions: &[Session]) -> StatusCounts {
    let mut c = StatusCounts::default();
    for s in sessions {
        match s.status {
            SessionStatus::Active => c.active += 1,
            SessionStatus::Waiting => c.waiting += 1,
            SessionStatus::Error => c.error += 1,
            SessionStatus::Done => c.done += 1,
        }
    }
    c
}

fn attention_label(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::Permission => "permiso",
        AttentionKind::Input => "entrada",
        AttentionKind::Blocked => "bloqueo",
    }
}

pub fn attention_rows(
    items: &[AttentionItem],
    labels: &HashMap<SessionId, String>,
    timeline: &Timeline,
    utc_offset_secs: i32,
) -> Vec<AttentionRow> {
    items
        .iter()
        .filter_map(|a| {
            Some(AttentionRow {
                id: i32::try_from(a.id.0).ok()?,
                session_id: a.session_id.as_str().into(),
                session_label: label_of(labels, timeline, &a.session_id).into(),
                time: clock_hms(a.created_at, utc_offset_secs).into(),
                kind: attention_label(a.kind).into(),
                message: a.message.as_str().into(),
            })
        })
        .collect()
}

// ---------- Model sync ----------

/// Newest-first timeline: prepend what is new, patch what changed, and only
/// rebuild when the list was reshaped (filter or session change).
pub fn sync_timeline(model: &VecModel<TimelineRow>, rows: Vec<TimelineRow>) {
    let old: Vec<String> = model.iter().map(|r| r.key.to_string()).collect();
    let new: Vec<String> = rows.iter().map(|r| r.key.to_string()).collect();
    match sync_plan(&old, &new) {
        SyncPlan::Prepend(n) => {
            for (i, row) in rows.iter().take(n).enumerate() {
                model.insert(i, row.clone());
            }
            patch(model, &rows, n);
        }
        SyncPlan::Replace => model.set_vec(rows),
    }
}

/// Same length: update rows in place; otherwise replace.
pub fn sync_in_place<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() == rows.len() {
        patch(model, &rows, 0);
    } else {
        model.set_vec(rows);
    }
}

/// Attention inbox: removes resolved items and inserts new ones without
/// touching the cards that stay (so they don't fade in again).
pub fn sync_attention(model: &VecModel<AttentionRow>, rows: Vec<AttentionRow>) {
    let keep: HashSet<i32> = rows.iter().map(|r| r.id).collect();
    for i in (0..model.row_count()).rev() {
        if model.row_data(i).is_some_and(|r| !keep.contains(&r.id)) {
            model.remove(i);
        }
    }
    for (i, row) in rows.iter().enumerate() {
        match model.row_data(i) {
            Some(current) if current.id == row.id => {
                if current != *row {
                    model.set_row_data(i, row.clone());
                }
            }
            _ => model.insert(i, row.clone()),
        }
    }
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
}

fn patch<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: &[T], from: usize) {
    for (i, row) in rows.iter().enumerate().skip(from) {
        if model.row_data(i).as_ref() != Some(row) {
            model.set_row_data(i, row.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowba::domain::{AttentionId, Event, EventId, EventKind, NewEvent, Origin, SessionStatus};

    const T0: Millis = 1_780_000_000_000;

    fn event(id: i64, session: &str, kind: EventKind, tool: Option<&str>) -> Event {
        Event {
            id: EventId(id),
            data: NewEvent {
                session_id: SessionId::new(session).unwrap(),
                cwd: format!(r"C:\dev\{session}"),
                occurred_at: T0 + id * 1000,
                hook_event: String::new(),
                kind,
                subtype: None,
                tool_name: tool.map(str::to_string),
                tool_use_id: Some(format!("tu{id}")),
                summary: format!("evento {id}"),
                command: None,
                files: vec![],
                result: None,
                origin: Origin::Observed,
                raw_json: "{}".into(),
                dedupe_key: format!("k{id}"),
            },
        }
    }

    fn session(id: &str, project: &str, status: SessionStatus, last: Millis) -> Session {
        Session {
            id: SessionId::new(id).unwrap(),
            cwd: format!(r"C:\dev\{project}"),
            project: project.into(),
            status,
            started_at: T0,
            last_event_at: last,
            ended_at: None,
        }
    }

    fn sample_timeline() -> Timeline {
        let mut t = Timeline::default();
        t.apply(&event(1, "s-api", EventKind::SessionStarted, None));
        let mut prompt = event(2, "s-api", EventKind::PromptSubmitted, None);
        prompt.data.summary = "Prompt: arregla los tests".into();
        t.apply(&prompt);
        t.apply(&event(3, "s-api", EventKind::ToolStarted, Some("Bash")));
        t.apply(&event(
            4,
            "s-web",
            EventKind::PermissionRequested,
            Some("Bash"),
        ));
        t.apply(&event(5, "s-web", EventKind::ToolFailed, Some("Edit")));
        t
    }

    fn sessions() -> Vec<Session> {
        vec![
            session("s-web", "web", SessionStatus::Error, T0 + 5000),
            session("s-api", "api", SessionStatus::Active, T0 + 3000),
        ]
    }

    #[test]
    fn rows_are_newest_first_and_filterable() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let all = timeline_rows(&t, &labels, "", Filter::All, &HashSet::new(), 0);
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].key, "e5");
        assert_eq!(all[4].key, "e1");

        let api = timeline_rows(&t, &labels, "s-api", Filter::All, &HashSet::new(), 0);
        assert!(api.iter().all(|r| r.session_id == "s-api"));
        assert_eq!(api[0].session_label, "api · arregla los tests");

        let tools = timeline_rows(&t, &labels, "", Filter::Tools, &HashSet::new(), 0);
        assert!(tools.iter().all(|r| r.kind == "herramienta"));
        let perms = timeline_rows(&t, &labels, "", Filter::Permissions, &HashSet::new(), 0);
        assert_eq!(perms.len(), 1);
        let errors = timeline_rows(&t, &labels, "", Filter::Errors, &HashSet::new(), 0);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].status, "error");
    }

    #[test]
    fn expanded_keys_survive_rebuilds() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let expanded: HashSet<String> = ["e3".to_string()].into();
        let rows = timeline_rows(&t, &labels, "", Filter::All, &expanded, 0);
        assert!(rows.iter().find(|r| r.key == "e3").unwrap().expanded);
        assert!(!rows.iter().find(|r| r.key == "e1").unwrap().expanded);
    }

    #[test]
    fn titles_fall_back_to_short_session_id() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        assert_eq!(timeline_title(&labels, ""), GLOBAL_TITLE);
        assert_eq!(timeline_title(&labels, "nope"), GLOBAL_TITLE);
        assert_eq!(timeline_title(&labels, "s-web"), "web · sesión s-web");
    }

    #[test]
    fn sidebar_groups_sessions_under_project_headers() {
        let t = sample_timeline();
        let pending: HashMap<SessionId, i32> = [(SessionId::new("s-web").unwrap(), 2)].into();
        let rows = sidebar_rows(&sessions(), &t, &pending, T0 + 120_000);
        let shape: Vec<(bool, &str)> = rows
            .iter()
            .map(|r| (r.is_header, r.label.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (true, "web"),
                (false, "sesión s-web"),
                (true, "api"),
                (false, "arregla los tests"),
            ]
        );
        assert_eq!(rows[1].ago, "hace 1 min");
        assert_eq!(rows[1].status, "error");
        assert_eq!(rows[1].pending, 2);
        assert_eq!(rows[3].pending, 0);
        assert_eq!(rows[3].detail, "evento 3", "latest activity of the session");
    }

    #[test]
    fn counts_and_attention_rows() {
        let c = status_counts(&sessions());
        assert_eq!((c.active, c.waiting, c.error, c.done), (1, 0, 1, 0));

        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let items = [AttentionItem {
            id: AttentionId(7),
            session_id: SessionId::new("s-web").unwrap(),
            event_id: EventId(4),
            kind: AttentionKind::Permission,
            message: "Claude necesita permiso".into(),
            created_at: T0,
            resolved_at: None,
        }];
        let rows = attention_rows(&items, &labels, &t, 0);
        assert_eq!(rows[0].id, 7);
        assert_eq!(rows[0].kind, "permiso");
        assert_eq!(rows[0].session_id, "s-web");
        assert_eq!(rows[0].session_label, "web · sesión s-web");

        let mut two = items.to_vec();
        two.push(AttentionItem {
            id: AttentionId(8),
            ..items[0].clone()
        });
        let counts = pending_by_session(&two);
        assert_eq!(counts[&SessionId::new("s-web").unwrap()], 2);
    }

    fn keys(model: &VecModel<TimelineRow>) -> Vec<String> {
        model.iter().map(|r| r.key.to_string()).collect()
    }

    fn row(key: &str, status: &str) -> TimelineRow {
        TimelineRow {
            key: key.into(),
            status: status.into(),
            ..Default::default()
        }
    }

    #[test]
    fn timeline_sync_prepends_and_patches() {
        let model = VecModel::from(vec![row("b", "active"), row("a", "done")]);
        sync_timeline(
            &model,
            vec![row("c", "active"), row("b", "done"), row("a", "done")],
        );
        assert_eq!(keys(&model), ["c", "b", "a"]);
        assert_eq!(model.row_data(1).unwrap().status, "done");

        sync_timeline(&model, vec![row("a", "done")]);
        assert_eq!(keys(&model), ["a"]);
    }

    fn att(id: i32) -> AttentionRow {
        AttentionRow {
            id,
            ..Default::default()
        }
    }

    #[test]
    fn attention_sync_keeps_order_without_duplicates() {
        let model = VecModel::from(vec![att(1), att(2), att(3)]);
        sync_attention(&model, vec![att(1), att(3), att(4)]);
        let ids: Vec<i32> = model.iter().map(|r| r.id).collect();
        assert_eq!(ids, [1, 3, 4]);

        sync_attention(&model, vec![att(4), att(1)]);
        let ids: Vec<i32> = model.iter().map(|r| r.id).collect();
        assert_eq!(ids, [4, 1]);
    }
}
