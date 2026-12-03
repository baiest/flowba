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
    app.set_active_sessions(sample::active_sessions());
    app.set_data_note("Datos de ejemplo (fase 1)".into());

    app.on_select_session({
        let app = app.as_weak();
        let timeline = timeline.clone();
        let all_events = all_events.clone();
        move |session_id| {
            let filtered = filter_timeline(&all_events, &session_id);
            let title = timeline_title(&filtered, &session_id);
            timeline.set_vec(filtered);
            if let Some(app) = app.upgrade() {
                app.set_selected_session(session_id);
                app.set_timeline_title(title.into());
            }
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

/// Events of one session, or all events when `session_id` is empty.
fn filter_timeline(events: &[TimelineRow], session_id: &str) -> Vec<TimelineRow> {
    events
        .iter()
        .filter(|e| session_id.is_empty() || e.session_id == session_id)
        .cloned()
        .collect()
}

fn timeline_title(filtered: &[TimelineRow], session_id: &str) -> String {
    match filtered.first() {
        Some(e) if !session_id.is_empty() => e.session_label.to_string(),
        _ => GLOBAL_TITLE.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_session_id_shows_whole_timeline() {
        let all = sample::load().timeline;
        let filtered = filter_timeline(&all, "");
        assert_eq!(filtered.len(), all.len());
        assert_eq!(timeline_title(&filtered, ""), GLOBAL_TITLE);
    }

    #[test]
    fn session_id_keeps_only_that_session_in_order() {
        let all = sample::load().timeline;
        let filtered = filter_timeline(&all, "s-api");
        assert!(!filtered.is_empty());
        assert!(filtered.iter().all(|e| e.session_id == "s-api"));
        let times: Vec<_> = filtered.iter().map(|e| e.time.to_string()).collect();
        let mut sorted = times.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(times, sorted, "newest first must be preserved");
        assert_eq!(
            timeline_title(&filtered, "s-api"),
            "Loyall · Refactor de campañas push"
        );
    }

    #[test]
    fn unknown_session_yields_empty_timeline_with_global_title() {
        let all = sample::load().timeline;
        let filtered = filter_timeline(&all, "nope");
        assert!(filtered.is_empty());
        assert_eq!(timeline_title(&filtered, "nope"), GLOBAL_TITLE);
    }
}
