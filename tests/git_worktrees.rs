//! One worktree + branch per session, against real throwaway repositories.

use std::path::Path;
use std::process::Command;

use flowba::application::ports::{WorktreeError, WorktreeManager};
use flowba::infrastructure::git_worktrees::{
    GitWorktrees, branch_slug, is_placeholder, repo_folder, safe_name,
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
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "uno\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "base"]);
}

fn has_branch(repo: &Path, branch: &str) -> bool {
    !git(repo, &["branch", "--list", branch]).trim().is_empty()
}

#[test]
fn a_session_gets_its_own_branch_and_folder_outside_the_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("my app");
    std::fs::create_dir(&project).unwrap();
    repo(&project);
    let parent = tmp.path().join("worktrees");
    let sub = project.join("src");
    std::fs::create_dir(&sub).unwrap();

    let manager = GitWorktrees;
    assert!(manager.repo_root(&sub).is_some(), "found from a subfolder");
    let w = manager.create(&sub, &parent, "20261204-1530").unwrap();

    assert_eq!(w.branch, "flowba/20261204-1530");
    assert_eq!(w.base, "main");
    assert!(Path::new(&w.path).join("a.txt").is_file(), "checked out");
    assert!(
        Path::new(&w.path).starts_with(repo_folder(&parent, &project))
            || w.path.contains("my-app-")
    );
    assert!(has_branch(&project, "flowba/20261204-1530"));
    // The main checkout does not see it as untracked files.
    assert!(git(&project, &["status", "--porcelain"]).trim().is_empty());

    // A second session in the same minute gets another name.
    let again = manager.create(&project, &parent, "20261204-1530").unwrap();
    assert_eq!(again.branch, "flowba/20261204-1530-2");
    assert_ne!(again.path, w.path);
}

#[test]
fn removing_a_clean_worktree_deletes_folder_and_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    std::fs::create_dir(&project).unwrap();
    repo(&project);
    let manager = GitWorktrees;
    let w = manager
        .create(&project, &tmp.path().join("wt"), "clean")
        .unwrap();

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
    std::fs::create_dir(&project).unwrap();
    repo(&project);
    let manager = GitWorktrees;
    let w = manager
        .create(&project, &tmp.path().join("wt"), "work")
        .unwrap();
    let path = Path::new(&w.path);

    // One commit only this branch has, and one file not committed.
    std::fs::write(path.join("b.txt"), "dos\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "work"]);
    std::fs::write(path.join("c.txt"), "tres\n").unwrap();

    let status = manager.status(&w).unwrap();
    assert_eq!(status.dirty_files, 1);
    assert_eq!(status.unmerged_commits, 1);
    assert!(matches!(
        manager.remove(&w, false),
        Err(WorktreeError::Failed(_))
    ));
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
    std::fs::create_dir(&project).unwrap();
    repo(&project);
    let manager = GitWorktrees;
    let w = manager
        .create(&project, &tmp.path().join("wt"), "gone")
        .unwrap();
    std::fs::remove_dir_all(&w.path).unwrap();
    manager.remove(&w, true).unwrap();
    assert!(!has_branch(&project, &w.branch));
}

#[test]
fn outside_git_there_is_nothing_to_isolate() {
    let tmp = tempfile::tempdir().unwrap();
    let manager = GitWorktrees;
    assert!(manager.repo_root(tmp.path()).is_none());
    assert_eq!(
        manager.create(tmp.path(), &tmp.path().join("wt"), "x"),
        Err(WorktreeError::NotARepo)
    );
}

#[test]
fn names_are_safe_for_branches_and_folders() {
    assert_eq!(safe_name("20261204-1530"), "20261204-1530");
    assert_eq!(safe_name("arreglar el login!"), "arreglar-el-login");
    assert_eq!(safe_name("../x"), "x");
    assert_eq!(safe_name("ñ"), "session");
    let a = repo_folder(Path::new("/w"), Path::new("/dev/app"));
    let b = repo_folder(Path::new("/w"), Path::new("/other/app"));
    assert_ne!(a, b, "same name, different repos");
    assert!(a.file_name().unwrap().to_string_lossy().starts_with("app-"));
}

#[test]
fn a_branch_takes_the_name_of_what_the_session_does() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("p");
    std::fs::create_dir(&project).unwrap();
    repo(&project);
    let manager = GitWorktrees;
    let w = manager
        .create(&project, &tmp.path().join("wt"), "20261204-153000")
        .unwrap();
    assert!(is_placeholder(&w.branch));

    let named = manager.rename(&w, "Arreglar el login (móvil)").unwrap();
    assert_eq!(named.branch, "flowba/arreglar-el-login-movil");
    assert_eq!(named.path, w.path, "the folder stays");
    assert!(!is_placeholder(&named.branch));
    assert!(has_branch(&project, "flowba/arreglar-el-login-movil"));
    assert!(!has_branch(&project, &w.branch));
    // Still checked out in its folder.
    let head = git(Path::new(&named.path), &["branch", "--show-current"]);
    assert_eq!(head.trim(), "flowba/arreglar-el-login-movil");

    // Another session with the same title gets its own branch.
    let other = manager
        .create(&project, &tmp.path().join("wt"), "20261204-153001")
        .unwrap();
    let other = manager.rename(&other, "Arreglar el login (móvil)").unwrap();
    assert_eq!(other.branch, "flowba/arreglar-el-login-movil-2");

    // Renaming to the name it already has changes nothing.
    assert_eq!(
        manager.rename(&named, "arreglar el login movil").unwrap(),
        named
    );
}

#[test]
fn branch_names_are_short_readable_slugs() {
    assert_eq!(
        branch_slug("Añadir soporte para PDF"),
        "anadir-soporte-para-pdf"
    );
    assert_eq!(
        branch_slug("  ¿Por qué falla el CI?  "),
        "por-que-falla-el-ci"
    );
    let long = branch_slug("Refactorizar todo el módulo de pagos y facturación electrónica");
    assert!(long.len() <= 40, "{long}");
    assert_eq!(long, "refactorizar-todo-el-modulo-de-pagos-y");
    assert_eq!(branch_slug("!!!"), "");
    assert!(is_placeholder("flowba/20261204-153000"));
    assert!(is_placeholder("flowba/20261204-153000-2"));
    assert!(!is_placeholder("flowba/arreglar-login"));
    assert!(!is_placeholder("main"));
}
