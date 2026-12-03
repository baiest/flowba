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
use flowba::application::observers::{
    AttentionDetector, BlockDetector, DigestRecorder, SessionTracker,
};
use flowba::application::ports::Clock;
use flowba::infrastructure::claude_settings::HOOK_EVENTS;
use flowba::infrastructure::clock::SystemClock;
use flowba::infrastructure::hook_setup::{HookSetup, HookState};
use flowba::infrastructure::paths::{data_dir, db_path, system_env};
use flowba::infrastructure::sqlite::SqliteStore;

const LOG_FILE: &str = "hook.log";
const LOG_MAX_BYTES: u64 = 1024 * 1024;

const USAGE: &str = "\
flowba-hook — records Claude Code hook events for Flowba.

USAGE:
    flowba-hook                         read one hook payload from stdin (used by Claude Code)
    flowba-hook install [--settings PATH] [--no-copy]
    flowba-hook uninstall [--settings PATH]
    flowba-hook --version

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
        Some("-V" | "--version") => {
            println!("flowba-hook {}", flowba::VERSION);
            ExitCode::SUCCESS
        }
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
    // The headless call Flowba makes to name sessions is not a session.
    if std::env::var_os(flowba::infrastructure::claude_titles::INTERNAL_ENV).is_some() {
        return;
    }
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
    bus.subscribe(Arc::new(DigestRecorder::new(store.clone())));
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

fn setup(options: &Options) -> Result<HookSetup, String> {
    let mut setup = HookSetup::from_env(system_env)
        .ok_or("cannot find your home folder; pass --settings PATH")?;
    if let Some(settings) = &options.settings {
        setup.settings = settings.clone();
    }
    Ok(setup)
}

fn install(args: &[String]) -> Result<(), String> {
    let options = parse_options(args, true)?;
    let setup = setup(&options)?;
    let current = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let now = SystemClock.now_millis();

    let outcome = if options.copy {
        setup.connect(&current, now).map_err(|e| e.to_string())?
    } else {
        setup
            .connect_in_place(&current, now)
            .map_err(|e| e.to_string())?
    };

    println!("Flowba hook: {}", outcome.hook.display());
    println!("Database:    {}", setup.db.display());
    println!("Settings:    {}", setup.settings.display());
    if outcome.settings_changed {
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

fn uninstall(args: &[String]) -> Result<(), String> {
    let options = parse_options(args, false)?;
    let setup = setup(&options)?;
    let had_hooks = setup.state().map_err(|e| e.to_string())? != HookState::NotConnected;
    let backup = setup
        .disconnect(SystemClock.now_millis())
        .map_err(|e| e.to_string())?;
    if had_hooks {
        println!("Removed Flowba hooks from {}", setup.settings.display());
    } else {
        println!("No Flowba hooks found in {}", setup.settings.display());
    }
    if let Some(backup) = backup {
        println!("Backup: {}", backup.display());
    }
    Ok(())
}
