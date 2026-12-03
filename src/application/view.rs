//! Small, toolkit-agnostic presentation helpers used by the GUI.

use crate::domain::{Millis, Session};

/// "ahora", "hace 5 min", "hace 2 h", "hace 3 d".
pub fn relative_time_es(now: Millis, then: Millis) -> String {
    let secs = (now - then).max(0) / 1000;
    let mins = secs / 60;
    let hours = mins / 60;
    if secs < 60 {
        "ahora".to_string()
    } else if mins < 60 {
        format!("hace {mins} min")
    } else if hours < 24 {
        format!("hace {hours} h")
    } else {
        format!("hace {} d", hours / 24)
    }
}

/// `HH:MM:SS` for a Unix-millis instant shifted by a UTC offset in seconds.
pub fn clock_hms(millis: Millis, utc_offset_secs: i32) -> String {
    let secs = millis.div_euclid(1000) + i64::from(utc_offset_secs);
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    pub project: String,
    pub sessions: Vec<Session>,
}

/// Groups sessions by project, keeping the input order (most recent first)
/// for both projects and sessions.
pub fn group_sessions_by_project(sessions: &[Session]) -> Vec<ProjectGroup> {
    let mut groups: Vec<ProjectGroup> = Vec::new();
    for s in sessions {
        match groups.iter_mut().find(|g| g.project == s.project) {
            Some(g) => g.sessions.push(s.clone()),
            None => groups.push(ProjectGroup {
                project: s.project.clone(),
                sessions: vec![s.clone()],
            }),
        }
    }
    groups
}

/// How to update a newest-first list model with minimal churn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPlan {
    /// The old rows are still the tail: insert this many rows at the top,
    /// then update the remaining rows in place.
    Prepend(usize),
    /// Anything else (filter change, removals): replace everything.
    Replace,
}

pub fn sync_plan(old_keys: &[String], new_keys: &[String]) -> SyncPlan {
    if new_keys.len() >= old_keys.len() && new_keys[new_keys.len() - old_keys.len()..] == *old_keys
    {
        SyncPlan::Prepend(new_keys.len() - old_keys.len())
    } else {
        SyncPlan::Replace
    }
}
