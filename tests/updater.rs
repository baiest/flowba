//! Self-update adapters: GitHub's release list, the preferences file, how
//! this copy of Flowba was installed, and the hand-off to the updater process.

use std::ffi::OsString;
use std::path::PathBuf;

use flowba::infrastructure::github_releases::parse_releases;
use flowba::infrastructure::preferences::Preferences;
use flowba::infrastructure::updater::{InstallKind, UpdaterArgs, install_kind};

const RELEASES_JSON: &str = r#"[
  {
    "tag_name": "v0.0.1-beta.3",
    "draft": false,
    "prerelease": true,
    "html_url": "https://github.com/baiest/flowba/releases/tag/v0.0.1-beta.3",
    "assets": [
      {
        "name": "Flowba-0.0.1-beta.3-windows-x64-setup.exe",
        "size": 9000000,
        "browser_download_url": "https://github.com/baiest/flowba/releases/download/v0.0.1-beta.3/Flowba-0.0.1-beta.3-windows-x64-setup.exe",
        "content_type": "application/x-msdownload"
      },
      {
        "name": "SHA256SUMS.txt",
        "size": 400,
        "browser_download_url": "https://github.com/baiest/flowba/releases/download/v0.0.1-beta.3/SHA256SUMS.txt"
      }
    ],
    "body": "notes"
  },
  { "tag_name": "v0.0.1-beta.2", "draft": false, "prerelease": true, "html_url": "x", "assets": [] }
]"#;

#[test]
fn github_release_list_is_parsed() {
    let releases = parse_releases(RELEASES_JSON).unwrap();
    assert_eq!(releases.len(), 2);
    let r = &releases[0];
    assert_eq!(r.tag, "v0.0.1-beta.3");
    assert!(r.prerelease && !r.draft);
    assert_eq!(r.assets.len(), 2);
    assert_eq!(r.assets[0].size, 9_000_000);
    assert!(r.assets[1].url.ends_with("/SHA256SUMS.txt"));

    assert!(parse_releases("{\"message\":\"API rate limit exceeded\"}").is_err());
    assert!(parse_releases("not json").is_err());
}

#[test]
fn new_sessions_reuse_the_last_options_picked() {
    use flowba::domain::SessionOptions;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");

    assert_eq!(
        Preferences::load(&path).session_defaults(),
        SessionOptions::default()
    );

    let picked = SessionOptions {
        model: "sonnet".into(),
        effort: "max".into(),
        mode: "acceptEdits".into(),
    };
    let mut prefs = Preferences::load(&path);
    prefs.set_session_defaults(&picked);
    prefs.save().unwrap();
    assert_eq!(Preferences::load(&path).session_defaults(), picked);

    // A value from another version falls back to the default.
    std::fs::write(
        &path,
        r#"{"session_defaults": {"model": "gpt", "effort": "high", "mode": "yolo"}}"#,
    )
    .unwrap();
    let odd = Preferences::load(&path).session_defaults();
    assert_eq!(odd.model, "");
    assert_eq!(odd.effort, "high");
    assert_eq!(odd.mode, "default");
}

#[test]
fn sessions_get_their_own_branch_unless_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    assert!(Preferences::load(&path).isolate_sessions());
    let mut prefs = Preferences::load(&path);
    prefs.set_isolate_sessions(false);
    prefs.save().unwrap();
    assert!(!Preferences::load(&path).isolate_sessions());
}

#[test]
fn preferences_default_on_and_keep_unknown_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("preferences.json");

    let prefs = Preferences::load(&path);
    assert!(prefs.check_updates(), "on by default");

    // a later version may store other settings (connections, ...)
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"check_updates": true, "connections": {"jira": {}}}"#,
    )
    .unwrap();
    let mut prefs = Preferences::load(&path);
    prefs.set_check_updates(false);
    prefs.save().unwrap();

    let again = Preferences::load(&path);
    assert!(!again.check_updates());
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(
        raw["connections"]["jira"].is_object(),
        "unknown keys survive"
    );

    std::fs::write(&path, "{broken").unwrap();
    assert!(
        Preferences::load(&path).check_updates(),
        "corrupt file → defaults"
    );
}

#[test]
fn install_kind_follows_the_installer_layout() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("Programs").join("Flowba");
    std::fs::create_dir_all(&app).unwrap();
    let exe = app.join("flowba.exe");
    std::fs::write(&exe, "").unwrap();
    assert_eq!(install_kind(&exe), InstallKind::Portable);

    std::fs::write(app.join("unins000.exe"), "").unwrap();
    assert_eq!(
        install_kind(&exe),
        InstallKind::WindowsInstaller {
            app_dir: app.clone()
        }
    );

    let bundle_exe = PathBuf::from("/Applications/Flowba.app/Contents/MacOS/flowba");
    assert_eq!(
        install_kind(&bundle_exe),
        InstallKind::MacBundle {
            bundle: PathBuf::from("/Applications/Flowba.app")
        }
    );
}

#[test]
fn updater_arguments_round_trip() {
    let args = UpdaterArgs {
        installer: PathBuf::from(r"C:\Temp\Flowba setup.exe"),
        wait_for: PathBuf::from(r"C:\Programs\Flowba\flowba.exe"),
        target: PathBuf::from(r"C:\Programs\Flowba"),
    };
    let raw: Vec<OsString> = args.to_args();
    assert_eq!(raw[0], "--apply-update");
    assert_eq!(UpdaterArgs::parse(raw), Some(args));

    assert_eq!(UpdaterArgs::parse(Vec::<OsString>::new()), None);
    assert_eq!(UpdaterArgs::parse(vec![OsString::from("--other")]), None);
    assert_eq!(
        UpdaterArgs::parse(vec![OsString::from("--apply-update")]),
        None
    );
}

#[test]
fn turn_notifications_default_on_after_30_seconds_and_can_be_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");

    let mut prefs = Preferences::load(&path);
    assert!(prefs.notify_finished());
    assert_eq!(prefs.notify_after_secs(), 30);

    prefs.set_notify_finished(false);
    prefs.save().unwrap();
    assert!(!Preferences::load(&path).notify_finished());

    std::fs::write(&path, r#"{"notify_after_secs": 120}"#).unwrap();
    assert_eq!(Preferences::load(&path).notify_after_secs(), 120);
}

#[test]
fn generated_titles_are_on_until_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let mut prefs = Preferences::load(&path);
    assert!(prefs.generate_titles(), "on by default");
    prefs.set_generate_titles(false);
    prefs.save().unwrap();
    assert!(!Preferences::load(&path).generate_titles());
}
