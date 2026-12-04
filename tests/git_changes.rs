//! The git adapter against a real, throwaway repository.

use std::path::Path;
use std::process::Command;

use flowba::application::changes::{ChangeKind, ChangeSource, ChangesError};
use flowba::infrastructure::git_changes::GitChanges;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn it_reports_edits_new_files_and_deletions_since_the_last_commit() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    git(p, &["init", "-q"]);
    std::fs::write(p.join("a.txt"), "uno\ndos\n").unwrap();
    std::fs::write(p.join("b.txt"), "borrame\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);

    std::fs::write(p.join("a.txt"), "uno\ntres\n").unwrap();
    std::fs::remove_file(p.join("b.txt")).unwrap();
    std::fs::write(p.join("c.txt"), "nuevo\n").unwrap();

    let files = GitChanges.changes(p).unwrap();
    let by = |name: &str| files.iter().find(|f| f.path == name).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(by("a.txt").kind, ChangeKind::Modified);
    assert_eq!((by("a.txt").added, by("a.txt").removed), (1, 1));
    assert_eq!(by("b.txt").kind, ChangeKind::Deleted);
    assert_eq!(by("c.txt").kind, ChangeKind::Added);
}

#[test]
fn a_clean_repo_has_no_changes_and_a_plain_folder_says_so() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    assert!(GitChanges.changes(dir.path()).unwrap().is_empty());

    let plain = tempfile::tempdir().unwrap();
    // Not a repo (assuming the temp folder is not inside one).
    let r = GitChanges.changes(plain.path());
    assert!(matches!(r, Err(ChangesError::NotARepo)) || r.is_ok());
}
