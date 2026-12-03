<p align="center">
  <img src="assets/icons/flowba-256.png" width="128" alt="Flowba">
</p>

<h1 align="center">Flowba</h1>
<p align="center"><b>One place. Every agent. Full control.</b></p>

Flowba is a local desktop app for supervising several
[Claude Code](https://claude.com/claude-code) sessions from a single window:
what each agent is doing, in which project, and what it needs from you.

- **One card per session**, ordered by what needs you: its name, project and
  one line ("Te espera: permiso…", "Trabajando · Editar x.rs", "Lista · …").
  Search them, open one to read Claude's last message and what its latest turn
  did; the full timeline of prompts, tools and files is behind *Ver actividad*.
- **Attention inbox**: permission requests, waits, blocks and turns that
  finished while you were away stay pending until you deal with them. A long
  turn that ends in the background flashes the taskbar.
- **Names that say what a session is about**: yours (pinned), Claude Code's
  title, or an optional one written by Claude Code itself.
- **Work inside Flowba**: start or continue sessions without a terminal; write, see the answer and allow or deny with buttons. Terminals stay available as a secondary option
  (`claude --resume`). Start sessions in any folder or without a project, and
  delete the ones you no longer need from Flowba.
- **Local and private**: reads Claude Code's official hooks and stores
  everything in SQLite on your machine. No servers, no account, no telemetry.
- **Updates itself**: checks GitHub for new versions, verifies the download
  against the release's SHA-256 sums and restarts on the new one. The check is
  Flowba's only internet connection, sends nothing about you, and can be
  turned off in *Configuración* (settings).

> Status: **beta** (`0.0.1-beta.3`). Windows 10/11 and macOS 11+.
> The interface is in Spanish for now.

## Install
Download the latest version from
[Releases](https://github.com/baiest/flowba/releases):

| System | File |
|---|---|
| Windows | `Flowba-<version>-windows-x64-setup.exe` (or the portable `.zip`) |
| macOS (Apple Silicon and Intel) | `Flowba-<version>-macos-universal.dmg` |

Betas are not code-signed yet: Windows shows *"Windows protected your PC"*
(*More info → Run anyway*), and macOS asks you to confirm in *System
Settings → Privacy & Security → Open Anyway*. Step-by-step instructions are in
each release's notes.

Then open Flowba and click **Conectar** (*Connect*). Flowba adds its hooks to
`~/.claude/settings.json` (after backing it up, without touching anything
else). Claude Code sessions you start from then on show up in Flowba.

From 0.0.1-beta.3 on, new versions install themselves: Flowba shows
*"Flowba X disponible"* (available) and **Actualizar** (update) does the rest.
Copies run from the portable zip only get a link to the download page.

## How it works
```
Claude Code ──hook (JSON on stdin)──▶ flowba-hook ──▶ SQLite ◀── Flowba (window)
```
- `flowba-hook` is a small executable Claude Code calls on every event. It
  validates the JSON, normalizes it and stores it without duplicates. It never
  prints anything and never fails, so it cannot get in Claude's way.
- The window reads the database every half second and projects sessions, cards and the timeline.

Layered architecture (domain / application / infrastructure / interface), with
injected ports (the database is swappable) and an event bus with observers.
See `src/`.

## Build from source
Requirements: stable Rust; on Windows, Visual Studio Build Tools (C++).

```
cargo test
cargo run --bin flowba
```

To register the hook of your local build: `cargo run --bin flowba-hook -- install`
(or the app's **Conectar** button).

Useful variables: `FLOWBA_DATA_DIR` (data folder) and `FLOWBA_DB` (database
path).

## Releasing
See [docs/RELEASING.md](docs/RELEASING.md) and the test checklist
[docs/e2e-checklist.md](docs/e2e-checklist.md).

## License
[MIT](LICENSE)
