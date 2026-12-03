//! Registers Flowba's hook in Claude Code's `settings.json` without touching
//! anything else: existing hooks, other keys and key order are preserved,
//! the file is backed up before every write, and uninstall removes exactly
//! what install added.

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::domain::Millis;

/// Claude Code hook events Flowba listens to.
pub const HOOK_EVENTS: [&str; 9] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Notification",
    "Stop",
];

/// Seconds Claude Code waits for the hook before giving up on it.
pub const HOOK_TIMEOUT_SECS: u64 = 10;

/// Every command Flowba registers contains this executable name.
const MARKER: &str = "flowba-hook";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    Io(String),
    InvalidJson(String),
    UnexpectedShape(String),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O: {e}"),
            Self::InvalidJson(e) => write!(f, "settings.json is not valid JSON: {e}"),
            Self::UnexpectedShape(e) => write!(f, "unexpected settings.json shape: {e}"),
        }
    }
}

impl std::error::Error for SettingsError {}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct InstallReport {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UninstallReport {
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOutcome {
    /// Whether the settings file was (re)written.
    pub changed: bool,
    /// Copy of the previous file, made just before writing.
    pub backup: Option<PathBuf>,
}

/// Shell command for an executable path: quoted, forward slashes, so it works
/// whether Claude Code runs hooks through cmd or a POSIX shell.
pub fn hook_command(exe: &Path) -> String {
    format!("\"{}\"", exe.to_string_lossy().replace('\\', "/"))
}

pub fn is_flowba_command(command: &str) -> bool {
    command.contains(MARKER)
}

fn shape(msg: impl Into<String>) -> SettingsError {
    SettingsError::UnexpectedShape(msg.into())
}

fn hooks_object(
    settings: &mut Value,
    create: bool,
) -> Result<Option<&mut Map<String, Value>>, SettingsError> {
    let root = settings
        .as_object_mut()
        .ok_or_else(|| shape("top level must be an object"))?;
    if !root.contains_key("hooks") {
        if !create {
            return Ok(None);
        }
        root.insert("hooks".into(), json!({}));
    }
    root.get_mut("hooks")
        .and_then(Value::as_object_mut)
        .map(Some)
        .ok_or_else(|| shape("`hooks` must be an object"))
}

fn check_groups(hooks: &Map<String, Value>) -> Result<(), SettingsError> {
    for (event, groups) in hooks {
        if !groups.is_array() {
            return Err(shape(format!("`hooks.{event}` must be an array")));
        }
    }
    Ok(())
}

fn flowba_hook(command: &str) -> Value {
    json!({ "type": "command", "command": command, "timeout": HOOK_TIMEOUT_SECS })
}

/// Adds (or updates) one Flowba hook per event in [`HOOK_EVENTS`].
/// Validates the whole shape first, so on error nothing has changed.
pub fn install_hooks(settings: &mut Value, command: &str) -> Result<InstallReport, SettingsError> {
    if let Some(hooks) = settings.as_object().and_then(|o| o.get("hooks")) {
        let hooks = hooks
            .as_object()
            .ok_or_else(|| shape("`hooks` must be an object"))?;
        check_groups(hooks)?;
    }
    let hooks = hooks_object(settings, true)?.expect("created above");

    let mut report = InstallReport::default();
    for event in HOOK_EVENTS {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("validated above");

        let existing = groups
            .iter_mut()
            .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
            .flatten()
            .find(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(is_flowba_command)
            });

        match existing {
            Some(hook) if *hook == flowba_hook(command) => report.unchanged += 1,
            Some(hook) => {
                *hook = flowba_hook(command);
                report.updated += 1;
            }
            None => {
                groups.push(json!({ "hooks": [flowba_hook(command)] }));
                report.added += 1;
            }
        }
    }
    Ok(report)
}

/// Removes every hook whose command is Flowba's, then any group or event list
/// that this left empty. Other entries are untouched.
pub fn uninstall_hooks(settings: &mut Value) -> Result<UninstallReport, SettingsError> {
    let Some(hooks) = hooks_object(settings, false)? else {
        return Ok(UninstallReport::default());
    };
    check_groups(hooks)?;

    let mut removed = 0;
    for groups in hooks.values_mut() {
        let groups = groups.as_array_mut().expect("validated above");
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = list.len();
            list.retain(|h| {
                !h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(is_flowba_command)
            });
            let dropped = before - list.len();
            removed += dropped;
            // drop the group only if we emptied it
            !(dropped > 0 && list.is_empty())
        });
    }
    if removed > 0 {
        hooks.retain(|_, groups| !groups.as_array().is_some_and(Vec::is_empty));
        if hooks.is_empty() {
            settings.as_object_mut().expect("object").remove("hooks");
        }
    }
    Ok(UninstallReport { removed })
}

/// How Flowba is registered in a settings document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// No Flowba hook at all.
    Absent,
    /// Some Flowba hooks, but not exactly the expected set (another
    /// executable path, a missing event, other options).
    Stale,
    /// One hook with exactly `command` for every event in [`HOOK_EVENTS`].
    Current,
}

pub fn registration(settings: &Value, command: &str) -> Registration {
    let Some(hooks) = settings.get("hooks").and_then(Value::as_object) else {
        return Registration::Absent;
    };
    let flowba_hooks = |groups: &Value| -> Vec<Value> {
        groups
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.get("hooks").and_then(Value::as_array))
            .flatten()
            .filter(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(is_flowba_command)
            })
            .cloned()
            .collect()
    };
    if hooks.values().all(|groups| flowba_hooks(groups).is_empty()) {
        return Registration::Absent;
    }
    let expected = flowba_hook(command);
    let current = HOOK_EVENTS.iter().all(|event| {
        hooks
            .get(*event)
            .is_some_and(|groups| flowba_hooks(groups) == [expected.clone()])
    });
    if current {
        Registration::Current
    } else {
        Registration::Stale
    }
}

/// Reads a settings file; a missing or empty file is an empty document.
pub fn read_settings(path: &Path) -> Result<Value, SettingsError> {
    match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => {
            serde_json::from_str(&text).map_err(|e| SettingsError::InvalidJson(e.to_string()))
        }
        Ok(_) => Ok(json!({})),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(io(e, path)),
    }
}

pub fn install_file(path: &Path, command: &str, now: Millis) -> Result<FileOutcome, SettingsError> {
    edit_file(path, now, |settings| {
        let r = install_hooks(settings, command)?;
        Ok(r.added + r.updated > 0)
    })
}

pub fn uninstall_file(path: &Path, now: Millis) -> Result<FileOutcome, SettingsError> {
    edit_file(path, now, |settings| {
        Ok(uninstall_hooks(settings)?.removed > 0)
    })
}

fn io(e: std::io::Error, what: &Path) -> SettingsError {
    SettingsError::Io(format!("{}: {e}", what.display()))
}

/// Read → edit in memory → (only if changed) back up and write atomically.
fn edit_file(
    path: &Path,
    now: Millis,
    edit: impl FnOnce(&mut Value) -> Result<bool, SettingsError>,
) -> Result<FileOutcome, SettingsError> {
    let original = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e, path)),
    };
    let mut settings = match original.as_deref() {
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(text).map_err(|e| SettingsError::InvalidJson(e.to_string()))?
        }
        _ => json!({}),
    };

    if !edit(&mut settings)? {
        return Ok(FileOutcome {
            changed: false,
            backup: None,
        });
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(e, parent))?;
    }
    let backup = match &original {
        Some(text) => {
            let name = format!(
                "{}.flowba-bak-{now}",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            let backup = path.with_file_name(name);
            std::fs::write(&backup, text).map_err(|e| io(e, &backup))?;
            Some(backup)
        }
        None => None,
    };

    let mut text = serde_json::to_string_pretty(&settings)
        .map_err(|e| SettingsError::InvalidJson(e.to_string()))?;
    text.push('\n');
    let tmp = path.with_extension("json.flowba-tmp");
    std::fs::write(&tmp, text).map_err(|e| io(e, &tmp))?;
    std::fs::rename(&tmp, path).map_err(|e| io(e, path))?;

    Ok(FileOutcome {
        changed: true,
        backup,
    })
}
