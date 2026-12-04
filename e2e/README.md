# End-to-end tests

The real Flowba, driven like a person would, through Windows UI Automation
(Appium + the NovaWindows driver). It knows nothing about Slint: it finds
things by the name a screen reader reads ("Permitir", "Mensaje", "Cambios").

Claude Code is replaced by `examples/fake_claude.rs`, which speaks the same
`stream-json` protocol and answers the same way every time: no login, no quota,
no network.

## Run it here

```powershell
./e2e/run-local.ps1            # builds (release) and runs
./e2e/run-local.ps1 -NoBuild   # reuse the last build
```

Needs Node 20+ and Rust. The first run installs Appium and its Windows driver.

**It does not use your mouse or keyboard.** Buttons are pressed and the message box is
filled through UI Automation patterns (`windows: invoke`, `windows: setValue`),
the window is shown without taking the focus, and screenshots are of the window
only (`PrintWindow`). Verified on a GitHub Windows runner (all steps green). If a
control cannot be driven that way the test fails rather than falling back to the
real mouse. The window does appear on screen while it runs; not yet tried on your
own machine.

The app gets its
own home folder and data folder under `%TEMP%\flowba-e2e`, so your real
sessions, settings and `~/Flowba` are untouched.

Screenshots and the accessibility tree of every step land in `e2e/out/`.

## On GitHub

Actions > E2E > Run workflow. Manual only (it takes ~9 minutes); a clean
Windows desktop, so it is the one to use when you cannot lend your own.

## Adding a test

`specs/flow.test.mjs` runs in order and shares one app. `lib/app.mjs` has the
helpers: `click(name)`, `say(text)`, `waitFor(name)`, `waitForPart(text)`,
`shot(label)`. If a step fails, open the `.xml` of that step in `out/` to see
what was on screen and what it was called. To make a control findable, give it
`accessible-label` in `ui/app.slint`.
