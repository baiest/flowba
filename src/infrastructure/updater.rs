//! Applying a downloaded update. Flowba cannot replace itself while it runs,
//! so it copies its own executable next to the installer and starts that copy
//! with `--apply-update`; the copy waits for Flowba to exit, installs the new
//! version and opens it again.
//!
//! * Windows (installed with the setup): runs the Inno Setup installer
//!   silently over the existing install; history and settings are kept.
//! * macOS (Flowba.app): mounts the .dmg and swaps the app bundle.
//! * Anything else (portable zip, a build from source): not updated in place;
//!   the app offers the download page instead.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const APPLY_FLAG: &str = "--apply-update";
const WAIT_FOR_EXIT: Duration = Duration::from_secs(60);
pub const UPDATES_DIR: &str = "updates";
const LOG_FILE: &str = "update.log";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    WindowsInstaller { app_dir: PathBuf },
    MacBundle { bundle: PathBuf },
    Portable,
}

impl InstallKind {
    pub fn updates_in_place(&self) -> bool {
        !matches!(self, Self::Portable)
    }

    fn target(&self) -> Option<&Path> {
        match self {
            Self::WindowsInstaller { app_dir } => Some(app_dir),
            Self::MacBundle { bundle } => Some(bundle),
            Self::Portable => None,
        }
    }
}

/// How the running executable was installed.
pub fn install_kind(exe: &Path) -> InstallKind {
    // …/Flowba.app/Contents/MacOS/flowba
    let macos = exe.parent();
    let contents = macos.and_then(Path::parent);
    let bundle = contents.and_then(Path::parent);
    if let (Some(macos), Some(contents), Some(bundle)) = (macos, contents, bundle)
        && macos.file_name().is_some_and(|n| n == "MacOS")
        && contents.file_name().is_some_and(|n| n == "Contents")
        && bundle.extension().is_some_and(|e| e == "app")
    {
        return InstallKind::MacBundle {
            bundle: bundle.to_path_buf(),
        };
    }
    // Inno Setup leaves its uninstaller next to the app.
    if let Some(dir) = exe.parent()
        && dir.join("unins000.exe").is_file()
    {
        return InstallKind::WindowsInstaller {
            app_dir: dir.to_path_buf(),
        };
    }
    InstallKind::Portable
}

/// What the updater process is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdaterArgs {
    /// Verified setup.exe or .dmg.
    pub installer: PathBuf,
    /// The Flowba executable that must exit first.
    pub wait_for: PathBuf,
    /// Install folder (Windows) or app bundle (macOS).
    pub target: PathBuf,
}

impl UpdaterArgs {
    pub fn to_args(&self) -> Vec<OsString> {
        vec![
            APPLY_FLAG.into(),
            self.installer.clone().into(),
            self.wait_for.clone().into(),
            self.target.clone().into(),
        ]
    }

    /// `Some` only for `--apply-update <installer> <wait-for> <target>`.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let mut args = args.into_iter();
        if args.next()? != APPLY_FLAG {
            return None;
        }
        let args = Self {
            installer: args.next()?.into(),
            wait_for: args.next()?.into(),
            target: args.next()?.into(),
        };
        Some(args)
    }
}

/// Where updates are downloaded; cleared on the next start.
pub fn updates_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(UPDATES_DIR)
}

/// Leftovers of a finished update (installer, updater copy).
pub fn clean_updates(data_dir: &Path) {
    let _ = std::fs::remove_dir_all(updates_dir(data_dir));
}

/// Starts the updater for `installer`. The caller must quit right after.
pub fn start_update(installer: &Path, kind: &InstallKind) -> Result<(), String> {
    let target = kind
        .target()
        .ok_or("esta copia de Flowba no se instaló con el instalador")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = installer.parent().ok_or("carpeta de descarga no válida")?;
    let updater = dir.join(if cfg!(windows) {
        "flowba-updater.exe"
    } else {
        "flowba-updater"
    });
    std::fs::copy(&exe, &updater)
        .map_err(|e| format!("no se pudo preparar la actualización: {e}"))?;
    let args = UpdaterArgs {
        installer: installer.to_path_buf(),
        wait_for: exe,
        target: target.to_path_buf(),
    };
    Command::new(&updater)
        .args(args.to_args())
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("no se pudo iniciar la actualización: {e}"))
}

/// Entry point of the updater process. Always tries to reopen Flowba, new or
/// old, so a failed update never leaves the user without the app.
pub fn run(args: &UpdaterArgs) {
    let log_path = args
        .installer
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|data| data.join(LOG_FILE));
    let log = |line: &str| {
        if let Some(path) = &log_path
            && let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(f, "{} {line}", chrono::Local::now().to_rfc3339());
        }
    };

    log(&format!(
        "updating {} from {}",
        args.target.display(),
        args.installer.display()
    ));
    if !wait_until_exited(&args.wait_for) {
        log("Flowba did not exit; updating anyway");
    }
    let result = apply(args);
    match &result {
        Ok(()) => log("update installed"),
        Err(e) => log(&format!("update failed: {e}")),
    }
    if let Err(e) = relaunch(&args.target) {
        log(&format!("could not reopen Flowba: {e}"));
    }
}

#[cfg(windows)]
fn wait_until_exited(exe: &Path) -> bool {
    // A running executable cannot be opened for writing.
    let start = Instant::now();
    while start.elapsed() < WAIT_FOR_EXIT {
        if std::fs::OpenOptions::new().write(true).open(exe).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

#[cfg(not(windows))]
fn wait_until_exited(exe: &Path) -> bool {
    // The old process's command line is exactly its path.
    let start = Instant::now();
    while start.elapsed() < WAIT_FOR_EXIT {
        let running = Command::new("pgrep")
            .args(["-x", "-f"])
            .arg(exe)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !running {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

fn run_checked(cmd: &mut Command) -> Result<(), String> {
    let status = cmd.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} terminó con {status}"))
    }
}

#[cfg(windows)]
fn apply(args: &UpdaterArgs) -> Result<(), String> {
    // Same AppId: Inno Setup reuses the existing folder and keeps the data.
    run_checked(Command::new(&args.installer).args([
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "/SP-",
    ]))
}

#[cfg(target_os = "macos")]
fn apply(args: &UpdaterArgs) -> Result<(), String> {
    let bundle = &args.target;
    let parent = bundle.parent().ok_or("ruta de la app no válida")?;
    let name = bundle.file_name().ok_or("ruta de la app no válida")?;
    let mount = args.installer.with_extension("mnt");
    let staged = parent.join(format!("{}.new", name.to_string_lossy()));
    let old = parent.join(format!("{}.old", name.to_string_lossy()));

    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    run_checked(
        Command::new("hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(&args.installer),
    )?;
    let copied = (|| {
        let _ = std::fs::remove_dir_all(&staged);
        run_checked(
            Command::new("ditto")
                .arg(mount.join("Flowba.app"))
                .arg(&staged),
        )
    })();
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount)
        .status();
    copied?;

    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(bundle, &old).map_err(|e| format!("no se pudo mover la app: {e}"))?;
    if let Err(e) = std::fs::rename(&staged, bundle) {
        let _ = std::fs::rename(&old, bundle);
        return Err(format!("no se pudo instalar la app nueva: {e}"));
    }
    let _ = std::fs::remove_dir_all(&old);
    let _ = Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(bundle)
        .status();
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn apply(_args: &UpdaterArgs) -> Result<(), String> {
    Err("actualizar no está soportado en este sistema".into())
}

#[cfg(windows)]
fn relaunch(target: &Path) -> Result<(), String> {
    Command::new(target.join("flowba.exe"))
        .current_dir(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn relaunch(target: &Path) -> Result<(), String> {
    run_checked(Command::new("open").arg(target))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn relaunch(_target: &Path) -> Result<(), String> {
    Ok(())
}
