//! Flowba's own preferences (`preferences.json` in the data directory).
//! Unknown keys are kept as they are, so newer versions can add settings
//! (connections, ...) without older ones erasing them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const PREFERENCES_FILE: &str = "preferences.json";
const CHECK_UPDATES: &str = "check_updates";
const GENERATE_TITLES: &str = "generate_titles";
const NOTIFY_FINISHED: &str = "notify_finished";
const NOTIFY_AFTER_SECS: &str = "notify_after_secs";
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

    /// Let Claude Code write session names (headless `claude -p`); off unless
    /// turned on, because it uses the person's own Claude quota.
    pub fn generate_titles(&self) -> bool {
        self.doc
            .get(GENERATE_TITLES)
            .and_then(Value::as_bool)
            .unwrap_or(false)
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
}
