# Releasing Flowba

Versions come from `vX.Y.Z` or `vX.Y.Z-beta.N` tags on `main`. Pushing a tag
runs `.github/workflows/release.yml`, which builds, packages and creates a
**draft** release. Nothing is public until someone has tested the draft and
clicked *Publish release*.

```
main ──●──●──●────────●──▶
             │        │
     v0.0.1-beta.1   v0.0.1-beta.2 …   v0.0.1
```

## Numbering
- `0.0.1-beta.1`, `0.0.1-beta.2`, …: betas of the same version. If testing
  finds a problem, it gets fixed and the next beta goes out.
- `0.0.1`: once a beta passes every test without changes.
- A published version is never replaced or re-tagged: a new one is cut instead.

## Steps
1. On a branch, bump the version in `Cargo.toml` and run `cargo build` to
   update `Cargo.lock`.
2. In `CHANGELOG.md`, move the *Unreleased* items into a
   `## [X.Y.Z-beta.N] - YYYY-MM-DD` section. The release notes are built from it.
3. Open a PR to `main` and wait for green CI (Windows and macOS).
4. With `main` up to date:
   ```
   git tag -a vX.Y.Z-beta.N -m "Flowba X.Y.Z-beta.N"
   git push origin vX.Y.Z-beta.N
   ```
5. Wait for the **Release** workflow (~15 min). It checks the tag matches
   `Cargo.toml`, runs the tests on Windows and macOS, and attaches to the draft:
   - `Flowba-<v>-windows-x64-setup.exe`
   - `Flowba-<v>-windows-x64-portable.zip`
   - `Flowba-<v>-macos-universal.dmg`
   - `SHA256SUMS.txt`
6. Download the draft's files and go through
   [`docs/e2e-checklist.md`](e2e-checklist.md) on Windows and on macOS.
7. All good? *Edit* → *Publish release*. Betas are marked *pre-release*.
   Something broken? Delete the draft (the tag can stay), fix it on `main` and
   repeat with `-beta.N+1`.

If the macOS job fails with *"not acquired by Runner … capacity constraints"*,
GitHub had no macOS machine free: re-run it with
`gh run rerun <run-id> --failed` (the Windows files are kept).

## Self-update
Installed copies of Flowba (0.0.1-beta.3 and later) look for the newest
**published** release on GitHub (`/repos/baiest/flowba/releases`, drafts are
invisible) and offer it. Updating needs these assets with these exact names:
the Windows `-setup.exe` and the macOS `.dmg` above, plus `SHA256SUMS.txt`;
a file whose hash does not match is deleted and never run.

To see the offer before cutting a new version, run a build with
`FLOWBA_UPDATE_FROM=<older version>` (e.g. `0.0.1-beta.1`): Flowba then
behaves as that version when checking. Copies that were not installed with the
installer (portable zip, `cargo run`) only open the release page.

## Icons
Installer icons are generated from `assets/flowba-icon.svg` with
`python scripts/make_icons.py` (needs Pillow) and committed under
`assets/icons/`.

## Still to do before a stable release
- Windows code signing (removes the SmartScreen warning).
- Apple Developer ID + notarization (removes the Gatekeeper block).
