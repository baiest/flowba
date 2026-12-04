# Changelog

Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [SemVer](https://semver.org/). Betas are numbered
`X.Y.Z-beta.N`.

## [Unreleased]

### Added
- **A session's pull requests.** The PRs a session opened or linked (any
  `github.com/…/pull/N` its tools printed or Claude wrote) and those of its
  own branch show in the session, newest first: state (Abierto, Borrador,
  Fusionado, Cerrado), checks, conflicts and review. A click opens it on
  GitHub. Its card carries a tag with the newest one (`#29 +1`), red when
  its checks fail or it conflicts, amber while they run. Read with GitHub CLI
  (`gh`) and your own sign-in: the session you look at every 30 s, the rest
  every few minutes.
- **Write while Claude works.** The message box stays open during a turn.
  What you send waits above the box ("En cola") and goes, all together, as
  soon as the turn ends. **Enviar ya** stops the turn so it goes now; the
  cross takes a message out of the queue.

### Fixed
- **A card and its session say the same thing.** A Claude Desktop plan no
  longer shows a step still under way after the turn ended (its app checks
  it off without telling anyone; Flowba now does the same). "Tú:" skips the
  messages your tools add (`<task-notification>`, `<system-reminder>`...)
  and shows what you typed. Links and marks in the card's line read as
  text. A closed session says "Cerrada" and keeps its last message instead
  of "En pausa" over "Cerrada".

## [0.0.1-beta.5] - 2026-12-04

### Added
- **Each card says what is going on, without opening it.** What it is doing
  and on what ("Ejecutando cargo test · 8 min", "Editando callback.ts"), what
  you last asked it ("Tú: …"), and its plan when Claude keeps one: a progress
  bar with "2/5" and the steps around the current one (done, under way,
  still to do). The plan is read from `TodoWrite`, `TaskCreate`/`TaskUpdate`
  and Claude Desktop's step list; a finished plan clears on your next message.
- **Error log.** Flowba writes what it cannot show on screen to
  `logs/flowba.log` in its data folder: every panic, on any thread, with its
  source location and backtrace, and errors that used to be dropped (title
  generation, renaming, inbox updates). Claude Code's own error output and
  lines Flowba cannot read go to `logs/claude.log`. Both rotate at 1 MiB.
- **Crash notice.** If the previous run ended without closing, a banner says so
  and opens the log in one click. **Ajustes → Datos → Ver registro de
  errores** opens it at any time.

- **Model, effort and mode per session.** Under the message box, three pickers
  (**Modo**, **Modelo**, **Esfuerzo**) choose how Claude works: Manual,
  Ediciones, Plan or Auto; Fable, Opus, Sonnet, Haiku or Claude's default; and
  effort from Bajo to Máx. Changes apply to the running session at once,
  are kept for when you continue it, and become the default for new
  sessions. When Claude leaves plan mode by itself, the picker follows.

- **Sub-agents as cards.** When Claude launches sub-agents, the session shows
  one card each above the message box: what it is for, what it is doing now
  ("Buscando *"), how far it got (tools, time, tokens) and, when done, its
  report. Their messages no longer mix into Claude's answer.

- **A branch per session, when it starts changing code.** In a git repository,
  Claude opens a worktree and branch of its own right before its first change
  to the code, named after the task (`worktree-arreglar-login`, under
  `.claude/worktrees/`, kept out of `git status`). Questions and reading need
  no branch. Parallel sessions never edit the same files, and **Continuar**
  picks the branch up again. The session stays listed under its project,
  with a branch tag (fork icon and its name).
  **Eliminar rama** removes the folder and the branch in one click, and asks
  first when that would lose uncommitted files or commits not merged into any
  other branch. Deleting the session removes its branch too. Turn it off in the
  new-session menu (**Rama propia al cambiar código**); folders outside git
  work as before.

### Changed
- **The pickers say what you get, with icons.** No more "Predeterminado":
  when a session picks no model or effort, the pickers show Claude Code's
  own setting (for example "Opus Plan" and "Bajo" from `~/.claude/settings.json`).
  New model choice: Opus Plan. Their arrows are always shown, so hovering no
  longer shifts the row.
- **Data moved to `%USERPROFILE%\.flowba` (Windows).** Claude Desktop is a
  packaged app, and Windows gives packaged apps, and every process they start,
  a private copy of `AppData`. Sessions run from Claude Desktop were recorded
  into that copy, so Flowba never showed them, and Flowba started from Claude
  Desktop saw different data. On first start Flowba copies its database and
  preferences to the new folder, keeps the old one as a backup (with a
  `MOVED.txt` note), and points the hook at the new place.
- **Quieter message box.** One rounded row with the send button inside; the
  model, effort and mode sit under it as plain text, like Claude Desktop.
- Flowba's own naming calls never show up as sessions, even with a hook
  installed by an older Flowba (they are forgotten on sight).
- **Write from anywhere.** The message box is always there. Over a folder's
  cards it starts a new session in that folder with what you wrote; inside a
  session Flowba is not running, it reopens the session and sends it (asking
  first if the session still looks open elsewhere). The pickers there choose
  how it will start.
- **Session names say what the session is about.** Claude names each session
  like a task ("Reducir tiempos del pipeline y release") instead of showing the
  first message cut at 60 characters. It is now on by default (turn it off in
  **Ajustes**), takes a second look at the third message, and on startup also
  names sessions used in the last day.
- `hook.log` entries use a readable local timestamp instead of milliseconds.
- **Permission requests wait in line.** A second request no longer replaces
  the first (which then never got an answer and left the session stuck); the
  banner shows the oldest one, says which sub-agent asks, and how many wait.
- When a background sub-agent finishes and Claude answers again by itself,
  the new answer replaces the old one instead of being appended to it.
- **The message box wraps.** Long text no longer widens the window: it wraps,
  the box grows up to about eight lines and then scrolls. Enter sends,
  Shift+Enter starts a new line.
- **Folders, then cards.** The sidebar lists only project folders, with how
  many sessions each has, a dot when one is working and a count of what waits
  for you. Picking one shows its sessions as cards side by side, filling the
  window; **Todas las sesiones** shows every folder's. A card opens the
  session; **←** goes back. The global timeline is the **Actividad** tab.
- **The inbox is a bell.** The right-hand column is gone: a bell with a count
  opens the pending items over the page.
- **Short approval prompts.** "Ejecutar cargo test", "Editar main.rs": one
  line instead of the whole command; **Detalle** shows all of it.
- **Icon actions.** Changes, terminal, new session here, rename, delete and
  delete branch are icon buttons (their name shows on hover).
- **Cambios** only shows when the session's folder has changes (checked in the
  background every few seconds).
- **Limpiar ramas** (broom, in a folder's header) removes the branch of every
  session there that would lose nothing; sessions open in Flowba and branches
  with work stay.

## [0.0.1-beta.4] - 2026-12-03

### Added
- **One card per session** replaces the project-grouped list. Each card shows
  the session's name, project, how long ago, and one line: what it needs from
  you ("Te espera: …"), what it is doing ("Trabajando · …") or how it ended
  ("Lista · …"). Cards are ordered by what needs you first: waiting for you,
  finished and not seen yet, working, idle.
- **Search box** above the cards (name, project; accents and case ignored).
- **Session detail**: Claude's last message in full, a summary of its latest
  turn ("2 archivos editados · 1 comando") and the old timeline behind
  **Ver actividad**.
- **Finished turns in the inbox.** A session whose turn ended and that you have
  not opened since appears in *Requiere atención* as **terminó** until you open
  it or press **Marcar visto**.
- **Notification when a long turn ends.** If Flowba is in the background and
  the turn took 30 s or more, the taskbar button flashes (Dock bounce on
  macOS), once per turn. A switch in *Configuración* turns it off; the
  threshold is `notify_after_secs` in `preferences.json`.
- **Session names that say what they are about.** Priority: the name you
  typed (**Renombrar**, never overwritten) > the title Claude Code sends >
  a name generated by Flowba > your first prompt.
- **Generated names (off by default).** *Nombrar las sesiones con Claude* in
  *Configuración* asks Claude Code (`claude -p`, small model, your own login
  and quota) for a 3 to 6 word name after a finished turn and refreshes it every
  10 prompts. Those calls are not saved as sessions and Flowba's hook ignores
  them (`FLOWBA_INTERNAL`). Snippets of the conversation go to Anthropic, as in
  your normal sessions.
- The hook now stores Claude's last message and the session title
  (database migration 2; existing history is kept).

- **Sessions run inside Flowba, no terminal windows.** **Nueva sesión** and
  **Continuar** start Claude Code in the background (`claude -p` with
  `stream-json`; see `docs/claude-stream-protocol.md`). You write in the box
  at the bottom of the session, watch the answer arrive, and answer
  permission requests with **Permitir / Siempre en esta sesión / Negar**.
  **Interrumpir** cuts a running turn. Quitting Flowba or deleting a session
  closes its process. **Abrir en terminal** keeps the old way as a secondary
  button. Sessions started in an outside terminal are still seen through the
  hooks; **Continuar** reopens them inside Flowba.
- **Less text, more icons.** Each session shows what it is doing as one icon
  (thinking, editing, running, reading, searching, waiting, blocked, ready,
  paused) that breathes while it works and blinks while it waits for you.
  Counts of edited files, commands, reads and errors are chips; Claude's last
  message is folded to two lines (**Ver todo**).
- **Cambios**: a viewer for what changed in the code. Open it from the
  **Cambios** button or the pencil chip; it follows the files on its own and lists every file that differs from
  the last commit (untracked ones too) with +/- counts, and shows the selected
  file's diff with additions in green, removals in red and line numbers. It
  runs `git diff` on the session's folder (a worktree works too); nothing is
  stored. Needs `git` and a repository.
- **Sessions grouped by folder** in the sidebar, each folder foldable.
- In a session the writing box and permission buttons sit at the bottom and
  the activity (hidden by default) reads oldest first.

### Fixed
- Finding `claude` no longer depends on the shell's `PATH`: an app opened from
  Finder or the Start menu also looks in `~/.local/bin`, `~/.claude/local`,
  Homebrew and a few other usual places.

### Changed
- The per-project **+** is now **Nueva sesión aquí** in the session header.
- Errors in code are typed and in English; the interface translates them.
- The "observado" tag on every event is gone; only "declarado" is shown.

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
