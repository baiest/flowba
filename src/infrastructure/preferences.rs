//! Flowba's own preferences (`preferences.json` in the data directory).
//! Unknown keys are kept as they are, so newer versions can add settings
//! (connections, ...) without older ones erasing them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::domain::SessionOptions;

pub const PREFERENCES_FILE: &str = "preferences.json";
const CHECK_UPDATES: &str = "check_updates";
const GENERATE_TITLES: &str = "generate_titles";
const NOTIFY_FINISHED: &str = "notify_finished";
const NOTIFY_AFTER_SECS: &str = "notify_after_secs";
const SESSION_DEFAULTS: &str = "session_defaults";
const ISOLATE_SESSIONS: &str = "isolate_sessions";
/// A turn shorter than this does not nag.
pub const DEFAULT_NOTIFY_AFTER_SECS: u64 = 30;

#[derive(Debug, Clone)]
pub struct Preferences {
    path: PathBuf,
    doc: Map<String, Value>,
}

impl Preferences {
    /// Missing or unreadable file: defaults.
    pub fn load(path: &Path) -> Self {
        let doc = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| {
                serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()
            })
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            doc,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&self.doc).map_err(|e| e.to_string())?;
        std::fs::write(&self.path, text).map_err(|e| e.to_string())
    }

    /// Look for new versions on GitHub; on unless turned off.
    pub fn check_updates(&self) -> bool {
        self.doc
            .get(CHECK_UPDATES)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    /// Let Claude Code write session names (headless `claude -p`, small
    /// model); on unless turned off: a cut first prompt does not say what a
    /// session is about.
    pub fn generate_titles(&self) -> bool {
        self.doc
            .get(GENERATE_TITLES)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_generate_titles(&mut self, on: bool) {
        self.doc.insert(GENERATE_TITLES.into(), Value::Bool(on));
    }

    /// Nudge when a turn finishes while Flowba is in the background; on
    /// unless turned off.
    pub fn notify_finished(&self) -> bool {
        self.doc
            .get(NOTIFY_FINISHED)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_notify_finished(&mut self, on: bool) {
        self.doc.insert(NOTIFY_FINISHED.into(), Value::Bool(on));
    }

    /// Shortest turn, in seconds, that is worth a nudge (set by hand in the
    /// file).
    pub fn notify_after_secs(&self) -> u64 {
        self.doc
            .get(NOTIFY_AFTER_SECS)
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_NOTIFY_AFTER_SECS)
    }

    pub fn set_check_updates(&mut self, on: bool) {
        self.doc.insert(CHECK_UPDATES.into(), Value::Bool(on));
    }

    /// New sessions in a git repository get their own worktree and branch;
    /// on unless turned off.
    pub fn isolate_sessions(&self) -> bool {
        self.doc
            .get(ISOLATE_SESSIONS)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_isolate_sessions(&mut self, on: bool) {
        self.doc.insert(ISOLATE_SESSIONS.into(), Value::Bool(on));
    }

    /// Model, effort and mode for new sessions: the last ones the person
    /// picked (Claude Code's defaults until then).
    pub fn session_defaults(&self) -> SessionOptions {
        let saved = self.doc.get(SESSION_DEFAULTS);
        let field = |key: &str| {
            saved
                .and_then(|v| v.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let defaults = SessionOptions::default();
        SessionOptions {
            model: field("model").unwrap_or(defaults.model),
            effort: field("effort").unwrap_or(defaults.effort),
            mode: field("mode").unwrap_or(defaults.mode),
        }
        .sanitized()
    }

    pub fn set_session_defaults(&mut self, options: &SessionOptions) {
        self.doc.insert(
            SESSION_DEFAULTS.into(),
            json!({"model": options.model, "effort": options.effort, "mode": options.mode}),
        );
    }
}
