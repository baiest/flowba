# Flowba

## Seeing the UI

Never capture the whole screen: it shows (and stores) whatever else the user has open. Use these instead, then Read the PNG they print.

- `scripts/flowba-shot.ps1`: the user's running Flowba window, and only it. Works even if other windows cover it; fails with a clear message if Flowba is minimized (it never restores or focuses anything).
- `scripts/flowba-demo.ps1 -Scenario <name>`: starts Flowba in a sandbox (own data folder and home under `%TEMP%\flowba-demo`) with made-up sessions from `scripts/demo/<name>.jsonl`, parks the window off-screen, captures it and closes it. Needs `cargo build --release --bins` first, or `-Target <folder with flowba.exe and flowba-hook.exe>`. Scenarios: `waiting-permission`, `working`, `finished`, `mixed`. Add one by dropping hook events (one JSON per line, like `tests/common/mod.rs`) in `scripts/demo/`.

The demo never touches the real database, `~/Flowba` or `~/.claude/settings.json`. For driving the app (clicks, typing) see `e2e/README.md`.
