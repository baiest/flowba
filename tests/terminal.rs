//! Opening Claude Code in a terminal from Flowba: the command lines must be
//! exact and must never let a stored value inject shell commands.

use std::path::PathBuf;

use flowba::infrastructure::terminal::{
    ClaudeLaunch, LaunchError, claude_command_line, find_program, macos_osascript,
    shell_single_quote, with_fallback_dirs,
};

#[test]
fn new_and_resume_command_lines() {
    assert_eq!(claude_command_line(&ClaudeLaunch::New).unwrap(), "claude");
    assert_eq!(
        claude_command_line(&ClaudeLaunch::Resume(
            "1be0b3bf-b190-49a4-9e7c-558504843d43".into()
        ))
        .unwrap(),
        "claude --resume 1be0b3bf-b190-49a4-9e7c-558504843d43"
    );
}

#[test]
fn session_ids_that_could_inject_commands_are_rejected() {
    for bad in [
        "",
        "abc def",
        "x&calc",
        "a;rm -rf ~",
        "$(id)",
        "a\"b",
        "a|b",
        "../x",
    ] {
        assert_eq!(
            claude_command_line(&ClaudeLaunch::Resume(bad.into())),
            Err(LaunchError::InvalidSessionId(bad.into())),
            "{bad:?}"
        );
    }
}

#[test]
fn shell_quoting_survives_spaces_and_quotes() {
    assert_eq!(shell_single_quote("/Users/me/my app"), "'/Users/me/my app'");
    assert_eq!(shell_single_quote("it's"), r"'it'\''s'");
}

#[test]
fn macos_script_cds_into_the_folder_and_runs_claude() {
    let script = macos_osascript("/Users/me/Ticket \"X\"/app", "claude --resume abc");
    assert_eq!(
        script,
        r#"tell application "Terminal"
    activate
    do script "cd '/Users/me/Ticket \"X\"/app' && claude --resume abc"
end tell"#
    );
}

#[test]
fn programs_are_found_on_path_with_windows_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("claude.cmd"), "").unwrap();

    let path = std::env::join_paths([&a, &b]).unwrap();
    let found = find_program("claude", &path, Some(".COM;.EXE;.CMD"));
    assert_eq!(found, Some(b.join("claude.cmd")));

    // without PATHEXT (macOS/Linux) the bare name is looked up
    std::fs::write(a.join("claude"), "").unwrap();
    assert_eq!(find_program("claude", &path, None), Some(a.join("claude")));

    assert_eq!(find_program("nope", &path, Some(".EXE")), None::<PathBuf>);
}

#[test]
fn fallback_dirs_find_a_claude_the_app_path_misses() {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("claude"), "").unwrap();

    let bare = std::ffi::OsString::from("");
    assert_eq!(find_program("claude", &bare, None), None);

    let path = with_fallback_dirs(&bare, Some(home.path()));
    assert_eq!(
        find_program("claude", &path, None),
        Some(bin.join("claude"))
    );

    // already on PATH: not listed twice
    let again = with_fallback_dirs(&path, Some(home.path()));
    assert_eq!(
        std::env::split_paths(&again).count(),
        std::env::split_paths(&path).count()
    );
}
