use std::collections::HashMap;
use std::path::PathBuf;

use flowba::infrastructure::paths::{
    claude_settings_path, data_dir, db_path, logs_dir, no_project_dir,
};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |key| map.get(key).cloned()
}

#[test]
fn explicit_overrides_win() {
    let e = env(&[
        ("FLOWBA_DB", "/tmp/x.db"),
        ("FLOWBA_DATA_DIR", "/tmp/flowba"),
        ("LOCALAPPDATA", r"C:\Users\dev\AppData\Local"),
        ("HOME", "/home/dev"),
    ]);
    assert_eq!(db_path(&e), PathBuf::from("/tmp/x.db"));
    assert_eq!(data_dir(&e), PathBuf::from("/tmp/flowba"));
}

#[test]
fn db_lives_in_the_data_dir_by_default() {
    let e = env(&[("FLOWBA_DATA_DIR", "/data/flowba")]);
    assert_eq!(db_path(&e), PathBuf::from("/data/flowba").join("flowba.db"));
}

#[test]
fn logs_live_in_the_data_dir() {
    let e = env(&[
        ("FLOWBA_DATA_DIR", "/data/flowba"),
        ("FLOWBA_DB", "/x/y.db"),
    ]);
    assert_eq!(logs_dir(&e), PathBuf::from("/data/flowba").join("logs"));
}

#[cfg(windows)]
#[test]
fn windows_uses_local_app_data() {
    let e = env(&[("LOCALAPPDATA", r"C:\Users\dev\AppData\Local")]);
    assert_eq!(
        data_dir(&e),
        PathBuf::from(r"C:\Users\dev\AppData\Local").join("Flowba")
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_uses_application_support() {
    let e = env(&[("HOME", "/Users/dev")]);
    assert_eq!(
        data_dir(&e),
        PathBuf::from("/Users/dev/Library/Application Support/Flowba")
    );
}

#[test]
fn claude_settings_live_under_the_home_dir() {
    let e = env(&[("USERPROFILE", r"C:\Users\dev"), ("HOME", r"C:\Users\dev")]);
    assert_eq!(
        claude_settings_path(&e),
        Some(
            PathBuf::from(r"C:\Users\dev")
                .join(".claude")
                .join("settings.json")
        )
    );
    assert_eq!(claude_settings_path(env(&[])), None);
}

#[test]
fn sessions_without_a_project_share_one_visible_folder() {
    let e = env(&[("USERPROFILE", r"C:\Users\dev")]);
    assert_eq!(
        no_project_dir(&e),
        Some(
            PathBuf::from(r"C:\Users\dev")
                .join("Flowba")
                .join("Sin proyecto")
        )
    );
    assert_eq!(no_project_dir(env(&[])), None);
}
