# Changelog

Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [SemVer](https://semver.org/). Betas are numbered
`X.Y.Z-beta.N`.

## [Unreleased]

## [0.0.1-beta.3] - 2026-12-03

### Added
- **Automatic updates.** Flowba checks GitHub when it opens and every 6 hours.
  When a newer version is out, **Actualizar** (update) downloads it, checks it
  against the release's `SHA256SUMS.txt`, installs it and reopens Flowba;
  history, settings and the Claude Code connection are kept (the hook is
  refreshed on its own). Portable copies get a link to the download page.
- **Configuración** (settings), from the gear at the bottom of the sidebar:
  - *Conexiones*: Claude Code status, connect, update and disconnect.
  - *Actualizaciones*: current version, "check now" and a switch to turn the
    automatic check off.
  - *Datos*: where the history is stored, with a button to open the folder.
- Preferences are kept in `preferences.json` in Flowba's data folder.

Updating from beta.2 or earlier is manual one last time: install beta.3 over
it with the setup / `.dmg`.

## [0.0.1-beta.2] - 2026-12-03

### Added
- **▶ Continuar** (Continue) above the timeline of a selected session: opens a
  terminal in the session's folder running `claude --resume <id>`. If the
  session still looks open, Flowba asks first, so you don't end up with two
  terminals on the same conversation.
- **+ Nueva sesión** (new session) in the sidebar: pick a folder in the system
  dialog, or start **Sin proyecto** (without a project) in
  `~/Flowba/Sin proyecto`. The **+** next to each project opens a new session
  in that project's folder.
- **Eliminar** (delete) a session from Flowba, after confirming: removes its
  timeline and inbox items. Claude Code's own history is kept, so it can still
  be resumed with `claude --resume`.
- Welcome screen when there are no sessions yet, with buttons to open the
  first one.

Terminals open with `cmd` on Windows and Terminal.app on macOS (macOS asks
once for permission to control Terminal).

## [0.0.1-beta.1] - 2026-12-03

First public beta.

### Added
- Desktop window (Rust + Slint) with a sidebar of projects and sessions, a
  real-time global timeline and an attention inbox.
- Capture through Claude Code's official hooks: session start and end,
  prompts, tools (start, finish, failure), permission requests, notifications
  and end of turn.
- Local history in SQLite; kept across restarts and never leaves your machine.
- Timeline that joins each tool's start and finish, groups consecutive reads,
  searches and edits, and keeps what Claude did (observed) apart from what it
  declared (plans, TodoWrite).
- Persistent attention inbox: permissions, waiting for input and blocks
  (Claude ended its turn right after a failure). Click an item to see its
  session; per-session badges; pending count in the window title; taskbar
  flash / Dock bounce.
- **Conectar** (Connect) button in the app: registers the hook in
  `~/.claude/settings.json` after backing it up, without touching the rest of
  the configuration; **Desconectar** (Disconnect) removes it.
- Windows installer (per user, no admin), portable zip, and a universal macOS
  `.dmg`.
