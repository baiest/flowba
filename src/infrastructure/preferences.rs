//! Flowba's own preferences (`preferences.json` in the data directory).
//! Unknown keys are kept as they are, so newer versions can add settings
//! (connections, ...) without older ones erasing them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const PREFERENCES_FILE: &str = "preferences.json";
const CHECK_UPDATES: &str = "check_updates";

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

    pub fn set_check_updates(&mut self, on: bool) {
        self.doc.insert(CHECK_UPDATES.into(), Value::Bool(on));
    }
}
