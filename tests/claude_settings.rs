//! Installing Flowba's hooks must never clobber the user's Claude Code config.

use serde_json::{Value, json};

use flowba::infrastructure::claude_settings::{
    HOOK_EVENTS, Registration, SettingsError, hook_command, install_file, install_hooks,
    is_flowba_command, registration, uninstall_file, uninstall_hooks,
};

const CMD: &str = "\"C:/Users/dev/AppData/Local/Flowba/bin/flowba-hook.exe\"";
const T: i64 = 1_764_758_400_000;

/// The shape of the user's real settings: other keys plus existing hooks.
fn user_settings() -> Value {
    json!({
        "model": "opus",
        "hooks": {
            "PreToolUse": [
                { "matcher": "Grep|Glob", "hooks": [
                    { "type": "command", "command": "cmd.exe /c gate.cmd", "timeout": 5 }
                ]}
            ],
            "SessionStart": [
                { "matcher": "startup", "hooks": [
                    { "type": "command", "command": "cmd.exe /c reminder.cmd", "timeout": 5 }
                ]}
            ]
        },
        "statusLine": { "type": "command", "command": "status.sh" },
        "zLast": true
    })
}

fn flowba_entries(settings: &Value, event: &str) -> usize {
    settings["hooks"][event]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .flat_map(|g| g["hooks"].as_array().into_iter().flatten())
                .filter(|h| h["command"].as_str().is_some_and(is_flowba_command))
                .count()
        })
        .unwrap_or(0)
}

fn all_commands(settings: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for groups in settings["hooks"].as_object().unwrap().values() {
        for g in groups.as_array().unwrap() {
            for h in g["hooks"].as_array().unwrap() {
                out.push(h["command"].as_str().unwrap().to_string());
            }
        }
    }
    out
}

#[test]
fn hook_command_quotes_the_path_with_forward_slashes() {
    let cmd = hook_command(std::path::Path::new(
        r"C:\Users\dev\AppData\Local\Flowba\bin\flowba-hook.exe",
    ));
    assert_eq!(cmd, CMD);
    assert!(is_flowba_command(&cmd));
    assert!(!is_flowba_command("cmd.exe /c gate.cmd"));
}

#[test]
fn install_into_empty_settings_registers_every_event() {
    let mut s = json!({});
    let report = install_hooks(&mut s, CMD).unwrap();
    assert_eq!(report.added, HOOK_EVENTS.len());
    for event in HOOK_EVENTS {
        assert_eq!(flowba_entries(&s, event), 1, "{event}");
        let hook = &s["hooks"][event][0]["hooks"][0];
        assert_eq!(hook["type"], "command");
        assert_eq!(hook["command"], CMD);
        assert!(hook["timeout"].as_u64().unwrap() > 0);
    }
}

#[test]
fn install_keeps_existing_hooks_and_key_order() {
    let mut s = user_settings();
    let before = all_commands(&s);
    install_hooks(&mut s, CMD).unwrap();

    for cmd in &before {
        assert!(all_commands(&s).contains(cmd), "lost {cmd}");
    }
    // the user's PreToolUse group stays first and untouched
    assert_eq!(
        s["hooks"]["PreToolUse"][0],
        user_settings()["hooks"]["PreToolUse"][0]
    );
    assert_eq!(flowba_entries(&s, "PreToolUse"), 1);
    // top-level keys keep their original order
    let keys: Vec<_> = s.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["model", "hooks", "statusLine", "zLast"]);
}

#[test]
fn install_is_idempotent_and_updates_a_moved_executable() {
    let mut s = user_settings();
    install_hooks(&mut s, CMD).unwrap();
    let once = s.clone();

    let again = install_hooks(&mut s, CMD).unwrap();
    assert_eq!(again.added, 0);
    assert_eq!(again.updated, 0);
    assert_eq!(again.unchanged, HOOK_EVENTS.len());
    assert_eq!(s, once);

    let moved = "\"D:/tools/flowba-hook.exe\"";
    let report = install_hooks(&mut s, moved).unwrap();
    assert_eq!(report.updated, HOOK_EVENTS.len());
    for event in HOOK_EVENTS {
        assert_eq!(flowba_entries(&s, event), 1, "{event}");
    }
    assert!(all_commands(&s).iter().any(|c| c == moved));
    assert!(!all_commands(&s).iter().any(|c| c == CMD));
}

#[test]
fn uninstall_removes_only_flowba_entries() {
    let mut s = user_settings();
    install_hooks(&mut s, CMD).unwrap();
    let report = uninstall_hooks(&mut s).unwrap();
    assert_eq!(report.removed, HOOK_EVENTS.len());
    assert_eq!(s, user_settings(), "settings must be exactly as before");
}

#[test]
fn uninstall_without_flowba_changes_nothing() {
    let mut s = user_settings();
    assert_eq!(uninstall_hooks(&mut s).unwrap().removed, 0);
    assert_eq!(s, user_settings());

    let mut empty = json!({ "model": "opus" });
    assert_eq!(uninstall_hooks(&mut empty).unwrap().removed, 0);
    assert_eq!(empty, json!({ "model": "opus" }));
}

#[test]
fn unexpected_shapes_are_refused_not_overwritten() {
    for bad in [
        json!({ "hooks": "nope" }),
        json!({ "hooks": { "PreToolUse": {} } }),
        json!([1, 2, 3]),
    ] {
        let mut s = bad.clone();
        assert!(matches!(
            install_hooks(&mut s, CMD),
            Err(SettingsError::UnexpectedShape(_))
        ));
        assert_eq!(s, bad);
    }
}

// ---------- File level ----------

#[test]
fn install_file_backs_up_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let original = serde_json::to_string_pretty(&user_settings()).unwrap();
    std::fs::write(&path, &original).unwrap();

    let outcome = install_file(&path, CMD, T).unwrap();
    let backup = outcome.backup.expect("backup expected");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
    assert!(
        backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("flowba-bak")
    );

    let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(flowba_entries(&written, "Stop"), 1);
    assert_eq!(written["model"], "opus");

    // a second install changes nothing, so no new backup and no rewrite
    let again = install_file(&path, CMD, T + 1).unwrap();
    assert!(again.backup.is_none());
    assert!(!again.changed);

    // uninstall restores the original content (modulo formatting)
    let removed = uninstall_file(&path, T + 2).unwrap();
    assert!(removed.changed);
    let restored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(restored, user_settings());
}

#[test]
fn install_file_creates_missing_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".claude").join("settings.json");
    let outcome = install_file(&path, CMD, T).unwrap();
    assert!(outcome.changed);
    assert!(outcome.backup.is_none(), "nothing to back up");
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(flowba_entries(&written, "PreToolUse"), 1);
}

#[test]
fn invalid_json_file_is_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{ not json").unwrap();
    assert!(matches!(
        install_file(&path, CMD, T),
        Err(SettingsError::InvalidJson(_))
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no backup"
    );
}

#[test]
fn registration_tells_absent_stale_and_current_apart() {
    let mut s = user_settings();
    assert_eq!(registration(&s, CMD), Registration::Absent);

    install_hooks(&mut s, CMD).unwrap();
    assert_eq!(registration(&s, CMD), Registration::Current);

    // registered, but pointing at another executable
    assert_eq!(
        registration(&s, "\"D:/old/flowba-hook.exe\""),
        Registration::Stale
    );

    // one event lost its hook
    s["hooks"]["Stop"] = json!([]);
    assert_eq!(registration(&s, CMD), Registration::Stale);

    assert_eq!(
        registration(&json!("not an object"), CMD),
        Registration::Absent
    );
}
