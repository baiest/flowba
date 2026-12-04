# Runs the e2e tests on this machine. While it runs it drives the real Flowba
# window with a real mouse and keyboard: leave the computer alone until it ends.
#   ./e2e/run-local.ps1            # builds, then runs everything
#   ./e2e/run-local.ps1 -NoBuild   # reuse the last build
param([switch]$NoBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$target = Join-Path $root "target\release"
$work = Join-Path $env:TEMP "flowba-e2e"
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue

if (-not $NoBuild) {
  cargo build --release --locked --bin flowba --bin flowba-hook --example fake_claude
  if ($LASTEXITCODE) { throw "build failed" }
}
if (-not (Test-Path "$PSScriptRoot\node_modules")) {
  Push-Location $PSScriptRoot; npm install; Pop-Location
}
Push-Location $PSScriptRoot
# cmd, so Windows PowerShell 5.1 does not turn npm's stderr chatter into an error.
$drivers = cmd /c "npx appium driver list --installed 2>&1" | Out-String
if ($drivers -notmatch "novawindows") { npx appium driver install --source=npm appium-novawindows-driver }

# Environment for Appium, and so for the app it starts.
$vars = & "$PSScriptRoot\prepare.ps1" -Target $target -Work $work
foreach ($line in $vars) { $k, $v = $line -split "=", 2; Set-Item "env:$k" $v }

$appium = Start-Process cmd -ArgumentList "/c", "npx appium --log-level warn > appium.log 2>&1" -PassThru -WindowStyle Hidden
try {
  for ($i = 0; $i -lt 30; $i++) {
    try { Invoke-RestMethod http://127.0.0.1:4723/status | Out-Null; break } catch { Start-Sleep 1 }
  }
  npm test
} finally {
  Get-Process flowba -ErrorAction SilentlyContinue | Stop-Process -Force
  taskkill /PID $appium.Id /T /F | Out-Null
  Pop-Location
  Write-Host "Screenshots and trees: $PSScriptRoot\out"
}
