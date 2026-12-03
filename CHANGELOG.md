# Changelog

Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [SemVer](https://semver.org/). Betas are numbered
`X.Y.Z-beta.N`.

## [Unreleased]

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
