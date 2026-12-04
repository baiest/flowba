//! `ChangeSource` over the `git` command: what differs from the last commit.

use std::path::Path;
use std::process::Command;

use crate::application::changes::{
    ChangeSource, ChangesError, ChangesResult, parse_diff, untracked_file,
};

/// Untracked files bigger than this are listed but not read.
const MAX_UNTRACKED_BYTES: u64 = 256 * 1024;

pub struct GitChanges;

pub(crate) fn git(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command.current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub(crate) fn run(cwd: &Path, args: &[&str]) -> Result<String, ChangesError> {
    let output = git(cwd).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ChangesError::GitNotFound
        } else {
            ChangesError::Failed(e.to_string())
        }
    })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).to_string();
        return Err(if err.contains("not a git repository") {
            ChangesError::NotARepo
        } else {
            ChangesError::Failed(err.trim().to_string())
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

impl ChangeSource for GitChanges {
    fn changes(&self, cwd: &Path) -> ChangesResult {
        let root = run(cwd, &["rev-parse", "--show-toplevel"])?;
        let root = Path::new(root.trim());
        // A repository with no commit yet has no HEAD: everything is new.
        let has_head = run(root, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
        let mut files = if has_head {
            parse_diff(&run(
                root,
                &["diff", "HEAD", "--no-color", "--no-ext-diff", "-U3"],
            )?)
        } else {
            Vec::new()
        };
        let untracked = run(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        for path in untracked.split('\0').filter(|p| !p.is_empty()) {
            let full = root.join(path);
            let small = std::fs::metadata(&full).is_ok_and(|m| m.len() <= MAX_UNTRACKED_BYTES);
            let content = if small {
                std::fs::read_to_string(&full).unwrap_or_default()
            } else {
                String::new()
            };
            files.push(untracked_file(path, &content));
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }
}
