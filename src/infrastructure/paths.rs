//! Where Flowba keeps its files. Environment lookups are injected so the rules
//! are testable without touching the real environment.

use std::path::PathBuf;

const DB_FILE: &str = "flowba.db";

/// Flowba's data directory (database, hook log, installed hook binary).
///
/// `FLOWBA_DATA_DIR` overrides; otherwise the platform's per-user app data
/// location.
pub fn data_dir(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(dir) = non_empty(&env, "FLOWBA_DATA_DIR") {
        return PathBuf::from(dir);
    }
    platform_data_dir(&env).unwrap_or_else(|| PathBuf::from(".flowba"))
}

/// Log files (`flowba.log`, `claude.log`) and the crash marker.
pub fn logs_dir(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    data_dir(env).join(LOGS_FOLDER)
}

pub const LOGS_FOLDER: &str = "logs";

/// SQLite database path. `FLOWBA_DB` overrides the default inside [`data_dir`].
pub fn db_path(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    match non_empty(&env, "FLOWBA_DB") {
        Some(path) => PathBuf::from(path),
        None => data_dir(env).join(DB_FILE),
    }
}

/// User-level Claude Code settings file, if a home directory is known.
pub fn claude_settings_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    home_dir(&env).map(|home| home.join(".claude").join("settings.json"))
}

/// Where "Sin proyecto" sessions run: one folder in the user's home, so they
/// are grouped together and their files are easy to find.
pub fn no_project_dir(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    home_dir(&env).map(|home| home.join("Flowba").join(NO_PROJECT_FOLDER))
}

pub const NO_PROJECT_FOLDER: &str = "Sin proyecto";

pub fn system_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn non_empty(env: &impl Fn(&str) -> Option<String>, key: &str) -> Option<String> {
    env(key).filter(|v| !v.trim().is_empty())
}

fn home_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    non_empty(env, "USERPROFILE")
        .or_else(|| non_empty(env, "HOME"))
        .map(PathBuf::from)
}

/// `%USERPROFILE%\.flowba`, like Claude Code's `~/.claude`. Not under
/// `AppData`: Windows redirects what packaged apps (Claude Desktop is one)
/// and every process they start write there to a private copy, so the hook
/// of a session run by Claude Desktop would fill a database Flowba never
/// reads. See [`legacy_data_dir`] for where earlier versions kept it.
#[cfg(windows)]
fn platform_data_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    home_dir(env).map(|h| h.join(".flowba"))
}

/// Where Flowba kept its data before it moved out of `AppData` (Windows
/// only), unless an override points elsewhere: data there is moved once.
pub fn legacy_data_dir(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if !cfg!(windows)
        || non_empty(&env, "FLOWBA_DATA_DIR").is_some()
        || non_empty(&env, "FLOWBA_DB").is_some()
    {
        return None;
    }
    non_empty(&env, "LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Flowba"))
        .or_else(|| home_dir(&env).map(|h| h.join("AppData").join("Local").join("Flowba")))
}

#[cfg(target_os = "macos")]
fn platform_data_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    home_dir(env).map(|h| h.join("Library").join("Application Support").join("Flowba"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_data_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    non_empty(env, "XDG_DATA_HOME")
        .map(|d| PathBuf::from(d).join("flowba"))
        .or_else(|| home_dir(env).map(|h| h.join(".local").join("share").join("flowba")))
}
