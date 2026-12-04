//! `WorktreeManager` over the `git` command, for the worktree and branch a
//! session works on. Claude Code makes them (EnterWorktree, under
//! `<repo>/.claude/worktrees/`); Flowba checks what they hold and removes them.

use std::path::{Path, PathBuf};

use super::git_changes::run;
use crate::application::changes::ChangesError;
use crate::application::ports::{WorktreeError, WorktreeManager};
use crate::domain::{Worktree, WorktreeStatus};

pub struct GitWorktrees;

impl From<ChangesError> for WorktreeError {
    fn from(e: ChangesError) -> Self {
        match e {
            ChangesError::GitNotFound => Self::GitNotFound,
            ChangesError::NotARepo => Self::NotARepo,
            ChangesError::Failed(message) => Self::Failed(message),
        }
    }
}

/// Where Claude Code's EnterWorktree puts worktrees, inside the repository.
pub const CLAUDE_WORKTREES: &str = ".claude/worktrees/";

/// The repository a worktree made by Claude Code belongs to:
/// `<repo>/.claude/worktrees/<name>` → `<repo>`.
pub fn claude_worktree_repo(path: &str) -> Option<String> {
    let unified = path.replace('\\', "/");
    let cut = unified.rfind("/.claude/worktrees/")?;
    Some(path[..cut].to_string())
}

/// Adds `.claude/worktrees/` to the repository's own exclude list
/// (`.git/info/exclude`, never committed) so those folders don't show up as
/// untracked files. Does nothing when it is already there.
pub fn hide_claude_worktrees(repo: &Path) -> Result<(), WorktreeError> {
    let file = run(repo, &["rev-parse", "--git-path", "info/exclude"])?;
    let file = Path::new(file.trim());
    let file = if file.is_absolute() {
        file.to_path_buf()
    } else {
        repo.join(file)
    };
    let current = std::fs::read_to_string(&file).unwrap_or_default();
    if current.lines().any(|l| l.trim() == CLAUDE_WORKTREES) {
        return Ok(());
    }
    let fail = |e: std::io::Error| WorktreeError::Failed(format!("{}: {e}", file.display()));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let mut text = current;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str("# Worktrees of Claude Code sessions (added by Flowba)\n");
    text.push_str(CLAUDE_WORKTREES);
    text.push('\n');
    std::fs::write(&file, text).map_err(fail)
}

impl WorktreeManager for GitWorktrees {
    fn repo_root(&self, dir: &Path) -> Option<PathBuf> {
        let root = run(dir, &["rev-parse", "--show-toplevel"]).ok()?;
        let root = root.trim();
        (!root.is_empty()).then(|| PathBuf::from(root))
    }

    fn status(&self, w: &Worktree) -> Result<WorktreeStatus, WorktreeError> {
        let repo = Path::new(&w.repo_root);
        let path = Path::new(&w.path);
        let dirty_files = if path.is_dir() {
            run(path, &["status", "--porcelain"])?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        } else {
            0
        };
        // Commits only this branch has: not on any other local branch.
        let unmerged_commits = match run(
            repo,
            &[
                "rev-list",
                "--count",
                &w.branch,
                "--not",
                &format!("--exclude={}", w.branch),
                "--branches",
            ],
        ) {
            Ok(count) => count.trim().parse().unwrap_or(0),
            // The branch is already gone.
            Err(_) => 0,
        };
        Ok(WorktreeStatus {
            dirty_files,
            unmerged_commits,
        })
    }

    fn remove(&self, w: &Worktree, force: bool) -> Result<(), WorktreeError> {
        if !force {
            let status = self.status(w)?;
            if !status.is_clean() {
                return Err(WorktreeError::Failed(format!(
                    "{} uncommitted files and {} unmerged commits",
                    status.dirty_files, status.unmerged_commits
                )));
            }
        }
        let repo = Path::new(&w.repo_root);
        if Path::new(&w.path).exists() {
            // Twice: Claude Code locks the worktrees it makes. What would be
            // lost was checked above (or the caller chose to lose it).
            run(repo, &["worktree", "remove", "--force", "--force", &w.path])?;
        } else {
            // Prune skips locked worktrees, even when their folder is gone.
            let _ = run(repo, &["worktree", "unlock", &w.path]);
        }
        // Forget a folder that was deleted by hand.
        run(repo, &["worktree", "prune"])?;
        let exists = run(
            repo,
            &[
                "rev-parse",
                "--verify",
                "-q",
                &format!("refs/heads/{}", w.branch),
            ],
        )
        .is_ok();
        if exists {
            run(repo, &["branch", "-D", &w.branch])?;
        }
        Ok(())
    }
}
