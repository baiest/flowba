//! Moving Flowba's data out of AppData: a full copy, once, old folder kept.

use flowba::application::ports::SessionStore;
use flowba::domain::{Session, SessionDigest, SessionId, SessionStatus};
use flowba::infrastructure::data_move::{DataMove, MOVED_NOTE, move_legacy_data};
use flowba::infrastructure::sqlite::SqliteStore;

fn session(id: &str) -> Session {
    Session {
        id: SessionId::new(id).unwrap(),
        cwd: r"C:\dev\api".into(),
        project: "api".into(),
        status: SessionStatus::Done,
        started_at: 1,
        last_event_at: 2,
        ended_at: None,
        digest: SessionDigest::default(),
    }
}

#[test]
fn the_database_and_preferences_move_once_and_the_old_folder_stays() {
    let root = tempfile::tempdir().unwrap();
    let legacy = root.path().join("AppData").join("Flowba");
    let data = root.path().join(".flowba");
    let db = data.join("flowba.db");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(
        legacy.join("preferences.json"),
        r#"{"generate_titles": false}"#,
    )
    .unwrap();

    // Still open while it moves, with its last write in the WAL.
    let old = SqliteStore::open(legacy.join("flowba.db")).unwrap();
    old.save(&session("s1")).unwrap();

    let moved = move_legacy_data(&legacy, &data, &db);
    assert_eq!(
        moved,
        DataMove::Moved {
            from: legacy.clone(),
            to: data.clone()
        }
    );
    let new = SqliteStore::open(&db).unwrap();
    assert!(new.get(&SessionId::new("s1").unwrap()).unwrap().is_some());
    assert!(data.join("preferences.json").is_file());
    assert!(legacy.join("flowba.db").is_file(), "the old copy stays");
    assert!(legacy.join(MOVED_NOTE).is_file());

    // A write that reaches the old copy later never overwrites the new one.
    old.save(&session("s2")).unwrap();
    assert_eq!(move_legacy_data(&legacy, &data, &db), DataMove::NotNeeded);
    assert!(new.get(&SessionId::new("s2").unwrap()).unwrap().is_none());
}

#[test]
fn nothing_to_move_without_an_old_database() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join(".flowba");
    assert_eq!(
        move_legacy_data(&root.path().join("none"), &data, &data.join("flowba.db")),
        DataMove::NotNeeded
    );
    assert!(!data.exists());
}
