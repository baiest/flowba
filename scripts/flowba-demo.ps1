# Starts Flowba on made-up data, captures its window and closes it.
#
#   scripts/flowba-demo.ps1 -Scenario mixed
#
# Scenarios are the hook events in scripts/demo/<name>.jsonl, replayed through
# the real flowba-hook. Everything lives in %TEMP%\flowba-demo\<name>: its own
# data folder and its own home, so the real database, ~/Flowba and
# ~/.claude/settings.json are never touched. The window is parked off-screen
# without taking focus, so nothing shows up on the desktop.
param(
  [Parameter(Mandatory)][string]$Scenario,
  [string]$Target = "",    # folder with flowba.exe and flowba-hook.exe
  [string]$Out = "",       # PNG path; default %TEMP%\flowba-demo\<name>.png
  [switch]$Keep            # leave the app running (still off-screen)
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

if (-not $Target) { $Target = Join-Path $root "target\release" }
$exe = Join-Path $Target "flowba.exe"
$hook = Join-Path $Target "flowba-hook.exe"
foreach ($f in $exe, $hook) {
  if (-not (Test-Path $f)) { throw "$f not found. Run: cargo build --release --bins (or pass -Target)." }
}
$events = Join-Path $PSScriptRoot "demo\$Scenario.jsonl"
if (-not (Test-Path $events)) {
  $known = (Get-ChildItem (Join-Path $PSScriptRoot "demo") -Filter *.jsonl).BaseName -join ", "
  throw "Unknown scenario '$Scenario'. Available: $known"
}

$work = Join-Path $env:TEMP "flowba-demo\$Scenario"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
$data = Join-Path $work "data"
$home_dir = Join-Path $work "home"
New-Item -ItemType Directory -Force $data, $home_dir | Out-Null
if (-not $Out) { $Out = Join-Path (Split-Path $work) "$Scenario.png" }

# The app and the hook both get the sandbox through the environment. This
# script is its own process, so nothing leaks to the caller.
$env:FLOWBA_DATA_DIR = $data
$env:FLOWBA_DB = Join-Path $data "flowba.db"
$env:USERPROFILE = $home_dir
$env:HOME = $home_dir
$env:FLOWBA_HOOK_BIN = $hook

foreach ($line in Get-Content $events -Encoding UTF8) {
  if (-not $line.Trim()) { continue }
  $line | & $hook
  if ($LASTEXITCODE -ne 0) { throw "flowba-hook failed on: $line" }
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FlowbaPark {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool r);
}
'@

$app = Start-Process -FilePath $exe -PassThru
try {
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 250
    $app.Refresh()
  } while ($app.MainWindowHandle -eq 0 -and -not $app.HasExited -and (Get-Date) -lt $deadline)
  if ($app.HasExited) { throw "Flowba exited early (code $($app.ExitCode))." }
  if ($app.MainWindowHandle -eq 0) { throw "Flowba showed no window in 20 s." }

  # 4 = SW_SHOWNOACTIVATE: visible to the renderer, but without stealing focus.
  [FlowbaPark]::ShowWindow($app.MainWindowHandle, 4) | Out-Null
  [FlowbaPark]::MoveWindow($app.MainWindowHandle, -4000, 0, 1024, 720, $true) | Out-Null
  Start-Sleep -Seconds 3   # let it read the database and paint

  & (Join-Path $PSScriptRoot "flowba-shot.ps1") -ProcessId $app.Id -Out $Out
} finally {
  if (-not $Keep -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force }
}
