//! Connecting Flowba to Claude Code from the app: copy the hook, create the
//! database, register in settings.json, and tell whether that is up to date.

use std::fs;
use std::path::{Path, PathBuf};

use flowba::infrastructure::claude_settings::hook_command;
use flowba::infrastructure::hook_setup::{HOOK_EXE, HookSetup, HookState};

const T: i64 = 1_764_758_400_000;

fn setup(root: &Path) -> HookSetup {
    HookSetup {
        settings: root.join("home").join(".claude").join("settings.json"),
        data_dir: root.join("data"),
        db: root.join("data").join("flowba.db"),
    }
}

/// Stands in for the `flowba-hook` executable shipped next to the app.
fn shipped_hook(root: &Path, content: &str) -> PathBuf {
    let dir = root.join("app");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(HOOK_EXE);
    fs::write(&path, content).unwrap();
    path
}

#[test]
fn a_fresh_machine_is_not_connected() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(setup(root.path()).state().unwrap(), HookState::NotConnected);
}

#[test]
fn connect_copies_the_hook_registers_it_and_creates_the_database() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    let source = shipped_hook(root.path(), "hook v1");

    let outcome = s.connect(&source, T).unwrap();

    let installed = s.installed_hook();
    assert_eq!(installed, s.data_dir.join("bin").join(HOOK_EXE));
    assert_eq!(fs::read_to_string(&installed).unwrap(), "hook v1");
    assert!(s.db.exists(), "the app needs a database to open");
    let settings = fs::read_to_string(&s.settings).unwrap();
    let command = serde_json::to_string(&hook_command(&installed)).unwrap();
    assert!(
        settings.contains(&command[1..command.len() - 1]),
        "{settings}"
    );
    assert!(outcome.settings_changed);
    assert_eq!(
        outcome.backup, None,
        "there was no settings file to back up"
    );
    assert_eq!(s.state().unwrap(), HookState::Connected);
}

#[test]
fn connect_keeps_existing_settings_and_backs_them_up() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    fs::create_dir_all(s.settings.parent().unwrap()).unwrap();
    fs::write(&s.settings, r#"{"model":"opus"}"#).unwrap();

    let outcome = s.connect(&shipped_hook(root.path(), "hook"), T).unwrap();

    let backup = outcome.backup.expect("backup before writing");
    assert_eq!(fs::read_to_string(backup).unwrap(), r#"{"model":"opus"}"#);
    let after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&s.settings).unwrap()).unwrap();
    assert_eq!(after["model"], "opus");
}

#[test]
fn a_hook_from_another_version_is_outdated_until_reconnected() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    let source = shipped_hook(root.path(), "hook");
    s.connect(&source, T).unwrap();

    // what an older Flowba left behind
    fs::write(s.data_dir.join("bin").join("flowba-hook.version"), "0.0.0").unwrap();
    assert_eq!(s.state().unwrap(), HookState::Outdated);

    // installs before versioning existed have no version file at all
    fs::remove_file(s.data_dir.join("bin").join("flowba-hook.version")).unwrap();
    assert_eq!(s.state().unwrap(), HookState::Outdated);

    s.connect(&source, T + 1).unwrap();
    assert_eq!(s.state().unwrap(), HookState::Connected);
}

#[test]
fn a_missing_hook_executable_is_outdated() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    s.connect(&shipped_hook(root.path(), "hook"), T).unwrap();
    fs::remove_file(s.installed_hook()).unwrap();
    assert_eq!(s.state().unwrap(), HookState::Outdated);
}

#[test]
fn disconnect_removes_only_flowba_and_the_state_follows() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    fs::create_dir_all(s.settings.parent().unwrap()).unwrap();
    fs::write(&s.settings, r#"{"model":"opus"}"#).unwrap();
    s.connect(&shipped_hook(root.path(), "hook"), T).unwrap();

    s.disconnect(T + 1).unwrap();

    assert_eq!(s.state().unwrap(), HookState::NotConnected);
    let after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&s.settings).unwrap()).unwrap();
    assert_eq!(after, serde_json::json!({ "model": "opus" }));
}

#[test]
fn connect_without_the_shipped_hook_fails_and_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    let missing = root.path().join("app").join(HOOK_EXE);

    assert!(s.connect(&missing, T).is_err());
    assert!(!s.settings.exists());
}

#[test]
fn invalid_settings_are_reported_and_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let s = setup(root.path());
    fs::create_dir_all(s.settings.parent().unwrap()).unwrap();
    fs::write(&s.settings, "{ oops").unwrap();

    assert!(s.state().is_err());
    assert!(s.connect(&shipped_hook(root.path(), "hook"), T).is_err());
    assert_eq!(fs::read_to_string(&s.settings).unwrap(), "{ oops");
}
