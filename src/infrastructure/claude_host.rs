//! Runs Claude Code headless, one child process per session, and talks to it
//! in `stream-json` (see `docs/claude-stream-protocol.md`). No terminal window
//! is ever shown.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use super::claude_stream::{interrupt_line, parse_line, permission_line, user_message_line};
use super::terminal::find_program;
use crate::application::ports::{AgentControl, AgentHandle, AgentHost, HostError};
use crate::domain::{AgentEvent, PermissionAnswer, SessionId};

const STOP_GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct ClaudeHost;

impl AgentHost for ClaudeHost {
    fn start(&self, cwd: &Path, resume: Option<&SessionId>) -> Result<AgentHandle, HostError> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let pathext = cfg!(windows)
            .then(|| std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()));
        let claude =
            find_program("claude", &path, pathext.as_deref()).ok_or(HostError::ClaudeNotFound)?;

        let mut command = Command::new(claude);
        command
            .args(["-p", "--input-format", "stream-json"])
            .args(["--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages"])
            .args(["--permission-prompt-tool", "stdio"]);
        if let Some(id) = resume {
            command.args(["--resume", id.as_str()]);
        }
        command
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command
            .spawn()
            .map_err(|e| HostError::Spawn(e.to_string()))?;
        let stdin = child.stdin.take().ok_or(HostError::Closed)?;
        let stdout = child.stdout.take().ok_or(HostError::Closed)?;

        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                for event in parse_line(&line) {
                    if tx.send(event).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(AgentEvent::Exited);
        });
        Ok(AgentHandle {
            control: Box::new(ChildControl {
                child: Some(child),
                stdin: Some(stdin),
                interrupts: 0,
            }),
            events: rx,
        })
    }
}

struct ChildControl {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    interrupts: u32,
}

impl ChildControl {
    fn write_line(&mut self, line: &str) -> Result<(), HostError> {
        let stdin = self.stdin.as_mut().ok_or(HostError::Closed)?;
        writeln!(stdin, "{line}")
            .and_then(|()| stdin.flush())
            .map_err(|e| HostError::Io(e.to_string()))
    }
}

impl AgentControl for ChildControl {
    fn send(&mut self, text: &str) -> Result<(), HostError> {
        self.write_line(&user_message_line(text))
    }

    fn answer_permission(
        &mut self,
        request_id: &str,
        answer: PermissionAnswer,
        input: &str,
        suggestions: &str,
    ) -> Result<(), HostError> {
        self.write_line(&permission_line(request_id, answer, input, suggestions))
    }

    fn interrupt(&mut self) -> Result<(), HostError> {
        self.interrupts += 1;
        self.write_line(&interrupt_line(&format!(
            "flowba-interrupt-{}",
            self.interrupts
        )))
    }

    fn stop(&mut self) {
        // Closing stdin is the clean way out; kill it if it lingers.
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || {
                let start = Instant::now();
                while start.elapsed() < STOP_GRACE {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

impl Drop for ChildControl {
    fn drop(&mut self) {
        self.stop();
    }
}
