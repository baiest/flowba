//! Plain-text log files for problems Flowba cannot show on screen: panics,
//! Claude Code's stderr, errors dropped on background threads. Best effort:
//! writing a log line never fails loudly.
//!
//! Also the crash marker: a file that exists while Flowba runs. Finding it at
//! startup means the previous run did not close cleanly.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Local;

/// Main log of the desktop app.
pub const APP_LOG_FILE: &str = "flowba.log";
/// Everything Claude Code writes to stderr, for every session Flowba hosts.
pub const CLAUDE_LOG_FILE: &str = "claude.log";
/// Present while Flowba runs.
pub const RUNNING_MARKER: &str = "running.lock";

/// Past this size the file is moved to `<name>.1` (one generation kept).
pub const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// One append-only log file, rotated once past [`LOG_MAX_BYTES`].
#[derive(Debug)]
pub struct ErrorLog {
    path: PathBuf,
    max_bytes: u64,
    // Serializes rotation and writes from several threads.
    lock: Mutex<()>,
}

impl ErrorLog {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_max_bytes(path, LOG_MAX_BYTES)
    }

    pub fn with_max_bytes(path: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            path: path.into(),
            max_bytes,
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one entry: a local timestamp, a tab, the message. Lines after
    /// the first are indented so each entry stays easy to tell apart.
    pub fn append(&self, message: &str) {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() > self.max_bytes) {
            let _ = std::fs::rename(&self.path, rotated(&self.path));
        }
        let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return;
        };
        let stamp = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let _ = writeln!(file, "{stamp}\t{}", indent_continuation(message));
    }
}

fn rotated(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".1");
    path.with_file_name(name)
}

fn indent_continuation(message: &str) -> String {
    message
        .trim_end()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\n\t")
}

/// The text logged for a panic: thread, message, source location and,
/// when given, a backtrace.
pub fn panic_report(
    thread: Option<&str>,
    message: &str,
    location: Option<String>,
    backtrace: Option<&str>,
) -> String {
    let mut report = format!(
        "PANIC in thread '{}': {message}",
        thread.unwrap_or("<unnamed>")
    );
    if let Some(at) = location {
        report.push_str(&format!("\nat {at}"));
    }
    if let Some(trace) = backtrace
        .map(str::trim_end)
        .filter(|t| !t.trim().is_empty())
    {
        report.push_str("\nbacktrace:\n");
        report.push_str(trace);
    }
    report
}

/// The payload of a panic as text (`panic!` gives a `&str` or a `String`).
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-text panic payload>".to_string()
    }
}

/// How the previous run ended, read from the marker it left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviousRun {
    /// It closed through [`end_run`] (or there was none).
    Clean,
    /// It panicked: the message and where (`file:line:col`).
    Panicked(String),
    /// It ended without closing and without a panic: killed from outside
    /// (Task Manager, shutdown) or a native crash.
    Vanished,
}

impl PreviousRun {
    pub fn crashed(&self) -> bool {
        *self != Self::Clean
    }
}

const PANIC_PREFIX: &str = "panic: ";

/// Notes a panic in the marker, so the next start can say what it was.
/// `summary`: one line, message and location.
pub fn record_panic(logs_dir: &Path, summary: &str) {
    let line = summary.lines().next().unwrap_or("").trim();
    if let Ok(mut file) = OpenOptions::new()
        .append(true)
        .open(logs_dir.join(RUNNING_MARKER))
    {
        let _ = writeln!(file, "{PANIC_PREFIX}{line}");
    }
}

/// The one-line summary of a panic for [`record_panic`].
pub fn panic_summary(message: &str, location: Option<&str>) -> String {
    let first = message.lines().next().unwrap_or("").trim();
    match location {
        Some(at) => format!("{first} ({at})"),
        None => first.to_string(),
    }
}

/// Marks this run as started and tells how the previous one ended.
pub fn begin_run(logs_dir: &Path) -> PreviousRun {
    let marker = logs_dir.join(RUNNING_MARKER);
    let previous = match std::fs::read_to_string(&marker) {
        Err(_) => PreviousRun::Clean,
        Ok(text) => text
            .lines()
            .find_map(|l| l.strip_prefix(PANIC_PREFIX))
            .map_or(PreviousRun::Vanished, |p| {
                PreviousRun::Panicked(p.trim().to_string())
            }),
    };
    let _ = std::fs::create_dir_all(logs_dir);
    let _ = std::fs::write(
        &marker,
        format!(
            "pid {}\nstarted {}\n",
            std::process::id(),
            Local::now().to_rfc3339()
        ),
    );
    previous
}

/// Marks this run as closed cleanly.
pub fn end_run(logs_dir: &Path) {
    let _ = std::fs::remove_file(logs_dir.join(RUNNING_MARKER));
}
