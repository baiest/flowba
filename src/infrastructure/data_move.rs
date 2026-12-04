//! One-time move of Flowba's data out of `%LOCALAPPDATA%\Flowba` (see
//! [`super::paths::legacy_data_dir`] for why). Nothing is deleted: the old
//! folder stays as a backup, with a note saying where the data went.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;

/// Left in the old folder after the move.
pub const MOVED_NOTE: &str = "MOVED.txt";
const DB_FILE: &str = "flowba.db";
const PREFERENCES_FILE: &str = "preferences.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataMove {
    /// Already moved, or nothing to move.
    NotNeeded,
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    /// The old data stays where it was and is still the only copy.
    Failed(String),
}

/// Copies the database (one consistent copy, write-ahead log included) and
/// the preferences from `legacy` into `data`, when `db` does not exist yet.
pub fn move_legacy_data(legacy: &Path, data: &Path, db: &Path) -> DataMove {
    let old_db = legacy.join(DB_FILE);
    if db.exists() || !old_db.is_file() {
        return DataMove::NotNeeded;
    }
    match copy(legacy, &old_db, data, db) {
        Ok(()) => DataMove::Moved {
            from: legacy.to_path_buf(),
            to: data.to_path_buf(),
        },
        Err(e) => DataMove::Failed(e),
    }
}

fn copy(legacy: &Path, old_db: &Path, data: &Path, db: &Path) -> Result<(), String> {
    let parent = db.parent().unwrap_or(data);
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    // Written aside and renamed, so a failed copy never looks like a database.
    let partial = db.with_extension("db.moving");
    let _ = std::fs::remove_file(&partial);
    let conn = Connection::open(old_db).map_err(|e| format!("{}: {e}", old_db.display()))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.execute("VACUUM INTO ?1", [partial.to_string_lossy()])
        .map_err(|e| format!("copying {}: {e}", old_db.display()))?;
    drop(conn);
    std::fs::rename(&partial, db).map_err(|e| format!("{}: {e}", db.display()))?;

    let old_prefs = legacy.join(PREFERENCES_FILE);
    let prefs = data.join(PREFERENCES_FILE);
    if old_prefs.is_file() && !prefs.exists() {
        std::fs::copy(&old_prefs, &prefs).map_err(|e| format!("{}: {e}", prefs.display()))?;
    }
    // Best effort: only a courtesy for whoever opens the old folder.
    let _ = std::fs::write(
        legacy.join(MOVED_NOTE),
        format!(
            "Flowba now keeps its data in {}.\r\n\
             This folder is the copy from before the move; you can delete it.\r\n",
            data.display()
        ),
    );
    Ok(())
}
