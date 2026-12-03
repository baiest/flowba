//! Self-update flow of the window: a background thread asks GitHub for new
//! versions (at start, every 6 hours, or on "Buscar ahora"), and downloads
//! run on their own thread. Results come back through a channel that the UI
//! timer drains, so the window never blocks on the network.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use flowba::application::update::{
    Platform, Update, UpdateError, UpdateSource, fetch_verified, pick_update,
};
use flowba::infrastructure::desktop;
use flowba::infrastructure::preferences::{PREFERENCES_FILE, Preferences};
use flowba::infrastructure::updater::{self, InstallKind};

use crate::{AppWindow, gui};

const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

enum Msg {
    Checked {
        result: Result<Option<Update>, UpdateError>,
        manual: bool,
    },
    Progress(u64, Option<u64>),
    Ready(PathBuf),
    Failed(String),
}

pub struct UpdateFlow {
    source: Arc<dyn UpdateSource>,
    install: InstallKind,
    data_dir: PathBuf,
    prefs: RefCell<Preferences>,
    offer: RefCell<Option<Update>>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    check_now: Sender<()>,
}

impl UpdateFlow {
    /// Starts the background checker. `data_dir` holds preferences and
    /// downloads.
    pub fn start(source: Arc<dyn UpdateSource>, install: InstallKind, data_dir: &Path) -> Self {
        let prefs_path = data_dir.join(PREFERENCES_FILE);
        let (tx, rx) = channel();
        let (check_now, wake) = channel::<()>();
        spawn_checker(source.clone(), prefs_path.clone(), tx.clone(), wake);
        Self {
            source,
            install,
            data_dir: data_dir.to_path_buf(),
            prefs: RefCell::new(Preferences::load(&prefs_path)),
            offer: RefCell::default(),
            tx,
            rx,
            check_now,
        }
    }

    pub fn checks_enabled(&self) -> bool {
        self.prefs.borrow().check_updates()
    }

    pub fn set_checks_enabled(&self, app: &AppWindow, on: bool) {
        let mut prefs = self.prefs.borrow_mut();
        prefs.set_check_updates(on);
        if let Err(e) = prefs.save() {
            app.set_update_detail(format!("No se pudo guardar la preferencia: {e}").into());
        }
        app.set_check_updates(on);
        if on {
            self.check_now(app);
        }
    }

    pub fn check_now(&self, app: &AppWindow) {
        app.set_update_state("checking".into());
        app.set_update_detail("".into());
        let _ = self.check_now.send(());
    }

    /// "Actualizar": download, verify and hand over to the updater; or open
    /// the release page for copies that cannot update in place.
    pub fn install(&self, app: &AppWindow) {
        let Some(update) = self.offer.borrow().clone() else {
            return;
        };
        if !self.in_place(&update) {
            if let Err(e) = desktop::open_url(&update.page_url) {
                app.set_update_detail(
                    format!(
                        "No se pudo abrir el navegador: {}",
                        gui::es_desktop_error(&e)
                    )
                    .into(),
                );
            }
            return;
        }
        app.set_update_dismissed(false);
        app.set_update_state("downloading".into());
        app.set_update_progress(0.0);
        app.set_update_detail("".into());

        let source = self.source.clone();
        let dir = updater::updates_dir(&self.data_dir).join(&update.version);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut last_percent = u64::MAX;
            let mut progress = |done: u64, total: Option<u64>| {
                let step = match total {
                    Some(t) if t > 0 => done * 100 / t,
                    _ => done / (256 * 1024),
                };
                if step != last_percent {
                    last_percent = step;
                    let _ = tx.send(Msg::Progress(done, total));
                }
            };
            let msg = match fetch_verified(&*source, &update, &dir, &mut progress) {
                Ok(path) => Msg::Ready(path),
                Err(e) => Msg::Failed(gui::es_update_error(&e)),
            };
            let _ = tx.send(msg);
        });
    }

    fn in_place(&self, update: &Update) -> bool {
        self.install.updates_in_place() && update.installer.is_some()
    }

    /// Applies what the threads reported. Called from the UI timer.
    pub fn poll(&self, app: &AppWindow) {
        while let Ok(msg) = self.rx.try_recv() {
            self.handle(app, msg);
        }
    }

    fn handle(&self, app: &AppWindow, msg: Msg) {
        let checked_at = chrono::Local::now().format("%H:%M").to_string();
        match msg {
            Msg::Checked {
                result: Ok(Some(update)),
                ..
            } => {
                let is_new = self
                    .offer
                    .borrow()
                    .as_ref()
                    .is_none_or(|o| o.version != update.version);
                if is_new {
                    app.set_update_dismissed(false);
                }
                app.set_update_state("available".into());
                app.set_update_version(update.version.clone().into());
                app.set_update_in_place(self.in_place(&update));
                app.set_update_detail("".into());
                *self.offer.borrow_mut() = Some(update);
            }
            Msg::Checked {
                result: Ok(None), ..
            } => {
                app.set_update_state("uptodate".into());
                app.set_update_detail(format!("Última comprobación: {checked_at}.").into());
            }
            Msg::Checked {
                result: Err(e),
                manual,
            } => {
                // An automatic check that fails (offline...) keeps any offer.
                if manual || self.offer.borrow().is_none() {
                    app.set_update_state("error".into());
                    app.set_update_detail(gui::es_update_error(&e).into());
                }
            }
            Msg::Progress(done, total) => {
                let (fraction, text) = gui::download_progress(done, total);
                app.set_update_progress(fraction);
                app.set_update_detail(text.into());
            }
            Msg::Ready(installer) => match updater::start_update(&installer, &self.install) {
                Ok(()) => {
                    app.set_update_detail("Instalando y reiniciando Flowba…".into());
                    let _ = slint::quit_event_loop();
                }
                Err(e) => {
                    app.set_update_state("error".into());
                    app.set_update_detail(gui::es_start_update_error(&e).into());
                }
            },
            Msg::Failed(e) => {
                app.set_update_state("error".into());
                app.set_update_detail(e.into());
            }
        }
    }
}

fn spawn_checker(
    source: Arc<dyn UpdateSource>,
    prefs_path: PathBuf,
    tx: Sender<Msg>,
    wake: Receiver<()>,
) {
    // Release testing: pretend to be an older version to see the offer.
    let current = std::env::var("FLOWBA_UPDATE_FROM")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| flowba::VERSION.to_string());
    std::thread::spawn(move || {
        let mut manual = false;
        loop {
            if manual || Preferences::load(&prefs_path).check_updates() {
                let result = source
                    .releases()
                    .map(|r| pick_update(&current, &r, Platform::current()));
                if tx.send(Msg::Checked { result, manual }).is_err() {
                    return;
                }
            }
            manual = match wake.recv_timeout(CHECK_EVERY) {
                Ok(()) => true,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
    });
}
