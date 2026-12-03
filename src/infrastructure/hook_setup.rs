//! Connects Flowba to Claude Code: copies the shipped `flowba-hook` to a
//! stable folder, creates the database and registers the hook in
//! `settings.json` (via [`claude_settings`], which never touches anything
//! else and backs the file up first). Used by both the app's "Conectar"
//! button and `flowba-hook install`.
//!
//! The copy lives in Flowba's data folder, not next to the app, so updating or
//! moving the app never breaks a hook Claude Code is about to run, and a
//! version file next to it tells the app when the copy is from another
//! release.

use std::fmt;
use std::path::{Path, PathBuf};

use super::claude_settings::{
    Registration, SettingsError, hook_command, install_file, read_settings, registration,
    uninstall_file,
};
use super::paths::{claude_settings_path, data_dir, db_path};
use super::sqlite::SqliteStore;
use crate::domain::Millis;

/// File name of the hook executable on this platform.
pub const HOOK_EXE: &str = if cfg!(windows) {
    "flowba-hook.exe"
} else {
    "flowba-hook"
};
const VERSION_FILE: &str = "flowba-hook.version";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookState {
    /// Claude Code does not call Flowba.
    NotConnected,
    /// Registered, but from another Flowba version or location: reconnect.
    Outdated,
    /// Registered with this version's hook.
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOutcome {
    pub hook: PathBuf,
    pub settings_changed: bool,
    /// Copy of `settings.json` taken just before it was rewritten.
    pub backup: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSetup {
    /// Claude Code's user settings file.
    pub settings: PathBuf,
    /// Flowba's data folder; the hook copy goes to `bin/` inside it.
    pub data_dir: PathBuf,
    pub db: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookError {
    /// The `flowba-hook` to install is not where Flowba expects it.
    HookMissing(PathBuf),
    /// Claude Code's `settings.json` could not be read or written.
    Settings(SettingsError),
    /// Flowba's database could not be opened.
    Database(String),
    /// Copying or writing one of Flowba's own files failed.
    Io { path: PathBuf, message: String },
}

impl fmt::Display for HookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HookMissing(path) => {
                write!(
                    f,
                    "{HOOK_EXE} was not found next to Flowba ({})",
                    path.display()
                )
            }
            Self::Settings(e) => write!(f, "{e}"),
            Self::Database(e) => write!(f, "database: {e}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
        }
    }
}

impl std::error::Error for HookError {}

impl From<SettingsError> for HookError {
    fn from(e: SettingsError) -> Self {
        Self::Settings(e)
    }
}

impl HookSetup {
    /// Locations for this user, honoring the `FLOWBA_*` overrides.
    pub fn from_env(env: impl Fn(&str) -> Option<String>) -> Option<Self> {
        Some(Self {
            settings: claude_settings_path(&env)?,
            data_dir: data_dir(&env),
            db: db_path(&env),
        })
    }

    pub fn installed_hook(&self) -> PathBuf {
        self.data_dir.join("bin").join(HOOK_EXE)
    }

    fn version_file(&self) -> PathBuf {
        self.data_dir.join("bin").join(VERSION_FILE)
    }

    pub fn state(&self) -> Result<HookState, HookError> {
        let settings = read_settings(&self.settings)?;
        let hook = self.installed_hook();
        Ok(match registration(&settings, &hook_command(&hook)) {
            Registration::Absent => HookState::NotConnected,
            Registration::Current
                if hook.is_file() && self.installed_version() == crate::VERSION =>
            {
                HookState::Connected
            }
            _ => HookState::Outdated,
        })
    }

    fn installed_version(&self) -> String {
        std::fs::read_to_string(self.version_file())
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    }

    /// Installs `source` (the `flowba-hook` shipped with this Flowba) and
    /// registers it. Safe to repeat: it also updates an outdated hook.
    pub fn connect(&self, source: &Path, now: Millis) -> Result<ConnectOutcome, HookError> {
        if !source.is_file() {
            return Err(HookError::HookMissing(source.to_path_buf()));
        }
        // Refuse early, before copying anything, if settings.json is broken.
        read_settings(&self.settings)?;

        let hook = self.install_binary(source, now)?;
        SqliteStore::open(&self.db).map_err(|e| HookError::Database(e.message().to_string()))?;
        let outcome = install_file(&self.settings, &hook_command(&hook), now)?;
        Ok(ConnectOutcome {
            hook,
            settings_changed: outcome.changed,
            backup: outcome.backup,
        })
    }

    /// Registers an executable where it is, without copying it (for
    /// development). The app will report it as outdated.
    pub fn connect_in_place(&self, exe: &Path, now: Millis) -> Result<ConnectOutcome, HookError> {
        SqliteStore::open(&self.db).map_err(|e| HookError::Database(e.message().to_string()))?;
        let outcome = install_file(&self.settings, &hook_command(exe), now)?;
        Ok(ConnectOutcome {
            hook: exe.to_path_buf(),
            settings_changed: outcome.changed,
            backup: outcome.backup,
        })
    }

    /// Removes Flowba's hooks from `settings.json`; returns the backup taken.
    pub fn disconnect(&self, now: Millis) -> Result<Option<PathBuf>, HookError> {
        Ok(uninstall_file(&self.settings, now)?.backup)
    }

    fn install_binary(&self, source: &Path, now: Millis) -> Result<PathBuf, HookError> {
        let target = self.installed_hook();
        let dir = target.parent().expect("bin dir");
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |e: std::io::Error| HookError::Io {
                path: path.clone(),
                message: e.to_string(),
            }
        };
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        if !same_file(source, &target) && std::fs::copy(source, &target).is_err() {
            // Windows cannot overwrite a running executable, but can rename it.
            let parked = target.with_extension(format!("old-{now}"));
            std::fs::rename(&target, &parked).map_err(io(&target))?;
            std::fs::copy(source, &target).map_err(io(&target))?;
        }
        clear_quarantine(&target);
        std::fs::write(self.version_file(), crate::VERSION).map_err(io(&self.version_file()))?;
        Ok(target)
    }
}

/// The `flowba-hook` shipped next to the running executable (same folder on
/// Windows, `Flowba.app/Contents/MacOS` on macOS).
pub fn shipped_hook() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name(HOOK_EXE))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// A copy of a downloaded app keeps macOS's quarantine flag, and Gatekeeper
/// would then block the hook silently when Claude Code runs it.
fn clear_quarantine(path: &Path) {
    if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("xattr")
            .args(["-d", "com.apple.quarantine"])
            .arg(path)
            .output();
    }
}
