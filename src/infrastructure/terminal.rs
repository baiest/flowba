//! Opens Claude Code in a new terminal window: a new session in a project
//! folder, or `claude --resume <id>` to continue one. Flowba then follows the
//! session through its hook like any other.
//!
//! * Windows: `cmd /k <claude …>` in a new console (Windows Terminal when it
//!   is the default terminal). `cmd` resolves `claude.exe` and npm's
//!   `claude.cmd` alike, and `/k` keeps the window open when Claude exits.
//! * macOS: Terminal.app via AppleScript; its login shell has the user's PATH.
//!
//! Only validated session ids reach a command line, so stored data can never
//! inject shell commands.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeLaunch {
    New,
    Resume(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    InvalidSessionId(String),
    MissingFolder(PathBuf),
    ClaudeNotFound,
    Unsupported,
    Spawn(String),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSessionId(id) => write!(f, "invalid session id: {id:?}"),
            Self::MissingFolder(dir) => {
                write!(
                    f,
                    "the session's folder no longer exists: {}",
                    dir.display()
                )
            }
            Self::ClaudeNotFound => f.write_str("the `claude` command was not found on PATH"),
            Self::Unsupported => f.write_str("opening a terminal is not supported on this system"),
            Self::Spawn(e) => write!(f, "could not open the terminal: {e}"),
        }
    }
}

impl std::error::Error for LaunchError {}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The `claude` invocation, e.g. `claude --resume <id>`.
pub fn claude_command_line(launch: &ClaudeLaunch) -> Result<String, LaunchError> {
    match launch {
        ClaudeLaunch::New => Ok("claude".into()),
        ClaudeLaunch::Resume(id) if valid_session_id(id) => Ok(format!("claude --resume {id}")),
        ClaudeLaunch::Resume(id) => Err(LaunchError::InvalidSessionId(id.clone())),
    }
}

/// POSIX shell single quoting.
pub fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn applescript_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', r"\\").replace('"', "\\\""))
}

/// AppleScript that opens Terminal.app in `cwd` running `command`.
pub fn macos_osascript(cwd: &str, command: &str) -> String {
    let shell = format!("cd {} && {command}", shell_single_quote(cwd));
    format!(
        "tell application \"Terminal\"\n    activate\n    do script {}\nend tell",
        applescript_string(&shell)
    )
}

/// `PATH` plus the places `claude` usually lives. An app opened from Finder or
/// the Start menu does not get the shell's `PATH`, so on its own it would miss
/// Claude Code installed under the user's home or Homebrew.
pub fn with_fallback_dirs(path: &OsStr, home: Option<&Path>) -> OsString {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        for rel in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
        ] {
            extra.push(home.join(rel));
        }
    }
    extra.push(PathBuf::from("/opt/homebrew/bin"));
    extra.push(PathBuf::from("/usr/local/bin"));
    for dir in extra {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| path.to_os_string())
}

/// The search path for finding `claude` in this process.
pub fn claude_search_path() -> OsString {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    with_fallback_dirs(
        &std::env::var_os("PATH").unwrap_or_default(),
        home.as_deref(),
    )
}

/// Looks `name` up in a PATH-style list, trying each PATHEXT extension
/// (Windows) or the bare name (elsewhere).
pub fn find_program(name: &str, path: &OsStr, pathext: Option<&str>) -> Option<PathBuf> {
    let candidates: Vec<String> = match pathext {
        Some(exts) => exts
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{name}{}", e.to_ascii_lowercase()))
            .collect(),
        None => vec![name.to_string()],
    };
    std::env::split_paths(path)
        .find_map(|dir| candidates.iter().map(|c| dir.join(c)).find(|p| p.is_file()))
}

/// Opens a new terminal window in `cwd` running Claude Code.
pub fn open_claude(cwd: &Path, launch: &ClaudeLaunch) -> Result<(), LaunchError> {
    let command = claude_command_line(launch)?;
    if !cwd.is_dir() {
        return Err(LaunchError::MissingFolder(cwd.to_path_buf()));
    }
    spawn(cwd, &command)
}

#[cfg(windows)]
fn spawn(cwd: &Path, command: &str) -> Result<(), LaunchError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    let path = claude_search_path();
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    if find_program("claude", &path, Some(&pathext)).is_none() {
        return Err(LaunchError::ClaudeNotFound);
    }
    // `command` is validated (`claude` + optional id), so it is passed
    // verbatim instead of through cmd's quote-stripping rules.
    std::process::Command::new("cmd.exe")
        .raw_arg("/k")
        .raw_arg(command)
        .current_dir(cwd)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| LaunchError::Spawn(e.to_string()))
}

#[cfg(target_os = "macos")]
fn spawn(cwd: &Path, command: &str) -> Result<(), LaunchError> {
    // An app opened from Finder has a minimal PATH, so `claude` is not
    // checked here: Terminal's login shell finds it.
    let script = macos_osascript(&cwd.to_string_lossy(), command);
    let mut child = std::process::Command::new("osascript")
        .args(["-e", &script])
        .spawn()
        .map_err(|e| LaunchError::Spawn(e.to_string()))?;
    // Reap it so no zombie is left behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn spawn(_cwd: &Path, _command: &str) -> Result<(), LaunchError> {
    Err(LaunchError::Unsupported)
}
