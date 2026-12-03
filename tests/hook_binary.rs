//! End to end: run the real `flowba-hook` executable the way Claude Code does
//! (JSON on stdin) and check what lands in SQLite.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use flowba::application::ports::{AttentionStore, EventStore, SessionStore};
use flowba::domain::{EventId, SessionId, SessionStatus};
use flowba::infrastructure::sqlite::SqliteStore;

fn run_hook(data_dir: &Path, stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_flowba-hook"))
        .env("FLOWBA_DATA_DIR", data_dir)
        .env_remove("FLOWBA_DB")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn flowba-hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn assert_silent_success(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "hook must never fail Claude");
    // stdout of some hooks (SessionStart, UserPromptSubmit) becomes Claude
    // context, so the hook must not print anything.
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn hook_stores_events_sessions_and_attention() {
    let dir = tempfile::tempdir().unwrap();
    for raw in [
        common::session_start("e2e"),
        common::pre_bash("e2e", "t1", "npm i zod"),
        common::permission_request("e2e", "npm i zod"),
        common::prompt("e2e", "hola"),
    ] {
        assert_silent_success(&run_hook(dir.path(), &raw));
    }

    let db = SqliteStore::open(dir.path().join("flowba.db")).unwrap();
    assert_eq!(db.since(EventId(0), 100).unwrap().len(), 4);
    let session = db.get(&SessionId::new("e2e").unwrap()).unwrap().unwrap();
    assert_eq!(session.status, SessionStatus::Active);
    // the prompt after the permission request resolved it
    assert!(db.pending().unwrap().is_empty());
}

#[test]
fn hook_keeps_the_title_and_the_final_message() {
    let dir = tempfile::tempdir().unwrap();
    for raw in [
        common::session_start("dg"),
        common::prompt_titled("dg", "arregla el login", "Login roto"),
        common::stop_with_message("dg", "Quedó arreglado."),
    ] {
        assert_silent_success(&run_hook(dir.path(), &raw));
    }

    let db = SqliteStore::open(dir.path().join("flowba.db")).unwrap();
    let session = db.get(&SessionId::new("dg").unwrap()).unwrap().unwrap();
    assert_eq!(session.digest.title.as_deref(), Some("Login roto"));
    assert_eq!(
        session.digest.last_message.as_deref(),
        Some("Quedó arreglado.")
    );
}

#[test]
fn the_headless_title_call_is_not_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_flowba-hook"))
        .env("FLOWBA_DATA_DIR", dir.path())
        .env_remove("FLOWBA_DB")
        .env("FLOWBA_INTERNAL", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(common::session_start("internal").as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_silent_success(&out);
    assert!(
        !dir.path().join("flowba.db").exists(),
        "nothing recorded for Flowba's own call"
    );
}

#[test]
fn duplicate_delivery_is_stored_once() {
    let dir = tempfile::tempdir().unwrap();
    let raw = common::pre_bash("e2e", "t1", "ls");
    assert_silent_success(&run_hook(dir.path(), &raw));
    assert_silent_success(&run_hook(dir.path(), &raw));
    let db = SqliteStore::open(dir.path().join("flowba.db")).unwrap();
    assert_eq!(db.since(EventId(0), 100).unwrap().len(), 1);
}

#[test]
fn garbage_input_is_logged_and_still_exits_zero() {
    let dir = tempfile::tempdir().unwrap();
    for raw in ["", "not json", r#"{"hook_event_name":"Stop"}"#] {
        assert_silent_success(&run_hook(dir.path(), raw));
    }
    let log = std::fs::read_to_string(dir.path().join("hook.log")).unwrap();
    assert_eq!(log.lines().count(), 3, "{log}");
    assert!(log.contains("session_id"), "{log}");
}

#[test]
fn install_and_uninstall_subcommands_edit_the_given_settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{ "model": "opus" }"#).unwrap();

    let install = Command::new(env!("CARGO_BIN_EXE_flowba-hook"))
        .args(["install", "--no-copy", "--settings"])
        .arg(&settings)
        .env("FLOWBA_DATA_DIR", dir.path())
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(text.contains("flowba-hook"), "{text}");
    assert!(text.contains("\"model\": \"opus\""), "{text}");

    let uninstall = Command::new(env!("CARGO_BIN_EXE_flowba-hook"))
        .args(["uninstall", "--settings"])
        .arg(&settings)
        .output()
        .unwrap();
    assert!(uninstall.status.success());
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(!text.contains("flowba-hook"), "{text}");
}
