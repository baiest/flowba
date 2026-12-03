//! Names sessions by asking Claude Code itself, headless (`claude -p`), with
//! the user's own login. Opt-in: nothing runs unless the setting is on.
//!
//! The call must not look like a session of its own: it is not saved
//! (`--no-session-persistence`), and it carries `FLOWBA_INTERNAL=1`, which
//! `flowba-hook` obeys by ignoring the hooks that call fires.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::terminal::find_program;
use crate::application::titles::{TitleError, TitleGenerator, TitleRequest, title_prompt};

/// Set on the headless call so Flowba's hook skips it.
pub const INTERNAL_ENV: &str = "FLOWBA_INTERNAL";
const MODEL: &str = "haiku";

pub struct ClaudeTitleGenerator {
    /// Where the call runs; keeps it out of the user's projects.
    work_dir: PathBuf,
}

impl ClaudeTitleGenerator {
    pub fn new(work_dir: PathBuf) -> Self {
        Self { work_dir }
    }
}

impl TitleGenerator for ClaudeTitleGenerator {
    fn generate(&self, request: &TitleRequest) -> Result<String, TitleError> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let pathext = cfg!(windows)
            .then(|| std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()));
        let claude = find_program("claude", &path, pathext.as_deref())
            .ok_or_else(|| TitleError::Unavailable("`claude` not found on PATH".into()))?;
        std::fs::create_dir_all(&self.work_dir).map_err(|e| TitleError::Failed(e.to_string()))?;

        let mut child = Command::new(claude)
            .args(["-p", "--no-session-persistence", "--model", MODEL])
            .args(["--output-format", "text"])
            .env(INTERNAL_ENV, "1")
            .current_dir(&self.work_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| TitleError::Unavailable(e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(title_prompt(request).as_bytes())
                .map_err(|e| TitleError::Failed(e.to_string()))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| TitleError::Failed(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(TitleError::Failed(format!(
                "exit {}: {}",
                output.status,
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}
