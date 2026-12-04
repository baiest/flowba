//! Session names that explain themselves and stay current.
//!
//! The title a person typed always wins, then the one Claude Code sends, then
//! one Flowba generates (on unless turned off), then the first prompt. This module decides
//! *when* a generated name is worth asking for; the port [`TitleGenerator`]
//! says *how* (see `infrastructure::claude_titles`).

use std::collections::HashMap;
use std::fmt;

use super::normalize::truncate;
use super::timeline::{EntryKind, Timeline};
use crate::domain::{Millis, Session, SessionId, SessionStatus, TitleSource};

/// A session is named after its first turn and named again at this prompt:
/// the first message often says little ("hola", "mira esto").
pub const SECOND_LOOK_AT_TURN: usize = 3;
/// After that, a generated name is refreshed after this many new prompts.
pub const REFRESH_EVERY_TURNS: usize = 10;
/// On startup, sessions whose last turn ended this recently are named too,
/// so the ones in use get a useful name; older history is left as it is.
pub const STARTUP_LOOKBACK_MS: Millis = 24 * 60 * 60 * 1000;
pub const TITLE_MAX_CHARS: usize = 60;
const RECENT_PROMPTS: usize = 3;
const PROMPT_MAX_CHARS: usize = 300;
const MESSAGE_MAX_CHARS: usize = 600;

/// What the generator gets to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleRequest {
    pub first_prompt: String,
    pub recent_prompts: Vec<String>,
    pub last_message: Option<String>,
    /// The name it has now, if any, to keep when the topic did not move.
    pub current: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleError {
    /// The tool that writes names is not there (not installed, no login...).
    Unavailable(String),
    /// It ran but did not give a usable name.
    Failed(String),
}

impl fmt::Display for TitleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(e) => write!(f, "title generator unavailable: {e}"),
            Self::Failed(e) => write!(f, "title generator failed: {e}"),
        }
    }
}

impl std::error::Error for TitleError {}

pub trait TitleGenerator: Send + Sync {
    fn generate(&self, request: &TitleRequest) -> Result<String, TitleError>;
}

/// The model's raw answer as a title: first non-empty line, no quotes, labels
/// or final period, bounded. `None` when nothing usable is left.
pub fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line
        .strip_prefix("Título:")
        .or_else(|| line.strip_prefix("Title:"))
        .unwrap_or(line);
    let line = line
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '«' | '»' | '*' | '#'))
        .trim_end_matches('.')
        .trim();
    (!line.is_empty()).then(|| truncate(line, TITLE_MAX_CHARS))
}

/// The prompt Flowba sends to the model. Spanish in, Spanish out: the title
/// follows the language of the conversation.
pub fn title_prompt(request: &TitleRequest) -> String {
    let mut text = String::from(
        "Pon nombre a esta sesión de programación como lo pondrías en una lista de \
         tareas, para reconocerla de un vistazo entre muchas: verbo + qué concreto, \
         de 2 a 6 palabras, en el idioma de la conversación. Por ejemplo: \
         \"Arreglar timeout del login\", \"Selector de modelo en el compositor\", \
         \"Revisar costes del pipeline de CI\". Nombra la tarea real, no la pregunta; \
         nada genérico como \"sesión\", \"ayuda\", \"consulta\" ni el nombre del \
         proyecto. Responde solo con el nombre, sin comillas ni punto final.\n\n",
    );
    text.push_str(&format!("Primer mensaje: {}\n", request.first_prompt));
    for prompt in &request.recent_prompts {
        text.push_str(&format!("Mensaje reciente: {prompt}\n"));
    }
    if let Some(message) = &request.last_message {
        text.push_str(&format!("Última respuesta de Claude: {message}\n"));
    }
    if let Some(current) = &request.current {
        text.push_str(&format!(
            "Título actual: {current}\nSi sigue describiendo bien la sesión, repítelo igual.\n"
        ));
    }
    text
}

/// Decides which sessions are due for a generated name.
#[derive(Debug)]
pub struct TitleRefresher {
    /// Only turns that end after this moment are considered, so starting
    /// Flowba never names a whole history.
    since: Millis,
    /// Prompt count when each session was last asked about.
    asked_at: HashMap<SessionId, usize>,
}

impl TitleRefresher {
    pub fn new(since: Millis) -> Self {
        Self {
            since,
            asked_at: HashMap::new(),
        }
    }

    /// Requests to make now. Never for a session whose turn is running, nor
    /// over a name the person typed or Claude Code supplied. A session is asked
    /// about after its first finished turn, again at [`SECOND_LOOK_AT_TURN`]
    /// prompts and then every [`REFRESH_EVERY_TURNS`]; a failed attempt is not
    /// retried sooner.
    pub fn due(
        &mut self,
        sessions: &[Session],
        timeline: &Timeline,
    ) -> Vec<(SessionId, TitleRequest)> {
        let mut out = Vec::new();
        for session in sessions {
            let digest = &session.digest;
            let replaceable = matches!(
                digest.title_source,
                None | Some(TitleSource::Prompt | TitleSource::Generated)
            );
            let finished_turn = digest.last_message_at.is_some_and(|at| at >= self.since);
            let idle = matches!(session.status, SessionStatus::Waiting | SessionStatus::Done);
            if !(replaceable && finished_turn && idle) {
                continue;
            }
            let prompts = prompts_of(timeline, &session.id);
            let turns = prompts.len();
            let due = match self.asked_at.get(&session.id) {
                None => true,
                Some(&before) if before < SECOND_LOOK_AT_TURN => turns >= SECOND_LOOK_AT_TURN,
                Some(&before) => turns >= before + REFRESH_EVERY_TURNS,
            };
            let Some(first) = prompts.first() else {
                continue;
            };
            if !due {
                continue;
            }
            self.asked_at.insert(session.id.clone(), turns);
            out.push((
                session.id.clone(),
                TitleRequest {
                    first_prompt: truncate(first, PROMPT_MAX_CHARS),
                    recent_prompts: prompts
                        .iter()
                        .skip(1)
                        .rev()
                        .take(RECENT_PROMPTS)
                        .rev()
                        .map(|p| truncate(p, PROMPT_MAX_CHARS))
                        .collect(),
                    last_message: digest
                        .last_message
                        .as_deref()
                        .map(|m| truncate(m, MESSAGE_MAX_CHARS)),
                    current: digest.title.clone(),
                },
            ));
        }
        out
    }
}

/// Whether `cwd` is `dir` or inside it, the way Windows compares paths (case
/// and slash direction don't matter). Used to spot Flowba's own naming calls,
/// which run in its `titles` folder, when an older hook records them anyway.
pub fn is_inside(dir: &str, cwd: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let (dir, cwd) = (norm(dir), norm(cwd));
    !dir.is_empty() && (cwd == dir || cwd.starts_with(&format!("{dir}/")))
}

/// The session's prompts, oldest first.
fn prompts_of(timeline: &Timeline, id: &SessionId) -> Vec<String> {
    let mut prompts: Vec<String> = timeline
        .newest_first()
        .filter(|e| &e.session_id == id && e.kind == EntryKind::Prompt)
        .map(|e| {
            e.description
                .strip_prefix("Prompt: ")
                .unwrap_or(&e.description)
                .to_string()
        })
        .collect();
    prompts.reverse();
    prompts
}

/// Asks the generator and stores the answer as a generated title. Returns
/// whether it was applied (a higher-priority title may have appeared meanwhile).
pub fn generate_and_store(
    generator: &dyn TitleGenerator,
    store: &dyn super::ports::SessionStore,
    id: &SessionId,
    request: &TitleRequest,
    now: Millis,
) -> Result<bool, TitleError> {
    let raw = generator.generate(request)?;
    let title = clean_title(&raw).ok_or_else(|| TitleError::Failed("empty answer".into()))?;
    store
        .set_title(id, &title, TitleSource::Generated, now)
        .map_err(|e| TitleError::Failed(e.message().to_string()))
}
