> **Beta.** Flowba @VERSION@ is a test release. It runs entirely on your
> machine and sends no data anywhere. The interface is in Spanish for now.

## Install

### Windows 10 / 11
1. Download `Flowba-@VERSION@-windows-x64-setup.exe` and run it.
2. If **"Windows protected your PC"** appears: *More info* → *Run anyway*
   (the installer is not code-signed yet).
3. It installs for your user only, without admin rights. Open **Flowba** from
   the Start menu.

Prefer no installer? Use `Flowba-@VERSION@-windows-x64-portable.zip`: unzip it
and run `flowba.exe` (keep `flowba-hook.exe` in the same folder).

### macOS 11 or later (Apple Silicon and Intel)
1. Download `Flowba-@VERSION@-macos-universal.dmg`, open it and drag
   **Flowba** into **Applications**.
2. The app is not notarized by Apple yet, so macOS blocks the first launch.
   Open it once, dismiss the warning, then go to **System Settings → Privacy &
   Security → "Open Anyway"**.
   Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Flowba.app`

## Connect to Claude Code
When Flowba opens you'll see *"Flowba aún no está conectado a Claude Code"*
(not connected yet). Click **Conectar** (*Connect*): Flowba adds its hooks to
`~/.claude/settings.json`, backs the file up first
(`settings.json.flowba-bak-…`) and leaves the rest of your configuration
alone. Claude Code sessions you start **from then on** appear in the timeline.

## Uninstall
- **Windows:** Settings → Apps → Flowba → Uninstall. This also removes
  Flowba's hooks from `settings.json`.
- **macOS:** in Flowba click **Desconectar** (*Disconnect*, bottom left), then
  move the app to the Trash.

Your history stays in `%USERPROFILE%\.flowba` (Windows; versions before
0.0.1-beta.5 used `%LOCALAPPDATA%\Flowba`) or
`~/Library/Application Support/Flowba` (macOS); delete it if you don't want it.

## Verify the download
`SHA256SUMS.txt` lists the SHA-256 of every file.
- Windows: `Get-FileHash <file>`
- macOS: `shasum -a 256 <file>`

## Changes
@CHANGES@
