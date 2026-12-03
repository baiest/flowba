//! Sample data for the UI prototype.
//!
//! Replaced by real hook events read from SQLite in later phases.

use crate::{AttentionRow, SidebarRow, TimelineRow};

pub struct SampleData {
    pub sidebar: Vec<SidebarRow>,
    pub timeline: Vec<TimelineRow>,
    pub attention: Vec<AttentionRow>,
}

struct SampleSession {
    id: &'static str,
    project: &'static str,
    label: &'static str,
    cwd: &'static str,
    status: &'static str,
    ago: &'static str,
}

const SESSIONS: &[SampleSession] = &[
    SampleSession {
        id: "s-api",
        project: "Loyall",
        label: "Refactor de campañas push",
        cwd: r"C:\dev\loyall\api",
        status: "active",
        ago: "ahora",
    },
    SampleSession {
        id: "s-web",
        project: "Loyall",
        label: "Formulario de registro",
        cwd: r"C:\dev\loyall\web",
        status: "waiting",
        ago: "hace 2 min",
    },
    SampleSession {
        id: "s-disco",
        project: "disco",
        label: "Migrar tests a vitest",
        cwd: r"C:\dev\disco",
        status: "error",
        ago: "hace 5 min",
    },
    SampleSession {
        id: "s-flowba",
        project: "flowba",
        label: "Fase 1: ventana Slint",
        cwd: r"C:\dev\flowba",
        status: "done",
        ago: "hace 11 min",
    },
];

fn session(id: &str) -> &'static SampleSession {
    SESSIONS
        .iter()
        .find(|s| s.id == id)
        .expect("sample event references unknown session")
}

#[allow(clippy::too_many_arguments)]
fn event(
    session_id: &str,
    time: &str,
    description: &str,
    kind: &str,
    status: &str,
    origin: &str,
    tool: &str,
    command: &str,
    files: &str,
    result: &str,
    grouped: i32,
) -> TimelineRow {
    let s = session(session_id);
    TimelineRow {
        session_id: s.id.into(),
        session_label: format!("{} · {}", s.project, s.label).into(),
        time: time.into(),
        description: description.into(),
        kind: kind.into(),
        status: status.into(),
        origin: origin.into(),
        tool: tool.into(),
        command: command.into(),
        files: files.into(),
        result: result.into(),
        grouped,
        expanded: false,
    }
}

fn sidebar() -> Vec<SidebarRow> {
    let mut rows = Vec::new();
    let mut last_project = "";
    for s in SESSIONS {
        if s.project != last_project {
            rows.push(SidebarRow {
                is_header: true,
                label: s.project.to_uppercase().into(),
                detail: Default::default(),
                ago: Default::default(),
                status: Default::default(),
                session_id: Default::default(),
            });
            last_project = s.project;
        }
        rows.push(SidebarRow {
            is_header: false,
            label: s.label.into(),
            detail: s.cwd.into(),
            ago: s.ago.into(),
            status: s.status.into(),
            session_id: s.id.into(),
        });
    }
    rows
}

/// Number of sample sessions in each status.
pub fn sessions_with_status(status: &str) -> i32 {
    SESSIONS.iter().filter(|s| s.status == status).count() as i32
}

pub fn total_sessions() -> i32 {
    SESSIONS.len() as i32
}

pub fn load() -> SampleData {
    // Newest first, as the timeline shows them.
    let timeline = vec![
        event(
            "s-api",
            "10:42:18",
            "Ejecutando tests del módulo campaigns",
            "herramienta",
            "active",
            "observed",
            "Bash",
            "cargo test campaigns::",
            "",
            "",
            1,
        ),
        event(
            "s-api",
            "10:41:55",
            "Editó 3 archivos",
            "herramienta",
            "done",
            "observed",
            "Edit",
            "",
            "src/campaigns/mod.rs\nsrc/campaigns/push.rs\nsrc/campaigns/schedule.rs",
            "OK",
            3,
        ),
        event(
            "s-web",
            "10:40:02",
            "Solicita permiso para ejecutar npm install",
            "permiso",
            "waiting",
            "observed",
            "Bash",
            "npm install zod",
            "",
            "Esperando aprobación",
            1,
        ),
        event(
            "s-api",
            "10:39:30",
            "Plan: separar programación de envíos del dispatcher",
            "intención",
            "done",
            "declared",
            "",
            "",
            "",
            "",
            1,
        ),
        event(
            "s-disco",
            "10:37:12",
            "Falló la ejecución de tests",
            "herramienta",
            "error",
            "observed",
            "Bash",
            "npx vitest run",
            "",
            "exit code 1 — 4 tests fallidos en src/player.test.ts",
            1,
        ),
        event(
            "s-disco",
            "10:35:40",
            "Leyó 5 archivos",
            "herramienta",
            "done",
            "observed",
            "Read",
            "",
            "package.json\nvite.config.ts\nsrc/player.ts\nsrc/player.test.ts\njest.config.js",
            "",
            5,
        ),
        event(
            "s-flowba",
            "10:31:09",
            "Sesión finalizada",
            "sesión",
            "done",
            "observed",
            "",
            "",
            "",
            "",
            1,
        ),
        event(
            "s-web",
            "10:28:44",
            "Sesión iniciada",
            "sesión",
            "active",
            "observed",
            "",
            "",
            "",
            "",
            1,
        ),
    ];

    let attention = vec![
        AttentionRow {
            id: 1,
            session_label: "Loyall · Formulario de registro".into(),
            time: "10:40:02".into(),
            kind: "permiso".into(),
            message: "Claude necesita permiso para usar Bash: npm install zod".into(),
        },
        AttentionRow {
            id: 2,
            session_label: "disco · Migrar tests a vitest".into(),
            time: "10:37:30".into(),
            kind: "bloqueo".into(),
            message: "Claude está esperando tu respuesta tras el fallo de tests.".into(),
        },
    ];

    SampleData {
        sidebar: sidebar(),
        timeline,
        attention,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_timeline_event_belongs_to_a_sidebar_session() {
        let data = load();
        for ev in &data.timeline {
            assert!(
                data.sidebar
                    .iter()
                    .any(|r| !r.is_header && r.session_id == ev.session_id),
                "event {} has no session in sidebar",
                ev.description
            );
        }
    }

    #[test]
    fn sidebar_groups_sessions_under_one_header_per_project() {
        let rows = sidebar();
        let headers: Vec<_> = rows.iter().filter(|r| r.is_header).collect();
        assert_eq!(headers.len(), 3);
        assert!(rows[0].is_header, "first row must be a project header");
    }

    #[test]
    fn statuses_are_known_values() {
        let known = ["active", "waiting", "error", "done"];
        let data = load();
        for ev in &data.timeline {
            assert!(known.contains(&ev.status.as_str()), "{}", ev.status);
        }
    }
}
