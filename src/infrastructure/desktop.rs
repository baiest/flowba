//! Hand-offs to the desktop: open a web page in the browser or a folder in
//! the file manager.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopError {
    /// Only `https://` pages are opened.
    NotHttps,
    MissingFolder(PathBuf),
    /// The system could not start the opener.
    Open(String),
}

impl fmt::Display for DesktopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotHttps => f.write_str("only https addresses are opened"),
            Self::MissingFolder(dir) => write!(f, "the folder does not exist: {}", dir.display()),
            Self::Open(e) => write!(f, "could not open it: {e}"),
        }
    }
}

impl std::error::Error for DesktopError {}

/// Opens an `https://` page in the default browser.
pub fn open_url(url: &str) -> Result<(), DesktopError> {
    if !url.starts_with("https://") {
        return Err(DesktopError::NotHttps);
    }
    opener(url.as_ref())
}

/// Shows a folder in Explorer / Finder.
pub fn open_folder(dir: &Path) -> Result<(), DesktopError> {
    if !dir.is_dir() {
        return Err(DesktopError::MissingFolder(dir.to_path_buf()));
    }
    opener(dir.as_os_str())
}

#[cfg(windows)]
fn opener(target: &std::ffi::OsStr) -> Result<(), DesktopError> {
    let mut cmd = if Path::new(target).is_dir() {
        Command::new("explorer")
    } else {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    cmd.arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| DesktopError::Open(e.to_string()))
}

#[cfg(target_os = "macos")]
fn opener(target: &std::ffi::OsStr) -> Result<(), DesktopError> {
    Command::new("open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| DesktopError::Open(e.to_string()))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn opener(target: &std::ffi::OsStr) -> Result<(), DesktopError> {
    Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| DesktopError::Open(e.to_string()))
}
