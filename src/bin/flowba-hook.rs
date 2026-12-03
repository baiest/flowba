//! `flowba-hook`: the executable Claude Code runs for every hook event.
//!
//! * No arguments: read one JSON payload from stdin and record it. This mode
//!   ALWAYS exits 0 and NEVER writes to stdout (for some events Claude Code
//!   turns stdout into model context). Problems go to `hook.log`.
//! * `install [--settings PATH] [--no-copy]`: register the hook in Claude Code.
//! * `uninstall [--settings PATH]`: remove exactly what install added.
//!
//! This is a composition root: the only place that picks concrete adapters.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use flowba::application::ingest::{IngestHookEvent, IngestOutcome};
use flowba::application::observer::EventBus;
use flowba::application::observers::{AttentionDetector, BlockDetector, SessionTracker};
use flowba::application::ports::Clock;
use flowba::infrastructure::claude_settings::{
    HOOK_EVENTS, hook_command, install_file, uninstall_file,
};
use flowba::infrastructure::clock::SystemClock;
use flowba::infrastructure::paths::{claude_settings_path, data_dir, db_path, system_env};
use flowba::infrastructure::sqlite::SqliteStore;

const LOG_FILE: &str = "hook.log";
const LOG_MAX_BYTES: u64 = 1024 * 1024;

const USAGE: &str = "\
flowba-hook — records Claude Code hook events for Flowba.

USAGE:
    flowba-hook                         read one hook payload from stdin (used by Claude Code)
    flowba-hook install [--settings PATH] [--no-copy]
    flowba-hook uninstall [--settings PATH]

install copies this executable to Flowba's data folder (unless --no-copy) and
adds one hook per event to ~/.claude/settings.json, after backing it up.
Existing hooks and settings are kept. uninstall removes only Flowba's entries.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            run_hook_mode();
            ExitCode::SUCCESS
        }
        Some("install") => cli(install(&args[1..])),
        Some("uninstall") => cli(uninstall(&args[1..])),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown command `{other}`\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

// ---------- Hook mode ----------

fn run_hook_mode() {
    let dir = data_dir(system_env);
    // A panic must not surface as a hook failure in Claude Code.
    let log_dir = dir.clone();
    std::panic::set_hook(Box::new(move |info| {
        log(&log_dir, &format!("panic: {info}"))
    }));
    let result = std::panic::catch_unwind(|| ingest_stdin(&dir));
    if let Ok(Err(message)) = result {
        log(&dir, &message);
    }
}

fn ingest_stdin(dir: &Path) -> Result<(), String> {
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    if raw.trim().is_empty() {
        return Err("empty stdin".into());
    }

    let store = Arc::new(
        SqliteStore::open(db_path(system_env)).map_err(|e| format!("cannot open database: {e}"))?,
    );
    let mut bus = EventBus::new();
    bus.subscribe(Arc::new(SessionTracker::new(store.clone())));
    bus.subscribe(Arc::new(AttentionDetector::new(store.clone())));
    bus.subscribe(Arc::new(BlockDetector::new(store.clone(), store.clone())));
    let ingest = IngestHookEvent::new(store, Arc::new(SystemClock), bus);

    match ingest.execute(&raw).map_err(|e| e.to_string())? {
        IngestOutcome::Duplicate => Ok(()),
        IngestOutcome::Inserted {
            observer_failures, ..
        } => {
            for f in observer_failures {
                log(dir, &format!("observer {} failed: {}", f.observer, f.error));
            }
            Ok(())
        }
    }
}

/// Best effort, one line per problem; rotates once past [`LOG_MAX_BYTES`].
fn log(dir: &Path, message: &str) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(LOG_FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        let _ = std::fs::rename(&path, dir.join(format!("{LOG_FILE}.1")));
    }
    let line = message.replace(['\r', '\n'], " ");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{}\t{line}", SystemClock.now_millis());
    }
}

// ---------- CLI mode ----------

fn cli(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    settings: Option<PathBuf>,
    copy: bool,
}

fn parse_options(args: &[String], allow_no_copy: bool) -> Result<Options, String> {
    let mut options = Options {
        settings: None,
        copy: true,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--settings" => {
                let path = it.next().ok_or("--settings needs a path")?;
                options.settings = Some(PathBuf::from(path));
            }
            "--no-copy" if allow_no_copy => options.copy = false,
            other => return Err(format!("unknown option `{other}`\n\n{USAGE}")),
        }
    }
    Ok(options)
}

fn settings_path(options: &Options) -> Result<PathBuf, String> {
    options
        .settings
        .clone()
        .or_else(|| claude_settings_path(system_env))
        .ok_or_else(|| "cannot find your home folder; pass --settings PATH".to_string())
}

fn install(args: &[String]) -> Result<(), String> {
    let options = parse_options(args, true)?;
    let settings = settings_path(&options)?;
    let current = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;

    let exe = if options.copy {
        install_binary(&current, &data_dir(system_env).join("bin"))?
    } else {
        current
    };

    // Create the database up front so the GUI has something to open.
    let db = db_path(system_env);
    SqliteStore::open(&db).map_err(|e| format!("cannot create database: {e}"))?;

    let outcome = install_file(&settings, &hook_command(&exe), SystemClock.now_millis())
        .map_err(|e| e.to_string())?;

    println!("Flowba hook: {}", exe.display());
    println!("Database:    {}", db.display());
    println!("Settings:    {}", settings.display());
    if outcome.changed {
        println!("Registered for: {}", HOOK_EVENTS.join(", "));
    } else {
        println!("Already installed; nothing changed.");
    }
    if let Some(backup) = outcome.backup {
        println!("Backup:      {}", backup.display());
    }
    println!("Open sessions pick up hooks on their next start.");
    Ok(())
}

/// Copies the hook executable to a stable location so rebuilding Flowba never
/// fights with a hook Claude Code is running.
fn install_binary(current: &Path, bin_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let target = bin_dir.join(current.file_name().ok_or("executable has no file name")?);
    if same_file(current, &target) {
        return Ok(target);
    }
    if std::fs::copy(current, &target).is_err() {
        // Windows cannot overwrite a running executable but can rename it.
        let parked = target.with_extension(format!("old-{}", SystemClock.now_millis()));
        std::fs::rename(&target, &parked).map_err(|e| format!("{}: {e}", target.display()))?;
        std::fs::copy(current, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(target)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn uninstall(args: &[String]) -> Result<(), String> {
    let options = parse_options(args, false)?;
    let settings = settings_path(&options)?;
    let outcome = uninstall_file(&settings, SystemClock.now_millis()).map_err(|e| e.to_string())?;
    if outcome.changed {
        println!("Removed Flowba hooks from {}", settings.display());
    } else {
        println!("No Flowba hooks found in {}", settings.display());
    }
    if let Some(backup) = outcome.backup {
        println!("Backup: {}", backup.display());
    }
    Ok(())
}
