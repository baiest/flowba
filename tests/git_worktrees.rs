//! The worktree + branch a session works on, against real throwaway
//! repositories. Claude Code makes them with EnterWorktree; here they are
//! made the same way (`<repo>/.claude/worktrees/<name>`, branch
//! `worktree-<name>`, locked).

use std::path::Path;
use std::process::Command;

use flowba::application::ports::WorktreeManager;
use flowba::domain::Worktree;
use flowba::infrastructure::git_worktrees::{
    GitWorktrees, claude_worktree_repo, hide_claude_worktrees,
};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "uno\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "base"]);
}

/// What EnterWorktree leaves behind.
fn claude_worktree(repo: &Path, name: &str) -> Worktree {
    let path = repo.join(".claude").join("worktrees").join(name);
    let branch = format!("worktree-{name}");
    let path_text = path.to_string_lossy().to_string();
    git(
        repo,
        &["worktree", "add", "-q", "-b", &branch, &path_text, "HEAD"],
    );
    git(repo, &["worktree", "lock", &path_text]);
    Worktree {
        repo_root: repo.to_string_lossy().to_string(),
        path: path_text,
        branch,
        base: String::new(),
    }
}

fn has_branch(repo: &Path, branch: &str) -> bool {
    !git(repo, &["branch", "--list", branch]).trim().is_empty()
}

#[test]
fn the_repository_of_a_claude_worktree_is_found_from_its_path() {
    assert_eq!(
        claude_worktree_repo(r"C:\dev\app\.claude\worktrees\fix-login").as_deref(),
        Some(r"C:\dev\app")
    );
    assert_eq!(
        claude_worktree_repo("/home/me/app/.claude/worktrees/fix").as_deref(),
        Some("/home/me/app")
    );
    assert_eq!(claude_worktree_repo(r"C:\dev\app"), None);
}

#[test]
fn claude_worktrees_stay_out_of_the_main_checkout_status() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    repo(&project);
    claude_worktree(&project, "fix-login");
    assert!(git(&project, &["status", "--porcelain"]).contains(".claude/"));

    hide_claude_worktrees(&project).unwrap();
    hide_claude_worktrees(&project).unwrap();
    assert!(git(&project, &["status", "--porcelain"]).trim().is_empty());
    let exclude = std::fs::read_to_string(project.join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude.matches(".claude/worktrees/").count(),
        1,
        "added once"
    );
}

#[test]
fn removing_a_clean_locked_worktree_deletes_folder_and_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    repo(&project);
    let manager = GitWorktrees;
    let w = claude_worktree(&project, "clean");

    let status = manager.status(&w).unwrap();
    assert!(status.is_clean(), "{status:?}");
    manager.remove(&w, false).unwrap();
    assert!(!Path::new(&w.path).exists());
    assert!(!has_branch(&project, &w.branch));
}

#[test]
fn work_that_would_be_lost_is_counted_and_needs_force() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    repo(&project);
    let manager = GitWorktrees;
    let w = claude_worktree(&project, "work");
    let path = Path::new(&w.path);

    // One commit only this branch has, and one file not committed.
    std::fs::write(path.join("b.txt"), "dos\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "work"]);
    std::fs::write(path.join("c.txt"), "tres\n").unwrap();

    let status = manager.status(&w).unwrap();
    assert_eq!(status.dirty_files, 1);
    assert_eq!(status.unmerged_commits, 1);
    assert!(manager.remove(&w, false).is_err());
    assert!(path.exists(), "nothing removed without force");

    // Once merged, the commit no longer counts.
    git(&project, &["merge", "-q", &w.branch]);
    assert_eq!(manager.status(&w).unwrap().unmerged_commits, 0);

    manager.remove(&w, true).unwrap();
    assert!(!path.exists());
    assert!(!has_branch(&project, &w.branch));
}

#[test]
fn a_folder_deleted_by_hand_is_still_cleaned_up() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    repo(&project);
    let manager = GitWorktrees;
    let w = claude_worktree(&project, "gone");
    std::fs::remove_dir_all(&w.path).unwrap();
    manager.remove(&w, true).unwrap();
    assert!(!has_branch(&project, &w.branch));
}

#[test]
fn outside_git_there_is_nothing_to_isolate() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(GitWorktrees.repo_root(tmp.path()).is_none());
}
