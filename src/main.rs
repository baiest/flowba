// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod sample;

use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let app = AppWindow::new()?;
    let data = sample::load();

    let all_events: Rc<Vec<TimelineRow>> = Rc::new(data.timeline);
    let timeline = Rc::new(VecModel::from(all_events.as_ref().clone()));
    let attention = Rc::new(VecModel::from(data.attention));

    app.set_sidebar(ModelRc::new(VecModel::from(data.sidebar)));
    app.set_timeline(ModelRc::from(timeline.clone()));
    app.set_attention(ModelRc::from(attention.clone()));
    app.set_total_sessions(sample::total_sessions());
    app.set_count_active(sample::sessions_with_status("active"));
    app.set_count_waiting(sample::sessions_with_status("waiting"));
    app.set_count_error(sample::sessions_with_status("error"));
    app.set_count_done(sample::sessions_with_status("done"));
    app.set_data_note("datos de ejemplo".into());

    // Re-filter the timeline from the current session + category selection.
    let refresh = {
        let app = app.as_weak();
        let timeline = timeline.clone();
        let all_events = all_events.clone();
        move || {
            let Some(app) = app.upgrade() else { return };
            let session_id = app.get_selected_session();
            let filter = Filter::parse(&app.get_filter());
            let filtered = filter_timeline(&all_events, &session_id, filter);
            app.set_timeline_title(timeline_title(&all_events, &session_id).into());
            timeline.set_vec(filtered);
        }
    };

    app.on_select_session({
        let app = app.as_weak();
        let refresh = refresh.clone();
        move |session_id| {
            if let Some(app) = app.upgrade() {
                app.set_selected_session(session_id);
            }
            refresh();
        }
    });

    app.on_set_filter({
        let app = app.as_weak();
        let refresh = refresh.clone();
        move |filter| {
            if let Some(app) = app.upgrade() {
                app.set_filter(filter);
            }
            refresh();
        }
    });

    app.on_toggle_event({
        let timeline = timeline.clone();
        move |index| {
            let index = index as usize;
            if let Some(mut row) = timeline.row_data(index) {
                row.expanded = !row.expanded;
                timeline.set_row_data(index, row);
            }
        }
    });

    app.on_resolve_attention({
        let attention = attention.clone();
        move |id| {
            if let Some(pos) = attention.iter().position(|a| a.id == id) {
                attention.remove(pos);
            }
        }
    });

    app.run()
}

const GLOBAL_TITLE: &str = "Timeline global";

/// Category chips above the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Tools,
    Permissions,
    Errors,
}

impl Filter {
    fn parse(value: &str) -> Self {
        match value {
            "tool" => Self::Tools,
            "permission" => Self::Permissions,
            "error" => Self::Errors,
            _ => Self::All,
        }
    }

    fn matches(self, e: &TimelineRow) -> bool {
        match self {
            Self::All => true,
            Self::Tools => e.kind == "herramienta",
            Self::Permissions => e.kind == "permiso",
            Self::Errors => e.status == "error",
        }
    }
}

/// Events of one session (or all when `session_id` is empty) that match the
/// category filter, keeping their order.
fn filter_timeline(events: &[TimelineRow], session_id: &str, filter: Filter) -> Vec<TimelineRow> {
    events
        .iter()
        .filter(|e| session_id.is_empty() || e.session_id == session_id)
        .filter(|e| filter.matches(e))
        .cloned()
        .collect()
}

fn timeline_title(events: &[TimelineRow], session_id: &str) -> String {
    if session_id.is_empty() {
        return GLOBAL_TITLE.to_string();
    }
    events
        .iter()
        .find(|e| e.session_id == session_id)
        .map(|e| e.session_label.to_string())
        .unwrap_or_else(|| GLOBAL_TITLE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_session_id_shows_whole_timeline() {
        let all = sample::load().timeline;
        let filtered = filter_timeline(&all, "", Filter::All);
        assert_eq!(filtered.len(), all.len());
        assert_eq!(timeline_title(&all, ""), GLOBAL_TITLE);
    }

    #[test]
    fn session_id_keeps_only_that_session_in_order() {
        let all = sample::load().timeline;
        let filtered = filter_timeline(&all, "s-api", Filter::All);
        assert!(!filtered.is_empty());
        assert!(filtered.iter().all(|e| e.session_id == "s-api"));
        let times: Vec<_> = filtered.iter().map(|e| e.time.to_string()).collect();
        let mut sorted = times.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(times, sorted, "newest first must be preserved");
        assert_eq!(
            timeline_title(&all, "s-api"),
            "Loyall · Refactor de campañas push"
        );
    }

    #[test]
    fn unknown_session_yields_empty_timeline_with_global_title() {
        let all = sample::load().timeline;
        assert!(filter_timeline(&all, "nope", Filter::All).is_empty());
        assert_eq!(timeline_title(&all, "nope"), GLOBAL_TITLE);
    }

    #[test]
    fn category_filters_select_matching_events() {
        let all = sample::load().timeline;
        let tools = filter_timeline(&all, "", Filter::Tools);
        assert!(!tools.is_empty() && tools.iter().all(|e| e.kind == "herramienta"));
        let perms = filter_timeline(&all, "", Filter::Permissions);
        assert!(!perms.is_empty() && perms.iter().all(|e| e.kind == "permiso"));
        let errors = filter_timeline(&all, "", Filter::Errors);
        assert!(!errors.is_empty() && errors.iter().all(|e| e.status == "error"));
    }

    #[test]
    fn session_and_category_filters_combine() {
        let all = sample::load().timeline;
        assert!(filter_timeline(&all, "s-api", Filter::Errors).is_empty());
        assert_eq!(filter_timeline(&all, "s-disco", Filter::Errors).len(), 1);
    }

    #[test]
    fn unknown_filter_value_falls_back_to_all() {
        assert_eq!(Filter::parse("whatever"), Filter::All);
        assert_eq!(Filter::parse("tool"), Filter::Tools);
    }
}
