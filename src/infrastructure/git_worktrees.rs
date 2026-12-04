//! `WorktreeManager` over the `git` command: one worktree and branch per
//! session, outside the repository so it never shows up as untracked files.

use std::path::{Path, PathBuf};

use super::git_changes::run;
use crate::application::changes::ChangesError;
use crate::application::ports::{WorktreeError, WorktreeManager};
use crate::domain::{Worktree, WorktreeStatus};

/// Branches Flowba makes start with this.
pub const BRANCH_PREFIX: &str = "flowba/";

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

/// The folder for a repository's worktrees inside `parent`: its name plus a
/// short hash of its path, so two clones named alike don't collide.
pub fn repo_folder(parent: &Path, repo: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let name = repo
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".to_string());
    let digest = Sha256::digest(repo.to_string_lossy().to_lowercase().as_bytes());
    let short: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    parent.join(format!("{}-{short}", safe_name(&name)))
}

/// Letters, digits, `-`, `_` and `.` only: valid in a branch and a folder.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '.');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The longest branch name Flowba makes from a title, without the prefix.
const SLUG_MAX: usize = 40;

/// A branch name from free text: lowercase, accents dropped, words joined by
/// `-`, cut at a word boundary. "Arreglar el login (móvil)" → `arreglar-el-login-movil`.
pub fn branch_slug(text: &str) -> String {
    let folded: String = text
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'Á' | 'À' | 'Ä' | 'Â' => 'a',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'Ó' | 'Ò' | 'Ö' | 'Ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    let mut slug = String::new();
    for word in folded
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let extra = if slug.is_empty() {
            word.len()
        } else {
            word.len() + 1
        };
        if slug.len() + extra > SLUG_MAX {
            if slug.is_empty() {
                slug.push_str(&word[..SLUG_MAX]);
            }
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(word);
    }
    slug
}

/// A branch still named after when it was made (`flowba/20261204-153000`,
/// maybe `-2`): waiting for a name that says what it is for.
pub fn is_placeholder(branch: &str) -> bool {
    let Some(rest) = branch.strip_prefix(BRANCH_PREFIX) else {
        return false;
    };
    let mut parts = rest.split('-');
    let date = parts.next().unwrap_or("");
    let time = parts.next().unwrap_or("");
    let digits = |s: &str, n: usize| s.len() == n && s.chars().all(|c| c.is_ascii_digit());
    digits(date, 8)
        && digits(time, 6)
        && parts.all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn branch_exists(repo: &Path, branch: &str) -> bool {
    run(
        repo,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

impl WorktreeManager for GitWorktrees {
    fn repo_root(&self, dir: &Path) -> Option<PathBuf> {
        let root = run(dir, &["rev-parse", "--show-toplevel"]).ok()?;
        let root = root.trim();
        (!root.is_empty()).then(|| PathBuf::from(root))
    }

    fn create(&self, repo: &Path, parent: &Path, name: &str) -> Result<Worktree, WorktreeError> {
        let root = self.repo_root(repo).ok_or(WorktreeError::NotARepo)?;
        // Without a commit there is nothing to branch from.
        run(&root, &["rev-parse", "--verify", "-q", "HEAD"])
            .map_err(|_| WorktreeError::Failed("the repository has no commits yet".into()))?;
        let base = match run(&root, &["symbolic-ref", "--short", "-q", "HEAD"]) {
            Ok(branch) if !branch.trim().is_empty() => branch.trim().to_string(),
            _ => run(&root, &["rev-parse", "--short", "HEAD"])?
                .trim()
                .to_string(),
        };

        let folder = repo_folder(parent, &root);
        std::fs::create_dir_all(&folder)
            .map_err(|e| WorktreeError::Failed(format!("{}: {e}", folder.display())))?;
        let base_name = safe_name(name);
        let (path, branch) = (1..100)
            .map(|n| {
                let unique = if n == 1 {
                    base_name.clone()
                } else {
                    format!("{base_name}-{n}")
                };
                (folder.join(&unique), format!("{BRANCH_PREFIX}{unique}"))
            })
            .find(|(path, branch)| {
                !path.exists()
                    && run(
                        &root,
                        &[
                            "rev-parse",
                            "--verify",
                            "-q",
                            &format!("refs/heads/{branch}"),
                        ],
                    )
                    .is_err()
            })
            .ok_or_else(|| WorktreeError::Failed(format!("no free name for {base_name}")))?;

        let path_text = path.to_string_lossy().to_string();
        run(
            &root,
            &["worktree", "add", "-b", &branch, &path_text, "HEAD"],
        )?;
        Ok(Worktree {
            repo_root: root.to_string_lossy().to_string(),
            path: path_text,
            branch,
            base,
        })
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

    fn rename(&self, w: &Worktree, name: &str) -> Result<Worktree, WorktreeError> {
        let slug = branch_slug(name);
        if slug.is_empty() {
            return Err(WorktreeError::Failed(format!("no branch name in {name:?}")));
        }
        let repo = Path::new(&w.repo_root);
        let branch = (1..100)
            .map(|n| {
                if n == 1 {
                    format!("{BRANCH_PREFIX}{slug}")
                } else {
                    format!("{BRANCH_PREFIX}{slug}-{n}")
                }
            })
            .find(|b| *b == w.branch || !branch_exists(repo, b))
            .ok_or_else(|| WorktreeError::Failed(format!("no free name for {slug}")))?;
        if branch != w.branch {
            run(repo, &["branch", "-m", &w.branch, &branch])?;
        }
        Ok(Worktree {
            branch,
            ..w.clone()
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
            let mut args = vec!["worktree", "remove"];
            if force {
                args.push("--force");
            }
            args.push(&w.path);
            run(repo, &args)?;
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
