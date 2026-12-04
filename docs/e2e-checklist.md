# End-to-end release test

Go through this on **Windows** and on **macOS** with the files from the draft
release, on a machine (or user account) where Flowba is not installed yet.
Tick each item; if one fails, note the version, the system and what happened.

Keep a terminal with Claude Code and any test project at hand. The app's
interface is in Spanish; its labels are quoted as they appear, with a
translation.

## 1. Download
- [ ] Checksums match `SHA256SUMS.txt`
      (`Get-FileHash` on Windows, `shasum -a 256` on macOS).

## 2. Install
**Windows**
- [ ] The installer runs (after *More info → Run anyway*).
- [ ] It does not ask for administrator rights.
- [ ] **Flowba** is in the Start menu, with the hex icon.
- [ ] The portable zip also runs `flowba.exe`.

**macOS**
- [ ] The `.dmg` shows Flowba and the Applications shortcut; dragging works.
- [ ] After *System Settings → Privacy & Security → Open Anyway*, the app opens.
- [ ] The hex icon shows in the Dock and in Applications.

## 3. First launch
- [ ] The banner *"Flowba aún no está conectado a Claude Code"* (not connected) appears.
- [ ] Bottom left: *Sin conectar* (not connected) and the right `Flowba v<version>`.
- [ ] The *Bienvenido a Flowba* (welcome) card explains how to start; its first
      step turns into a check once connected. No errors; the status strip says
      `en vivo · SQLite` (live).

## 4. Connect
- [ ] **Conectar** (*Connect*) → the banner disappears and the bottom left
      says *Conectado a Claude Code* (connected).
- [ ] `~/.claude/settings.json` has `flowba-hook` hooks for 9 events.
- [ ] Your other hooks and settings are unchanged.
- [ ] There is a `settings.json.flowba-bak-<number>` identical to the original (if one existed).

## 5. Live session
Start a **new** Claude Code session in the test project.
- [ ] A card for the session appears in the sidebar within ~1 s, with its
      project name.
- [ ] After sending a prompt, the card's name is Claude Code's title for the
      session or, without one, the start of the prompt.
- [ ] Using a tool shows a green card that then turns done.
- [ ] Several reads in a row are grouped ("Leyó N archivos" — read N files).
- [ ] *Ver detalle* (show details) shows tool, command, files and result.
- [ ] An MCP tool shows as "MCP server · tool".
- [ ] Selecting the card shows Claude's last message and, under **Ver actividad**
      (show activity), the timeline with the *Herramientas* / *Permisos* /
      *Errores* filters (tools / permissions / errors).

## 6. Attention inbox
- [ ] Ask for something that needs permission: a **permiso** (permission)
      item appears and the window title says "Flowba · 1 pendiente".
- [ ] With Flowba in the background when an item arrives: the taskbar button
      flashes (Windows) or the Dock icon bounces (macOS).
- [ ] Approving in the terminal makes the item go away on its own.
- [ ] Ask for a command that fails (e.g. `exit 1`) and let Claude finish its
      turn: a **bloqueo** (block) item with the error appears. A new prompt
      resolves it.
- [ ] Interrupting with Esc does **not** create a block; the session is waiting.
- [ ] Clicking an item shows its session in the timeline.
- [ ] The amber badge with the count appears on the session's card.
- [ ] Let a turn finish without opening the session: a **terminó** (finished)
      item appears in the inbox and the card says "Lista · …" with Claude's
      first line. Opening the session, or **Marcar visto** (mark as seen),
      removes it.
- [ ] A turn that ended while Flowba was already open and focused on that
      session does not leave an item behind.
- [ ] **Marcar atendido** (mark as handled) removes it, and it stays gone after
      restarting Flowba.

## 7. Continue and new sessions
- [ ] Select a **finished** session → **▶ Continuar** (continue) opens a terminal
      in its folder with `claude --resume <id>`, and the conversation continues.
- [ ] The resumed session's new events show up in Flowba.
- [ ] Select a session that is **still open** → **▶ Continuar** shows a warning;
      *Cancelar* (cancel) closes it, *Continuar igual* (continue anyway) opens
      the terminal.
- [ ] **Nueva sesión aquí** (new session here) in a session's header opens
      `claude` in that session's folder.
- [ ] Sidebar **+ Nueva sesión** → *Elegir carpeta…* (choose folder) opens the
      system dialog; choosing a folder opens `claude` there, cancelling does
      nothing.
- [ ] Sidebar **+ Nueva sesión** → *Sin proyecto* (no project) creates
      `~/Flowba/Sin proyecto` and opens `claude` there; those sessions are
      show *Sin proyecto* as their project.
- [ ] The welcome card's buttons do the same.
- [ ] **Eliminar** (delete) on a finished session asks first; *Cancelar* keeps
      it, *Eliminar* removes it from the sidebar, the timeline and the inbox,
      and it stays gone after restarting Flowba.
- [ ] After deleting, `claude --resume <id>` in a terminal still resumes it
      (and it shows up in Flowba again).
- [ ] Folders with spaces in their name work.
- [ ] macOS: the first time, macOS asks to let Flowba control Terminal; after
      allowing it, the terminal opens.
- [ ] Without Claude Code installed (or not on `PATH`), Flowba shows a red note
      saying `claude` was not found (Windows).

## 8. Settings and updates
- [ ] The gear at the bottom of the sidebar opens *Configuración* (settings);
      *Volver al timeline* (back) returns.
- [ ] *Conexiones → Claude Code* shows the connection state; *Desconectar*
      and *Conectar* work from there.
- [ ] *Actualizaciones → Buscar ahora* (check now) answers *Estás al día*
      (up to date) or offers a newer version.
- [ ] Turning *Buscar actualizaciones automáticamente* off survives a restart.
- [ ] *Datos → Abrir carpeta* opens the folder with `flowba.db`.
- [ ] With an older version installed (or `FLOWBA_UPDATE_FROM=<older>`), a
      green *"Flowba X disponible"* banner appears; *Más tarde* hides it.
- [ ] **Actualizar** shows the download progress, closes Flowba and reopens
      the new version by itself; the footer shows the new version, history is
      intact and Claude Code is still connected.
- [ ] A portable copy shows **Descargar** (download), which opens the
      release page.

## 9. Cards, names and notifications
- [ ] Cards are ordered: waiting for you, finished and not seen, working, idle.
- [ ] The search box filters by name or project (try without accents or in
      capitals); the **×** clears it; with no match it says *Ninguna sesión
      coincide.*
- [ ] **Renombrar** (rename) opens the name with the text selected; Enter
      saves it (also in the card), Esc cancels. The new name survives more
      prompts and a restart, and Claude Code's title does not replace it.
- [ ] With Flowba in the background, a turn of 30 s or more that ends makes the
      taskbar button flash (Dock bounce on macOS); a short turn does not.
- [ ] *Configuración → Avisarme cuando Claude termine un turno largo* off: no
      flash. It survives a restart.
- [ ] *Nombrar las sesiones con Claude* is **off** by default. Turn it on and
      finish a turn: within seconds the card gets a short name; no extra
      session appears in Flowba nor in `claude --resume`.

## 9a. Folders and cards
- [ ] The sidebar shows folders only, each with its session count; a green dot
      while one works and an amber count when one waits for you.
- [ ] Picking a folder shows its sessions as cards side by side; widening the
      window adds columns. **Todas las sesiones** shows all of them, each card
      tagged with its project.
- [ ] A card opens the session; **←** comes back to the same folder.
- [ ] **Actividad** shows the timeline with its filters; **Sesiones** returns.
- [ ] The bell shows the pending count; it opens the inbox over the page,
      clicking outside or **×** closes it, and an item opens its session.
- [ ] A permission request reads like "Ejecutar cargo test" / "Editar
      main.rs"; **Detalle** shows the whole command.
- [ ] The diff icon (**Cambios**) is hidden in a clean folder and appears
      within ~5 s of a file changing.
- [ ] Hovering each icon in a session's header shows its name.
- [ ] The broom in a folder's header removes clean branches of closed
      sessions and says how many stayed.

## 9b. Sessions inside Flowba
- [ ] **Nueva sesión** opens no terminal window. Type a message: the answer
      streams in; the card shows an icon that changes (thinking, editing…).
- [ ] Ask for something that needs permission: **Permitir**, **Siempre en
      esta sesión** and **Negar** each do what they say; the inbox item clears.
- [ ] **Interrumpir** stops a long answer; you can keep writing afterwards.
- [ ] Two sessions at once: each keeps its own box and pending permission.
- [ ] Select a finished session and **Continuar**: no terminal, the box
      appears, and Claude remembers the earlier conversation.
- [ ] **Abrir en terminal** still opens a terminal on that session.
- [ ] Close Flowba with a session running: no `claude` process is left.
- [ ] Folders in the sidebar fold and unfold.
- [ ] **Cambios** on a session in a git folder lists the changed and new files;
      picking one shows green additions, red removals and line numbers. In a
      folder without git it says so instead of failing.
- [ ] **Nueva sesión** in a git folder: no branch yet. Ask a question: still
      none. Ask for a code change: before editing, Claude opens a branch
      named after the task (`worktree-<task>`); the session shows a branch
      tag and stays under its project; `git worktree list` shows
      `.claude/worktrees/<task>`, and `git status` in the main checkout stays
      clean.
- [ ] Two sessions changing code in the same repo get different branches.
- [ ] **Continuar** on a session with a branch keeps working in that branch.
- [ ] **Eliminar rama** on a session with no changes removes the folder and
      the branch at once. With an uncommitted file or an unmerged commit it
      warns first; **Cancelar** keeps everything, **Eliminar rama igual**
      removes it.
- [ ] **Eliminar** a session that has a branch: the warning mentions it, and
      confirming removes the branch too.
- [ ] Untick **Rama propia al cambiar código** in the new-session menu: the
      next session edits the project folder itself; the choice is remembered.

## 10. Persistence and robustness
- [ ] Close and reopen Flowba: the history is still there.
- [ ] With Flowba **closed**, use Claude Code: it works normally, and the events
      show up when you open Flowba.
- [ ] Two sessions at once in different projects are shown separately.
- [ ] Flowba never prints anything into Claude Code's terminal.

## 11. Disconnect and uninstall
- [ ] **Desconectar** (*Disconnect*) → the banner returns; `settings.json` is
      as before (only Flowba's entries removed) and there is a backup.
- [ ] **Conectar** again works.
- [ ] Windows: uninstalling from *Apps* removes the app, the shortcut and the
      hooks in `settings.json`.
- [ ] macOS: Disconnect + moving the app to the Trash leaves `settings.json` clean.

## 12. Upgrade (from the second beta on)
- [ ] Installing the new version over the old one keeps the history.
- [ ] Flowba shows *"El hook instalado es de otra versión"* (hook from another
      version); **Actualizar** (*Update*) brings it back to connected.
