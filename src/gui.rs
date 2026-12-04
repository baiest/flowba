//! Translates application projections (timeline, sessions, attention) into
//! Slint rows, and applies new rows to list models with minimal churn so
//! cards keep their state and only new ones animate in. Reads no store.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use flowba::application::overview::{Need, SessionCard, display_title, short_id};
use flowba::application::plan::Step;
use flowba::application::ports::PrError;
use flowba::application::ports::{HostError, WorktreeError};
use flowba::application::pull_requests::{Checks, PrState, PullRequest, Review};
use flowba::application::timeline::{EntryKind, EntryStatus, Timeline, TimelineEntry};
use flowba::application::update::UpdateError;
use flowba::application::view::{SyncPlan, clock_hms, sync_plan};
use flowba::domain::{
    AttentionItem, AttentionKind, Session, SessionId, SessionStatus, Worktree, WorktreeStatus,
};
use flowba::infrastructure::claude_settings::SettingsError;
use flowba::infrastructure::data_move::DataMove;
use flowba::infrastructure::desktop::DesktopError;
use flowba::infrastructure::error_log::PreviousRun;
use flowba::infrastructure::hook_setup::HookError;
use flowba::infrastructure::terminal::{ClaudeLaunch, LaunchError, claude_command_line};
use flowba::infrastructure::updater::StartUpdateError;
use slint::{Model, VecModel};

use crate::{
    AttentionRow, ChangeFile, DiffRow, FolderRow, PlanStep, PrRow, SidebarRow, SubagentRow,
    TimelineRow,
};
use flowba::application::changes::{ChangeKind, ChangesError, FileChange, LineKind};
use flowba::application::live::{Subagent, SubagentStatus};

pub const GLOBAL_TITLE: &str = "Timeline global";

/// Category chips above the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Tools,
    Permissions,
    Errors,
}

impl Filter {
    pub fn parse(value: &str) -> Self {
        match value {
            "tool" => Self::Tools,
            "permission" => Self::Permissions,
            "error" => Self::Errors,
            _ => Self::All,
        }
    }

    pub fn matches(self, e: &TimelineEntry) -> bool {
        match self {
            Self::All => true,
            Self::Tools => e.kind == EntryKind::Tool,
            Self::Permissions => e.kind == EntryKind::Permission,
            Self::Errors => e.status == EntryStatus::Failed,
        }
    }
}

/// Title of a session that is not in the list (any more): its first
/// prompt, or a short id.
pub fn session_title(timeline: &Timeline, id: &SessionId) -> String {
    timeline
        .session_title(id)
        .map(str::to_string)
        .unwrap_or_else(|| format!("sesión {}", short_id(id)))
}

/// "project · title" for every known session.
pub fn session_labels(sessions: &[Session], timeline: &Timeline) -> HashMap<SessionId, String> {
    sessions
        .iter()
        .map(|s| {
            let label = format!("{} · {}", s.project, display_title(s, timeline));
            (s.id.clone(), label)
        })
        .collect()
}

fn label_of(labels: &HashMap<SessionId, String>, timeline: &Timeline, id: &SessionId) -> String {
    labels
        .get(id)
        .cloned()
        .unwrap_or_else(|| session_title(timeline, id))
}

pub fn timeline_title(labels: &HashMap<SessionId, String>, selected: &str) -> String {
    if selected.is_empty() {
        return GLOBAL_TITLE.to_string();
    }
    labels
        .iter()
        .find(|(id, _)| id.as_str() == selected)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| GLOBAL_TITLE.to_string())
}

/// Newest-first rows of one session (all when `selected` is empty) that
/// pass the category filter.
pub fn timeline_rows(
    timeline: &Timeline,
    labels: &HashMap<SessionId, String>,
    selected: &str,
    filter: Filter,
    expanded: &HashSet<String>,
    utc_offset_secs: i32,
) -> Vec<TimelineRow> {
    let mut rows: Vec<TimelineRow> = timeline
        .newest_first()
        .filter(|e| selected.is_empty() || e.session_id.as_str() == selected)
        .filter(|e| filter.matches(e))
        .map(|e| TimelineRow {
            key: e.key.as_str().into(),
            session_id: e.session_id.as_str().into(),
            session_label: label_of(labels, timeline, &e.session_id).into(),
            time: clock_hms(e.started_at, utc_offset_secs).into(),
            description: e.description.as_str().into(),
            kind: e.kind.label().into(),
            status: e.status.as_ui().into(),
            origin: e.origin.as_str().into(),
            tool: e.tool.clone().unwrap_or_default().into(),
            command: e.command.clone().unwrap_or_default().into(),
            files: e.files.join("\n").into(),
            result: e.result.clone().unwrap_or_default().into(),
            grouped: i32::try_from(e.count).unwrap_or(i32::MAX),
            expanded: expanded.contains(&e.key),
        })
        .collect();
    // The global view puts the newest on top; one session reads like a chat,
    // oldest first with the newest next to the writing box.
    if !selected.is_empty() {
        rows.reverse();
    }
    rows
}

/// One row per session card, already ordered (what needs the human first).
pub fn card_rows(cards: &[SessionCard]) -> Vec<SidebarRow> {
    cards
        .iter()
        .map(|c| SidebarRow {
            title: c.title.as_str().into(),
            project: c.project.as_str().into(),
            headline: c.headline.as_str().into(),
            ago: c.ago.as_str().into(),
            status: c.status.as_str().into(),
            need: c.need.as_ui().into(),
            activity: c.activity.as_ui().into(),
            label: c.activity.label_es().into(),
            session_id: c.id.as_str().into(),
            pending: i32::try_from(c.pending).unwrap_or(i32::MAX),
            cwd: c.cwd.as_str().into(),
            branch: c.branch.clone().unwrap_or_default().into(),
            doing: es_doing(c).into(),
            doing_for: c.doing_for.map(es_elapsed).unwrap_or_default().into(),
            asked: c.asked.clone().unwrap_or_default().into(),
            step1: plan_step(c.steps.first()),
            step2: plan_step(c.steps.get(1)),
            step3: plan_step(c.steps.get(2)),
            step4: plan_step(c.steps.get(3)),
            plan_done: i32::try_from(c.plan_done).unwrap_or(i32::MAX),
            plan_total: i32::try_from(c.plan_total).unwrap_or(i32::MAX),
            pr_label: Default::default(),
            pr_state: Default::default(),
        })
        .collect()
}

/// The activity and what it acts on: "Ejecutando cargo test".
pub fn es_doing(card: &SessionCard) -> String {
    if card.status == SessionStatus::Done && card.need != Need::WaitsForYou {
        return "Cerrada".to_string();
    }
    let label = card.activity.label_es();
    match &card.doing_object {
        Some(object) => format!("{label} {object}"),
        None => label.to_string(),
    }
}

/// "45 s", "8 min", "1 h 5 min".
pub fn es_elapsed(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => match (secs / 3600, secs % 3600 / 60) {
            (h, 0) => format!("{h} h"),
            (h, m) => format!("{h} h {m} min"),
        },
    }
}

fn pr_state(state: PrState) -> (&'static str, &'static str) {
    match state {
        PrState::Open => ("open", "Abierto"),
        PrState::Draft => ("draft", "Borrador"),
        PrState::Merged => ("merged", "Fusionado"),
        PrState::Closed => ("closed", "Cerrado"),
    }
}

/// How the checks stand, and the words for it.
fn pr_checks(checks: Checks) -> (&'static str, String) {
    match checks {
        Checks { failed: 1, .. } => ("failing", "1 check falló".into()),
        Checks { failed: n, .. } if n > 0 => ("failing", format!("{n} checks fallaron")),
        Checks { pending: n, .. } if n > 0 => ("pending", format!("{n} checks en curso")),
        Checks { passed: n, .. } if n > 0 => ("passing", "Checks OK".into()),
        _ => ("none", String::new()),
    }
}

pub fn pr_row(pr: &PullRequest) -> PrRow {
    let (state, state_label) = pr_state(pr.state);
    let (checks, checks_label) = pr_checks(pr.checks);
    let open = matches!(pr.state, PrState::Open | PrState::Draft);
    PrRow {
        number: format!("#{}", pr.number).into(),
        title: pr.title.as_str().into(),
        url: pr.url.as_str().into(),
        state: state.into(),
        state_label: state_label.into(),
        // Once merged or closed, only how it ended matters.
        checks: if open { checks } else { "none" }.into(),
        checks_label: checks_label.into(),
        conflicts: open && pr.conflicts,
        review_label: match pr.review {
            _ if !open => "",
            Review::Approved => "Aprobado",
            Review::ChangesRequested => "Piden cambios",
            Review::Required => "Falta revisión",
            Review::None => "",
        }
        .into(),
    }
}

/// The tag on a card: its newest open pull request (else its newest) and
/// how it stands. `("", "")` when it has none.
pub fn card_pr(prs: &[PullRequest]) -> (String, String) {
    let open = |p: &&PullRequest| matches!(p.state, PrState::Open | PrState::Draft);
    let Some(pr) = prs.iter().find(open).or_else(|| prs.first()) else {
        return (String::new(), String::new());
    };
    let state = match pr.state {
        PrState::Open if pr.conflicts => "conflicts",
        PrState::Open if pr.checks.failed > 0 => "failing",
        PrState::Open if pr.checks.pending > 0 => "pending",
        other => pr_state(other).0,
    };
    let more = prs.len().saturating_sub(1);
    let label = if more > 0 {
        format!("#{} +{more}", pr.number)
    } else {
        format!("#{}", pr.number)
    };
    (label, state.to_string())
}

/// Why a session's pull requests cannot be shown.
pub fn es_pr_error(e: &PrError) -> String {
    match e {
        PrError::GhNotFound => {
            "Para ver sus PRs instala GitHub CLI (gh) e inicia sesión con «gh auth login».".into()
        }
        PrError::NotSignedIn => {
            "Para ver sus PRs inicia sesión en GitHub CLI: «gh auth login».".into()
        }
        PrError::Failed(detail) => format!("No se pudieron leer sus PRs: {detail}"),
    }
}

fn plan_step(step: Option<&Step>) -> PlanStep {
    step.map(|s| PlanStep {
        text: s.text.as_str().into(),
        status: s.status.as_ui().into(),
    })
    .unwrap_or_default()
}

/// The sidebar: one row per folder, in the order of its most urgent session.
pub fn folder_rows(cards: &[SessionCard]) -> Vec<FolderRow> {
    let mut out: Vec<FolderRow> = Vec::new();
    for c in cards {
        let i = match out.iter().position(|f| f.cwd.as_str() == c.group) {
            Some(i) => i,
            None => {
                out.push(FolderRow {
                    title: c.project.as_str().into(),
                    cwd: c.group.as_str().into(),
                    ..Default::default()
                });
                out.len() - 1
            }
        };
        let folder = &mut out[i];
        folder.count += 1;
        folder.pending += i32::try_from(c.pending).unwrap_or(i32::MAX);
        if c.status.as_str() == "active" {
            folder.active += 1;
        }
        if c.branch.is_some() {
            folder.branches += 1;
        }
    }
    out
}

/// Where the message box over the cards starts a new session: the folder
/// being looked at, or under "Todas" the one used last. `(cwd, title)`.
pub fn compose_folder(cards: &[SessionCard], selected: &str) -> Option<(String, String)> {
    let card = if selected.is_empty() {
        cards.iter().max_by_key(|c| c.last_event_at)
    } else {
        cards.iter().find(|c| c.group == selected)
    }?;
    Some((card.group.clone(), card.project.clone()))
}

/// The cards of one folder (`""`: every folder), in the overview's order.
pub fn folder_cards(cards: &[SessionCard], folder: &str) -> Vec<SidebarRow> {
    let picked: Vec<SessionCard> = cards
        .iter()
        .filter(|c| folder.is_empty() || c.group == folder)
        .cloned()
        .collect();
    card_rows(&picked)
}

/// What "Continuar" resumes, and whether the session still looks open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueTarget {
    pub cwd: PathBuf,
    pub launch: ClaudeLaunch,
    /// Set when the session has not ended: resuming it opens a second
    /// terminal on the same conversation.
    pub open_warning: Option<String>,
}

pub fn continue_target(sessions: &[Session], selected: &str) -> Option<ContinueTarget> {
    let s = sessions.iter().find(|s| s.id.as_str() == selected)?;
    let open_warning = match s.status {
        SessionStatus::Done => None,
        status => Some(format!(
            "Esta sesión parece seguir abierta ({}). Si la continúas, tendrás dos terminales sobre la misma conversación.",
            status_label(status)
        )),
    };
    Some(ContinueTarget {
        cwd: PathBuf::from(&s.cwd),
        launch: ClaudeLaunch::Resume(s.id.as_str().to_string()),
        open_warning,
    })
}

fn status_label(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Active => "activa",
        SessionStatus::Waiting => "en espera",
        SessionStatus::Error => "con error",
        SessionStatus::Done => "finalizada",
    }
}

/// Confirmation text for "Eliminar"; `None` if the session is unknown.
pub fn delete_warning(
    sessions: &[Session],
    labels: &HashMap<SessionId, String>,
    selected: &str,
) -> Option<String> {
    let s = sessions.iter().find(|s| s.id.as_str() == selected)?;
    let label = labels
        .get(&s.id)
        .cloned()
        .unwrap_or_else(|| short_id(&s.id));
    let mut text = format!(
        "¿Eliminar «{label}» de Flowba? Se borra su timeline y sus pendientes. El historial de Claude Code no se toca: podrás retomarla con «claude --resume {}».",
        s.id.as_str()
    );
    if s.status != SessionStatus::Done {
        text.push_str(" Parece seguir abierta: si continúa, volverá a aparecer.");
    }
    Some(text)
}

/// Download bar fraction (0..1) and its caption, e.g. "3,2 de 9,4 MB".
pub fn download_progress(done: u64, total: Option<u64>) -> (f32, String) {
    let mb = |b: u64| format!("{:.1}", b as f64 / 1_048_576.0).replace('.', ",");
    match total.filter(|t| *t > 0) {
        Some(total) => (
            (done as f64 / total as f64).clamp(0.0, 1.0) as f32,
            format!("{} de {} MB", mb(done), mb(total)),
        ),
        None => (0.0, format!("{} MB", mb(done))),
    }
}

/// Error texts for the person using the app: the code reports typed English
/// errors, this is the only place they become Spanish.
pub fn es_launch_error(e: &LaunchError) -> String {
    match e {
        LaunchError::InvalidSessionId(id) => format!("id de sesión no válido: {id:?}"),
        LaunchError::MissingFolder(dir) => {
            format!("la carpeta de la sesión ya no existe: {}", dir.display())
        }
        LaunchError::ClaudeNotFound => {
            "no se encontró el comando `claude`; instala Claude Code y vuelve a intentarlo".into()
        }
        LaunchError::Unsupported => "abrir una terminal no está soportado en este sistema".into(),
        LaunchError::Spawn(e) => format!("no se pudo abrir la terminal: {e}"),
    }
}

pub fn es_desktop_error(e: &DesktopError) -> String {
    match e {
        DesktopError::NotHttps => "solo se abren direcciones https".into(),
        DesktopError::MissingFolder(dir) => format!("la carpeta no existe: {}", dir.display()),
        DesktopError::MissingFile(file) => format!("el archivo no existe: {}", file.display()),
        DesktopError::Open(e) => format!("no se pudo abrir: {e}"),
    }
}

pub fn es_update_error(e: &UpdateError) -> String {
    match e {
        UpdateError::Network(e) => format!("sin conexión con GitHub ({e})"),
        UpdateError::InvalidResponse(e) => format!("respuesta no válida: {e}"),
        UpdateError::Api(message) => format!("GitHub: {message}"),
        UpdateError::NoInstaller => "esta versión no tiene instalador para tu sistema".into(),
        UpdateError::NoChecksums => "esta versión no publica sus sumas de verificación".into(),
        UpdateError::NotInChecksums => {
            "el instalador no aparece en las sumas de verificación".into()
        }
        UpdateError::ChecksumMismatch => {
            "la suma de verificación del instalador no coincide; no se instaló".into()
        }
        UpdateError::Io(e) => format!("error de archivo: {e}"),
    }
}

pub fn es_start_update_error(e: &StartUpdateError) -> String {
    match e {
        StartUpdateError::NotInstalled => {
            "esta copia de Flowba no se instaló con el instalador".into()
        }
        StartUpdateError::BadDownloadPath => "carpeta de descarga no válida".into(),
        StartUpdateError::Prepare(e) => format!("no se pudo preparar la actualización: {e}"),
        StartUpdateError::Spawn(e) => format!("no se pudo iniciar la actualización: {e}"),
    }
}

pub fn es_settings_error(e: &SettingsError) -> String {
    match e {
        SettingsError::Io(e) => format!("error de archivo: {e}"),
        SettingsError::InvalidJson(e) => format!("settings.json no es un JSON válido: {e}"),
        SettingsError::UnexpectedShape(e) => {
            format!("settings.json tiene una forma inesperada: {e}")
        }
    }
}

pub fn es_changes_error(e: &ChangesError) -> String {
    match e {
        ChangesError::GitNotFound => {
            "no se encontró `git`; instálalo para ver los cambios del código".into()
        }
        ChangesError::NotARepo => {
            "esta carpeta no es un repositorio git, así que no hay cambios que mostrar".into()
        }
        ChangesError::Failed(e) => format!("git falló: {e}"),
    }
}

/// Most lines drawn for one file; a bigger diff is cut with a note.
pub const MAX_DIFF_LINES: usize = 4000;

fn kind_ui(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Modified => "modified",
        ChangeKind::Added => "added",
        ChangeKind::Deleted => "deleted",
        ChangeKind::Renamed => "renamed",
        ChangeKind::Binary => "binary",
    }
}

pub fn change_files(files: &[FileChange]) -> Vec<ChangeFile> {
    files
        .iter()
        .map(|f| ChangeFile {
            path: f.path.as_str().into(),
            name: f.path.rsplit('/').next().unwrap_or(&f.path).into(),
            dir: f.path.rsplit_once('/').map_or("", |(d, _)| d).into(),
            kind: kind_ui(f.kind).into(),
            added: i32::try_from(f.added).unwrap_or(i32::MAX),
            removed: i32::try_from(f.removed).unwrap_or(i32::MAX),
        })
        .collect()
}

/// Pixels the widest line needs: gutter, sign and monospace text.
pub fn diff_width(rows: &[DiffRow]) -> f32 {
    let longest = rows
        .iter()
        .map(|r| r.text.chars().count())
        .max()
        .unwrap_or(0);
    // 96 gutter + 22 sign + 20 margin; 12px Consolas is about 6.8px a char.
    138.0 + longest as f32 * 6.9
}

/// Lines added and removed across every file.
pub fn change_totals(files: &[FileChange]) -> (i32, i32) {
    let sum = |f: fn(&FileChange) -> u32| {
        i32::try_from(files.iter().map(f).sum::<u32>()).unwrap_or(i32::MAX)
    };
    (sum(|f| f.added), sum(|f| f.removed))
}

/// The lines of one file's diff and a note when it was cut or has none.
pub fn diff_rows(file: &FileChange) -> (Vec<DiffRow>, String) {
    let number = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
    let rows = file
        .lines
        .iter()
        .take(MAX_DIFF_LINES)
        .map(|l| DiffRow {
            kind: match l.kind {
                LineKind::Added => "add",
                LineKind::Removed => "del",
                LineKind::Context => "ctx",
                LineKind::Hunk => "hunk",
            }
            .into(),
            old_no: number(l.old_no).into(),
            new_no: number(l.new_no).into(),
            text: l.text.as_str().into(),
        })
        .collect();
    let note = if file.kind == ChangeKind::Binary {
        "Archivo binario: no hay texto que mostrar.".to_string()
    } else if file.lines.len() > MAX_DIFF_LINES {
        format!("Mostrando las primeras {MAX_DIFF_LINES} líneas.")
    } else if file.lines.is_empty() {
        match file.kind {
            ChangeKind::Renamed => "Solo cambió de nombre.".to_string(),
            _ => "Sin líneas que mostrar (archivo vacío o muy grande).".to_string(),
        }
    } else {
        String::new()
    };
    (rows, note)
}

/// A model as Claude Code names it, for people: an alias ("opusplan") or a
/// full id ("claude-opus-5-5" → "Opus 5.5").
pub fn model_label(model: &str) -> String {
    let model = model.trim();
    let (base, extra) = match model.split_once('[') {
        Some((base, rest)) => (
            base,
            format!(" ({})", rest.trim_end_matches(']').to_uppercase()),
        ),
        None => (model, String::new()),
    };
    let name = match base {
        "opusplan" => "Opus Plan".to_string(),
        "default" | "" => return "Claude Code".to_string(),
        _ => {
            let id = base.strip_prefix("claude-").unwrap_or(base);
            let mut words = Vec::new();
            let mut version = Vec::new();
            for part in id.split('-') {
                if part.chars().all(|c| c.is_ascii_digit()) && part.len() <= 2 {
                    version.push(part);
                } else if version.is_empty() {
                    let mut chars = part.chars();
                    words.push(
                        chars
                            .next()
                            .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                            .unwrap_or_default(),
                    );
                }
            }
            if version.is_empty() {
                words.join(" ")
            } else {
                format!("{} {}", words.join(" "), version.join("."))
            }
        }
    };
    name + &extra
}

pub fn effort_label(effort: &str) -> String {
    match effort.trim() {
        "low" => "Bajo",
        "medium" => "Medio",
        "high" => "Alto",
        "xhigh" => "Muy alto",
        "max" => "Máx",
        _ => "Esfuerzo de Claude Code",
    }
    .to_string()
}

/// What a session that picks no model or effort gets: Claude Code's own
/// settings (`model`, `effortLevel`), as labels.
pub fn claude_default_labels(settings: Option<&serde_json::Value>) -> (String, String) {
    let field = |key: &str| {
        settings
            .and_then(|s| s.get(key))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    (
        model_label(&field("model")),
        effort_label(&field("effortLevel")),
    )
}

/// "Enviar ya" or "Interrumpir" could not stop the turn.
pub fn es_interrupt_failed(e: &HostError) -> String {
    format!("No se pudo interrumpir: {}", es_host_error(e))
}

/// The launch note after moving the data out of AppData, and whether it is
/// good news. `None` when nothing was moved.
pub fn es_data_move(moved: &DataMove) -> Option<(String, bool)> {
    match moved {
        DataMove::NotNeeded => None,
        DataMove::Moved { from, to } => Some((
            format!(
                "Flowba guarda ahora sus datos en {} (antes en {}, que queda como copia). Así también ve las sesiones que abres desde Claude Desktop.",
                to.display(),
                from.display()
            ),
            true,
        )),
        DataMove::Failed(e) => Some((
            format!("No se pudieron mover los datos de Flowba fuera de AppData: {e}"),
            false,
        )),
    }
}

/// The crash notice: what broke and where, or that nothing was recorded.
pub fn es_crash_detail(previous: &PreviousRun) -> String {
    match previous {
        PreviousRun::Clean => String::new(),
        PreviousRun::Panicked(what) => format!(
            "Error: {what}. El registro tiene la traza completa; compártelo para poder repararlo."
        ),
        PreviousRun::Vanished => "No dejó ningún error registrado: la cerraron desde fuera \
             (Administrador de tareas, apagado, otro programa) o falló Windows por debajo. \
             No hay traza que mostrar."
            .to_string(),
    }
}

pub fn es_host_error(e: &HostError) -> String {
    match e {
        HostError::ClaudeNotFound => {
            "no se encontró el comando `claude`; instala Claude Code y vuelve a intentarlo".into()
        }
        HostError::Spawn(e) => format!("no se pudo iniciar Claude Code: {e}"),
        HostError::Closed => "la sesión ya no está en marcha".into(),
        HostError::Io(e) => format!("no se pudo hablar con Claude Code: {e}"),
        HostError::InvalidOption(v) => format!("opción no disponible: {v}"),
    }
}

/// What "Limpiar ramas" did.
pub fn cleaned_branches(removed: usize, kept: usize) -> String {
    let done = match removed {
        0 => "No había ramas sin trabajo pendiente.".to_string(),
        1 => "Se eliminó 1 rama sin trabajo pendiente.".to_string(),
        n => format!("Se eliminaron {n} ramas sin trabajo pendiente."),
    };
    match kept {
        0 => done,
        1 => format!(
            "{done} 1 se queda: tiene cambios, commits sin fusionar o la sesión está abierta."
        ),
        n => format!(
            "{done} {n} se quedan: tienen cambios, commits sin fusionar o la sesión está abierta."
        ),
    }
}

pub fn es_worktree_error(e: &WorktreeError) -> String {
    match e {
        WorktreeError::GitNotFound => "no se encontró git; instálalo para usar ramas".into(),
        WorktreeError::NotARepo => "la carpeta no es un repositorio git".into(),
        WorktreeError::Failed(e) => format!("git falló: {e}"),
    }
}

/// What "Eliminar rama" would lose, asked before doing it.
pub fn worktree_warning(w: &Worktree, status: WorktreeStatus) -> String {
    format!(
        "Eliminar la rama {} perderá {}. ¿Seguro?",
        w.branch,
        lost_work(status)
    )
}

/// Added to the delete-session warning when the session has a branch.
pub fn delete_branch_note(w: &Worktree, status: WorktreeStatus) -> String {
    if status.is_clean() {
        format!(" También se elimina su rama {} y su carpeta.", w.branch)
    } else {
        format!(
            " También se elimina su rama {}, que tiene {}.",
            w.branch,
            lost_work(status)
        )
    }
}

fn lost_work(status: WorktreeStatus) -> String {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut parts = Vec::new();
    if status.dirty_files > 0 {
        parts.push(plural(
            status.dirty_files,
            "archivo sin commit",
            "archivos sin commit",
        ));
    }
    if status.unmerged_commits > 0 {
        parts.push(plural(
            status.unmerged_commits,
            "commit sin fusionar",
            "commits sin fusionar",
        ));
    }
    if parts.is_empty() {
        "nada".to_string()
    } else {
        parts.join(" y ")
    }
}

pub fn es_hook_error(e: &HookError) -> String {
    match e {
        HookError::HookMissing(path) => {
            format!(
                "no se encontró flowba-hook junto a Flowba ({})",
                path.display()
            )
        }
        HookError::Settings(e) => es_settings_error(e),
        HookError::Database(e) => format!("base de datos: {e}"),
        HookError::Io { path, message } => format!("{}: {message}", path.display()),
    }
}

/// Line shown under the timeline header after opening a terminal.
pub fn launch_note(
    cwd: &Path,
    launch: &ClaudeLaunch,
    result: Result<(), LaunchError>,
) -> (String, bool) {
    match result {
        Ok(()) => {
            let command = claude_command_line(launch).unwrap_or_default();
            (
                format!(
                    "Terminal abierta en {} con «{command}». La sesión aparecerá aquí en vivo.",
                    cwd.display()
                ),
                true,
            )
        }
        Err(e) => (
            format!("No se pudo abrir Claude Code: {}", es_launch_error(&e)),
            false,
        ),
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StatusCounts {
    pub active: i32,
    pub waiting: i32,
    pub error: i32,
    pub done: i32,
}

pub fn status_counts(sessions: &[Session]) -> StatusCounts {
    let mut c = StatusCounts::default();
    for s in sessions {
        match s.status {
            SessionStatus::Active => c.active += 1,
            SessionStatus::Waiting => c.waiting += 1,
            SessionStatus::Error => c.error += 1,
            SessionStatus::Done => c.done += 1,
        }
    }
    c
}

fn attention_label(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::Permission => "permiso",
        AttentionKind::Input => "entrada",
        AttentionKind::Blocked => "bloqueo",
    }
}

/// The inbox: pending items (oldest first), then the sessions whose turn
/// finished and were not opened since (most recent first). The second kind is
/// derived, not stored: opening the session clears it.
pub fn inbox_rows(
    items: &[AttentionItem],
    cards: &[SessionCard],
    labels: &HashMap<SessionId, String>,
    timeline: &Timeline,
    utc_offset_secs: i32,
) -> Vec<AttentionRow> {
    let mut rows = attention_rows(items, labels, timeline, utc_offset_secs);
    rows.extend(
        cards
            .iter()
            .filter(|c| c.need == Need::FinishedUnseen)
            .map(|c| AttentionRow {
                key: format!("finished:{}", c.id.as_str()).into(),
                id: 0,
                session_id: c.id.as_str().into(),
                session_label: label_of(labels, timeline, &c.id).into(),
                time: clock_hms(c.last_event_at, utc_offset_secs).into(),
                kind: FINISHED_KIND.into(),
                message: c.headline.as_str().into(),
            }),
    );
    rows
}

/// Kind tag of the inbox rows that stand for a finished turn.
pub const FINISHED_KIND: &str = "terminó";

pub fn attention_rows(
    items: &[AttentionItem],
    labels: &HashMap<SessionId, String>,
    timeline: &Timeline,
    utc_offset_secs: i32,
) -> Vec<AttentionRow> {
    items
        .iter()
        .filter_map(|a| {
            Some(AttentionRow {
                key: format!("attention:{}", a.id.0).into(),
                id: i32::try_from(a.id.0).ok()?,
                session_id: a.session_id.as_str().into(),
                session_label: label_of(labels, timeline, &a.session_id).into(),
                time: clock_hms(a.created_at, utc_offset_secs).into(),
                kind: attention_label(a.kind).into(),
                message: a.message.as_str().into(),
            })
        })
        .collect()
}

// ---------- Model sync ----------

/// Newest-first timeline: prepend what is new, patch what changed, and only
/// rebuild when the list was reshaped (filter or session change).
pub fn sync_timeline(model: &VecModel<TimelineRow>, rows: Vec<TimelineRow>) {
    let old: Vec<String> = model.iter().map(|r| r.key.to_string()).collect();
    let new: Vec<String> = rows.iter().map(|r| r.key.to_string()).collect();
    match sync_plan(&old, &new) {
        SyncPlan::Prepend(n) => {
            for (i, row) in rows.iter().take(n).enumerate() {
                model.insert(i, row.clone());
            }
            patch(model, &rows, n);
        }
        SyncPlan::Replace => model.set_vec(rows),
    }
}

/// Same length: update rows in place; otherwise replace.
/// A sub-agent's card: its activity while it runs, the first line of its
/// report once done, and how much it did.
pub fn subagent_row(agent: &Subagent) -> SubagentRow {
    let status = match agent.status {
        SubagentStatus::Running => "running",
        SubagentStatus::Done => "done",
        SubagentStatus::Failed => "failed",
    };
    let activity = match agent.status {
        SubagentStatus::Running => agent.activity.clone(),
        _ => first_line(&agent.summary),
    };
    SubagentRow {
        description: agent.description.clone().into(),
        kind: agent.kind.clone().into(),
        status: status.into(),
        activity: activity.into(),
        text: first_line(&agent.last_text).into(),
        detail: subagent_detail(agent.tool_uses, agent.duration_ms, agent.tokens).into(),
    }
}

/// "3 herramientas · 12 s · 38k tokens" (parts that are zero are left out).
pub fn subagent_detail(tool_uses: u32, duration_ms: u64, tokens: u64) -> String {
    let mut parts = Vec::new();
    if tool_uses > 0 {
        parts.push(if tool_uses == 1 {
            "1 herramienta".to_string()
        } else {
            format!("{tool_uses} herramientas")
        });
    }
    if duration_ms > 0 {
        let secs = duration_ms / 1000;
        parts.push(if secs >= 60 {
            format!("{} min {} s", secs / 60, secs % 60)
        } else {
            format!("{secs} s")
        });
    }
    if tokens > 0 {
        parts.push(if tokens >= 1000 {
            format!("{}k tokens", tokens / 1000)
        } else {
            format!("{tokens} tokens")
        });
    }
    parts.join(" · ")
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_string()
}

pub fn sync_in_place<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() == rows.len() {
        patch(model, &rows, 0);
    } else {
        model.set_vec(rows);
    }
}

/// Attention inbox: removes resolved items and inserts new ones without
/// touching the cards that stay (so they don't fade in again).
pub fn sync_attention(model: &VecModel<AttentionRow>, rows: Vec<AttentionRow>) {
    let keep: HashSet<String> = rows.iter().map(|r| r.key.to_string()).collect();
    for i in (0..model.row_count()).rev() {
        if model
            .row_data(i)
            .is_some_and(|r| !keep.contains(r.key.as_str()))
        {
            model.remove(i);
        }
    }
    for (i, row) in rows.iter().enumerate() {
        match model.row_data(i) {
            Some(current) if current.key == row.key => {
                if current != *row {
                    model.set_row_data(i, row.clone());
                }
            }
            _ => model.insert(i, row.clone()),
        }
    }
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
}

fn patch<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: &[T], from: usize) {
    for (i, row) in rows.iter().enumerate().skip(from) {
        if model.row_data(i).as_ref() != Some(row) {
            model.set_row_data(i, row.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowba::domain::{
        AttentionId, Event, EventId, EventKind, Millis, NewEvent, Origin, SessionStatus,
    };

    const T0: Millis = 1_780_000_000_000;

    #[test]
    fn the_box_over_the_cards_writes_to_the_folder_shown_or_the_last_used() {
        use flowba::application::overview::build_cards;
        let mut cards = build_cards(&sessions(), &sample_timeline(), &[], T0 + 120_000);
        assert!(cards.len() >= 2);
        cards[0].group = r"C:\dev\api".into();
        cards[0].project = "api".into();
        cards[0].last_event_at = T0;
        cards[1].group = r"C:\dev\web".into();
        cards[1].project = "web".into();
        cards[1].last_event_at = T0 + 10;
        cards.truncate(2);
        assert_eq!(
            compose_folder(&cards, ""),
            Some((r"C:\dev\web".into(), "web".into()))
        );
        assert_eq!(
            compose_folder(&cards, r"C:\dev\api"),
            Some((r"C:\dev\api".into(), "api".into()))
        );
        assert_eq!(compose_folder(&[], ""), None);
    }

    #[test]
    fn models_and_efforts_are_named_never_default() {
        assert_eq!(model_label("opusplan"), "Opus Plan");
        assert_eq!(model_label("opus"), "Opus");
        assert_eq!(model_label("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_label("claude-sonnet-5-5-20261001"), "Sonnet 5.5");
        assert_eq!(model_label("sonnet[1m]"), "Sonnet (1M)");
        let settings = serde_json::json!({"model": "opusplan", "effortLevel": "low"});
        assert_eq!(
            claude_default_labels(Some(&settings)),
            ("Opus Plan".to_string(), "Bajo".to_string())
        );
        let (model, effort) = claude_default_labels(None);
        assert!(!model.to_lowercase().contains("predeterminado"));
        assert!(!effort.to_lowercase().contains("predeterminado"));
    }

    #[test]
    fn the_crash_notice_names_the_error_or_says_there_is_none() {
        let panicked = es_crash_detail(&PreviousRun::Panicked(
            "index out of bounds (src/main.rs:10:5)".into(),
        ));
        assert!(panicked.contains("index out of bounds (src/main.rs:10:5)"));
        assert!(es_crash_detail(&PreviousRun::Vanished).contains("desde fuera"));
        assert_eq!(es_crash_detail(&PreviousRun::Clean), "");
    }

    fn event(id: i64, session: &str, kind: EventKind, tool: Option<&str>) -> Event {
        Event {
            id: EventId(id),
            data: NewEvent {
                session_id: SessionId::new(session).unwrap(),
                cwd: format!(r"C:\dev\{session}"),
                occurred_at: T0 + id * 1000,
                hook_event: String::new(),
                kind,
                subtype: None,
                tool_name: tool.map(str::to_string),
                tool_use_id: Some(format!("tu{id}")),
                summary: format!("evento {id}"),
                command: None,
                files: vec![],
                result: None,
                origin: Origin::Observed,
                raw_json: "{}".into(),
                dedupe_key: format!("k{id}"),
            },
        }
    }

    fn session(id: &str, project: &str, status: SessionStatus, last: Millis) -> Session {
        Session {
            id: SessionId::new(id).unwrap(),
            cwd: format!(r"C:\dev\{project}"),
            project: project.into(),
            status,
            started_at: T0,
            last_event_at: last,
            ended_at: None,
            digest: Default::default(),
        }
    }

    fn sample_timeline() -> Timeline {
        let mut t = Timeline::default();
        t.apply(&event(1, "s-api", EventKind::SessionStarted, None));
        let mut prompt = event(2, "s-api", EventKind::PromptSubmitted, None);
        prompt.data.summary = "Prompt: arregla los tests".into();
        t.apply(&prompt);
        t.apply(&event(3, "s-api", EventKind::ToolStarted, Some("Bash")));
        t.apply(&event(
            4,
            "s-web",
            EventKind::PermissionRequested,
            Some("Bash"),
        ));
        t.apply(&event(5, "s-web", EventKind::ToolFailed, Some("Edit")));
        t
    }

    fn sessions() -> Vec<Session> {
        vec![
            session("s-web", "web", SessionStatus::Error, T0 + 5000),
            session("s-api", "api", SessionStatus::Active, T0 + 3000),
        ]
    }

    #[test]
    fn rows_are_newest_first_and_filterable() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let all = timeline_rows(&t, &labels, "", Filter::All, &HashSet::new(), 0);
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].key, "e5");
        assert_eq!(all[4].key, "e1");

        let api = timeline_rows(&t, &labels, "s-api", Filter::All, &HashSet::new(), 0);
        assert!(api.iter().all(|r| r.session_id == "s-api"));
        assert_eq!(api[0].session_label, "api · arregla los tests");

        let tools = timeline_rows(&t, &labels, "", Filter::Tools, &HashSet::new(), 0);
        assert!(tools.iter().all(|r| r.kind == "herramienta"));
        let perms = timeline_rows(&t, &labels, "", Filter::Permissions, &HashSet::new(), 0);
        assert_eq!(perms.len(), 1);
        let errors = timeline_rows(&t, &labels, "", Filter::Errors, &HashSet::new(), 0);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].status, "error");
    }

    #[test]
    fn expanded_keys_survive_rebuilds() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let expanded: HashSet<String> = ["e3".to_string()].into();
        let rows = timeline_rows(&t, &labels, "", Filter::All, &expanded, 0);
        assert!(rows.iter().find(|r| r.key == "e3").unwrap().expanded);
        assert!(!rows.iter().find(|r| r.key == "e1").unwrap().expanded);
    }

    #[test]
    fn titles_fall_back_to_short_session_id() {
        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        assert_eq!(timeline_title(&labels, ""), GLOBAL_TITLE);
        assert_eq!(timeline_title(&labels, "nope"), GLOBAL_TITLE);
        assert_eq!(timeline_title(&labels, "s-web"), "web · sesión s-web");
    }

    #[test]
    fn cleaning_branches_says_what_stayed() {
        assert_eq!(
            cleaned_branches(0, 0),
            "No había ramas sin trabajo pendiente."
        );
        assert_eq!(
            cleaned_branches(2, 0),
            "Se eliminaron 2 ramas sin trabajo pendiente."
        );
        assert!(cleaned_branches(1, 1).starts_with("Se eliminó 1 rama"));
        assert!(cleaned_branches(1, 1).contains("1 se queda"));
    }

    #[test]
    fn the_sidebar_lists_folders_and_each_shows_its_cards() {
        use flowba::application::overview::build_cards;
        let t = sample_timeline();
        let mut cards = build_cards(&sessions(), &t, &[], T0 + 120_000);
        cards[0].branch = Some("flowba/x".into());
        let folders = folder_rows(&cards);
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].count, 1);
        assert_eq!(folders[0].title, cards[0].project.as_str());
        assert_eq!(folders[0].branches, 1);
        assert_eq!(folders[1].branches, 0);

        assert_eq!(folder_cards(&cards, "").len(), 2, "every folder");
        let first = folder_cards(&cards, &cards[0].group);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].branch, "flowba/x");
        assert!(folder_cards(&cards, "/nowhere").is_empty());
    }

    #[test]
    fn the_data_move_note_says_where_the_data_went() {
        assert_eq!(es_data_move(&DataMove::NotNeeded), None);
        let (note, good) = es_data_move(&DataMove::Moved {
            from: PathBuf::from("old"),
            to: PathBuf::from("new"),
        })
        .unwrap();
        assert!(good);
        assert!(note.contains("en new (antes en old"), "{note}");
        assert!(!note.contains("  "), "no run of spaces: {note}");
        let (note, good) = es_data_move(&DataMove::Failed("disk full".into())).unwrap();
        assert!(!good);
        assert!(note.ends_with("disk full"), "{note}");
    }

    #[test]
    fn card_rows_carry_what_the_list_shows() {
        use flowba::application::overview::build_cards;
        let t = sample_timeline();
        let items = [AttentionItem {
            id: AttentionId(7),
            session_id: SessionId::new("s-web").unwrap(),
            event_id: EventId(4),
            kind: AttentionKind::Permission,
            message: "Solicita permiso".into(),
            created_at: T0,
            resolved_at: None,
        }];
        let cards = build_cards(&sessions(), &t, &items, T0 + 120_000);
        let rows = card_rows(&cards);
        assert_eq!(rows.len(), 2);
        // the one that waits for you comes first
        assert_eq!(rows[0].session_id, "s-web");
        assert_eq!(rows[0].need, "needs-you");
        assert_eq!(rows[0].headline, "Te espera: Solicita permiso");
        assert_eq!(rows[0].pending, 1);
        assert_eq!(rows[0].project, "web");
        assert_eq!(rows[0].cwd, r"C:\dev\web", "each card knows where to open");
        assert_eq!(rows[0].ago, "hace 1 min");
        assert_eq!(rows[1].title, "arregla los tests");
        assert_eq!(rows[1].need, "working");
        assert_eq!(rows[1].headline, "", "working: the doing line says it");
        assert!(!rows[1].doing.is_empty());
        assert_eq!(rows[1].asked, "", "same as the title: not repeated");
        assert_eq!(rows[1].plan_total, 0);
        assert_eq!(rows[1].step1.text, "", "no plan, no steps");
    }

    #[test]
    fn pull_requests_read_as_their_state_and_checks() {
        use flowba::application::pull_requests::parse_pull_request;
        let pr = |v: serde_json::Value| parse_pull_request(&v).unwrap();
        let open = pr(
            serde_json::json!({"number": 29, "title": "Queue", "url": "u29",
            "state": "OPEN", "mergeable": "MERGEABLE", "reviewDecision": "APPROVED",
            "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "FAILURE"}]}),
        );
        let row = pr_row(&open);
        assert_eq!(row.number, "#29");
        assert_eq!(
            (row.state.as_str(), row.state_label.as_str()),
            ("open", "Abierto")
        );
        assert_eq!(
            (row.checks.as_str(), row.checks_label.as_str()),
            ("failing", "1 check falló")
        );
        assert_eq!(row.review_label, "Aprobado");

        let merged = pr(
            serde_json::json!({"number": 28, "url": "u28", "state": "MERGED",
            "mergeable": "CONFLICTING",
            "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "FAILURE"}]}),
        );
        let row = pr_row(&merged);
        assert_eq!(row.state_label, "Fusionado");
        assert_eq!(row.checks, "none", "how it ended is what matters");
        assert!(!row.conflicts);

        assert_eq!(card_pr(&[]), (String::new(), String::new()));
        assert_eq!(
            card_pr(&[open.clone(), merged.clone()]),
            ("#29 +1".to_string(), "failing".to_string())
        );
        assert_eq!(
            card_pr(&[merged]),
            ("#28".to_string(), "merged".to_string())
        );
    }

    #[test]
    fn elapsed_time_reads_short() {
        assert_eq!(es_elapsed(45_000), "45 s");
        assert_eq!(es_elapsed(8 * 60_000 + 30_000), "8 min");
        assert_eq!(es_elapsed(3_600_000), "1 h");
        assert_eq!(es_elapsed(3_900_000), "1 h 5 min");
        assert_eq!(es_elapsed(-5), "0 s");
    }

    #[test]
    fn finished_sessions_show_in_the_inbox_until_opened() {
        use flowba::application::overview::build_cards;
        let t = sample_timeline();
        let mut list = sessions();
        list[1].status = SessionStatus::Waiting;
        list[1].digest.last_message = Some("Listo: 3 archivos.".into());
        list[1].digest.last_message_at = Some(T0 + 4000);
        let labels = session_labels(&list, &t);

        let cards = build_cards(&list, &t, &[], T0 + 9000);
        let rows = inbox_rows(&[], &cards, &labels, &t, 0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, FINISHED_KIND);
        assert_eq!(rows[0].key, "finished:s-api");
        assert_eq!(rows[0].message, "Terminó: Listo: 3 archivos.");
        assert_eq!(rows[0].session_id, "s-api");

        list[1].digest.seen_at = Some(T0 + 5000);
        let cards = build_cards(&list, &t, &[], T0 + 9000);
        assert!(inbox_rows(&[], &cards, &labels, &t, 0).is_empty());
    }

    #[test]
    fn continuing_warns_only_while_the_session_is_open() {
        let mut list = sessions();
        list.push(session("s-done", "api", SessionStatus::Done, T0));

        let done = continue_target(&list, "s-done").unwrap();
        assert_eq!(done.cwd, PathBuf::from(r"C:\dev\api"));
        assert_eq!(done.launch, ClaudeLaunch::Resume("s-done".into()));
        assert_eq!(done.open_warning, None);

        let open = continue_target(&list, "s-api").unwrap();
        assert!(open.open_warning.unwrap().contains("activa"));
        let failed = continue_target(&list, "s-web").unwrap();
        assert!(failed.open_warning.unwrap().contains("con error"));

        assert_eq!(continue_target(&list, ""), None);
        assert_eq!(continue_target(&list, "nope"), None);
    }

    #[test]
    fn delete_asks_with_the_label_and_how_to_resume() {
        let mut list = sessions();
        list.push(session("s-done", "api", SessionStatus::Done, T0));
        let t = sample_timeline();
        let labels = session_labels(&list, &t);

        let done = delete_warning(&list, &labels, "s-done").unwrap();
        assert!(done.contains("api · sesión s-done"), "{done}");
        assert!(done.contains("claude --resume s-done"), "{done}");
        assert!(!done.contains("abierta"), "{done}");

        let open = delete_warning(&list, &labels, "s-api").unwrap();
        assert!(open.contains("abierta"), "{open}");

        assert_eq!(delete_warning(&list, &labels, "nope"), None);
        assert_eq!(delete_warning(&list, &labels, ""), None);
    }

    #[test]
    fn download_progress_is_a_fraction_and_megabytes() {
        let (f, text) = download_progress(1_048_576, Some(4 * 1_048_576));
        assert!((f - 0.25).abs() < f32::EPSILON);
        assert_eq!(text, "1,0 de 4,0 MB");
        assert_eq!(download_progress(10, Some(0)).0, 0.0);
        assert_eq!(download_progress(3 * 524_288, None).1, "1,5 MB");
    }

    #[test]
    fn typed_english_errors_reach_the_user_in_spanish() {
        assert_eq!(
            es_desktop_error(&DesktopError::NotHttps),
            "solo se abren direcciones https"
        );
        assert!(es_update_error(&UpdateError::ChecksumMismatch).contains("no coincide"));
        assert!(es_update_error(&UpdateError::Network("timeout".into())).contains("sin conexión"));
        assert!(es_launch_error(&LaunchError::ClaudeNotFound).contains("instala Claude Code"));
        assert!(es_start_update_error(&StartUpdateError::NotInstalled).contains("instalador"));
    }

    #[test]
    fn removing_a_branch_says_what_would_be_lost() {
        let w = Worktree {
            repo_root: "C:/dev/app".into(),
            path: "C:/wt/x".into(),
            branch: "flowba/x".into(),
            base: "main".into(),
        };
        let status = |dirty_files, unmerged_commits| WorktreeStatus {
            dirty_files,
            unmerged_commits,
        };
        assert_eq!(
            worktree_warning(&w, status(2, 1)),
            "Eliminar la rama flowba/x perderá 2 archivos sin commit y 1 commit sin fusionar. ¿Seguro?"
        );
        assert_eq!(
            delete_branch_note(&w, status(0, 0)),
            " También se elimina su rama flowba/x y su carpeta."
        );
        assert!(delete_branch_note(&w, status(0, 3)).contains("3 commits sin fusionar"));
        assert!(es_worktree_error(&WorktreeError::NotARepo).contains("no es un repositorio"));
    }

    #[test]
    fn subagent_cards_say_how_far_it_got() {
        assert_eq!(subagent_detail(0, 0, 0), "");
        assert_eq!(
            subagent_detail(1, 4_080, 444),
            "1 herramienta · 4 s · 444 tokens"
        );
        assert_eq!(
            subagent_detail(12, 95_000, 44_644),
            "12 herramientas · 1 min 35 s · 44k tokens"
        );
        let mut agent = Subagent {
            id: "t1".into(),
            description: "count files".into(),
            kind: "general-purpose".into(),
            activity: "Finding *".into(),
            tool_uses: 1,
            tokens: 0,
            duration_ms: 0,
            last_text: "\n2\nmore".into(),
            status: SubagentStatus::Running,
            summary: String::new(),
        };
        let row = subagent_row(&agent);
        assert_eq!(row.status, "running");
        assert_eq!(row.activity, "Finding *");
        assert_eq!(row.text, "2");
        agent.status = SubagentStatus::Done;
        agent.summary = "There are 2 files.\nDetails...".into();
        assert_eq!(subagent_row(&agent).activity, "There are 2 files.");
    }

    #[test]
    fn launch_notes_say_what_opened_or_why_not() {
        let cwd = Path::new(r"C:\dev\api");
        let (ok, fine) = launch_note(cwd, &ClaudeLaunch::Resume("abc".into()), Ok(()));
        assert!(fine);
        assert!(ok.contains("claude --resume abc"), "{ok}");
        assert!(ok.contains(r"C:\dev\api"), "{ok}");

        let (err, fine) = launch_note(cwd, &ClaudeLaunch::New, Err(LaunchError::ClaudeNotFound));
        assert!(!fine);
        assert!(err.contains("claude"), "{err}");
    }

    #[test]
    fn counts_and_attention_rows() {
        let c = status_counts(&sessions());
        assert_eq!((c.active, c.waiting, c.error, c.done), (1, 0, 1, 0));

        let t = sample_timeline();
        let labels = session_labels(&sessions(), &t);
        let items = [AttentionItem {
            id: AttentionId(7),
            session_id: SessionId::new("s-web").unwrap(),
            event_id: EventId(4),
            kind: AttentionKind::Permission,
            message: "Claude necesita permiso".into(),
            created_at: T0,
            resolved_at: None,
        }];
        let rows = attention_rows(&items, &labels, &t, 0);
        assert_eq!(rows[0].id, 7);
        assert_eq!(rows[0].key, "attention:7");
        assert_eq!(rows[0].kind, "permiso");
        assert_eq!(rows[0].session_id, "s-web");
        assert_eq!(rows[0].session_label, "web · sesión s-web");
    }

    fn keys(model: &VecModel<TimelineRow>) -> Vec<String> {
        model.iter().map(|r| r.key.to_string()).collect()
    }

    fn row(key: &str, status: &str) -> TimelineRow {
        TimelineRow {
            key: key.into(),
            status: status.into(),
            ..Default::default()
        }
    }

    #[test]
    fn timeline_sync_prepends_and_patches() {
        let model = VecModel::from(vec![row("b", "active"), row("a", "done")]);
        sync_timeline(
            &model,
            vec![row("c", "active"), row("b", "done"), row("a", "done")],
        );
        assert_eq!(keys(&model), ["c", "b", "a"]);
        assert_eq!(model.row_data(1).unwrap().status, "done");

        sync_timeline(&model, vec![row("a", "done")]);
        assert_eq!(keys(&model), ["a"]);
    }

    fn att(id: i32) -> AttentionRow {
        AttentionRow {
            key: format!("attention:{id}").into(),
            id,
            ..Default::default()
        }
    }

    #[test]
    fn attention_sync_keeps_order_without_duplicates() {
        let model = VecModel::from(vec![att(1), att(2), att(3)]);
        sync_attention(&model, vec![att(1), att(3), att(4)]);
        let ids: Vec<i32> = model.iter().map(|r| r.id).collect();
        assert_eq!(ids, [1, 3, 4]);

        sync_attention(&model, vec![att(4), att(1)]);
        let ids: Vec<i32> = model.iter().map(|r| r.id).collect();
        assert_eq!(ids, [4, 1]);
    }
}
