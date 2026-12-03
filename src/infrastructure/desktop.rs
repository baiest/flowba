//! Hand-offs to the desktop: open a web page in the browser or a folder in
//! the file manager.

use std::path::Path;
use std::process::Command;

/// Opens an `https://` page in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("solo se abren direcciones https".into());
    }
    opener(url.as_ref())
}

/// Shows a folder in Explorer / Finder.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("la carpeta no existe: {}", dir.display()));
    }
    opener(dir.as_os_str())
}

#[cfg(windows)]
fn opener(target: &std::ffi::OsStr) -> Result<(), String> {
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
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn opener(target: &std::ffi::OsStr) -> Result<(), String> {
    Command::new("open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn opener(target: &std::ffi::OsStr) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
