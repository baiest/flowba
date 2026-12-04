use flowba::infrastructure::error_log::{
    ErrorLog, PreviousRun, RUNNING_MARKER, begin_run, end_run, panic_message, panic_report,
    panic_summary, record_panic,
};

#[test]
fn entries_are_timestamped_and_multiline_entries_stay_together() {
    let dir = tempfile::tempdir().unwrap();
    let log = ErrorLog::new(dir.path().join("logs").join("flowba.log"));
    log.append("first");
    log.append("second\nmore detail\r\nand more");

    let text = std::fs::read_to_string(log.path()).unwrap();
    let entries: Vec<&str> = text.lines().filter(|l| !l.starts_with('\t')).collect();
    assert_eq!(entries.len(), 2, "{text}");
    assert!(entries[0].ends_with("\tfirst"), "{text}");
    assert!(
        text.contains("\tsecond\n\tmore detail\n\tand more\n"),
        "{text}"
    );
}

#[test]
fn a_full_log_is_rotated_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.log");
    let log = ErrorLog::with_max_bytes(&path, 50);
    log.append(&"x".repeat(80));
    log.append("after rotation");

    let rotated = std::fs::read_to_string(dir.path().join("app.log.1")).unwrap();
    let current = std::fs::read_to_string(&path).unwrap();
    assert!(rotated.contains(&"x".repeat(80)));
    assert!(current.contains("after rotation"));
    assert!(!current.contains('x'));
}

#[test]
fn a_run_that_did_not_close_is_noticed_next_time() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(begin_run(dir.path()), PreviousRun::Clean, "first run ever");
    assert!(dir.path().join(RUNNING_MARKER).exists());
    end_run(dir.path());
    assert!(!dir.path().join(RUNNING_MARKER).exists());

    assert_eq!(begin_run(dir.path()), PreviousRun::Clean, "closed cleanly");
    // No end_run and no panic: killed from outside.
    assert_eq!(begin_run(dir.path()), PreviousRun::Vanished);
    assert!(PreviousRun::Vanished.crashed());
}

#[test]
fn a_panic_is_named_on_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    begin_run(dir.path());
    let summary = panic_summary("index out of bounds\nmore", Some("src/main.rs:10:5"));
    assert_eq!(summary, "index out of bounds (src/main.rs:10:5)");
    record_panic(dir.path(), &summary);

    assert_eq!(
        begin_run(dir.path()),
        PreviousRun::Panicked("index out of bounds (src/main.rs:10:5)".into())
    );
    // The new run starts with a fresh marker.
    assert_eq!(begin_run(dir.path()), PreviousRun::Vanished);
}

#[test]
fn panic_reports_name_the_thread_place_and_trace() {
    let report = panic_report(
        Some("main"),
        "index out of bounds",
        Some("src/main.rs:10:5".into()),
        Some("   0: flowba::main\n"),
    );
    assert!(report.starts_with("PANIC in thread 'main': index out of bounds"));
    assert!(report.contains("\nat src/main.rs:10:5"));
    assert!(report.contains("backtrace:\n   0: flowba::main"));

    let bare = panic_report(None, "boom", None, Some("  "));
    assert_eq!(bare, "PANIC in thread '<unnamed>': boom");
}

#[test]
fn panic_payloads_become_text() {
    let caught = std::panic::catch_unwind(|| panic!("with {}", "format")).unwrap_err();
    assert_eq!(panic_message(&*caught), "with format");
    let caught = std::panic::catch_unwind(|| std::panic::panic_any(42)).unwrap_err();
    assert_eq!(panic_message(&*caught), "<non-text panic payload>");
}
