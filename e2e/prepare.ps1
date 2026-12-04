# Sets the scene for the e2e run: a data folder, the fake `claude` first on
# PATH, and a git folder with a file Claude will edit. Writes what the next
# steps need to $GITHUB_ENV (or prints it when run by hand).
param(
  [Parameter(Mandatory)][string]$Target,   # where cargo put its binaries
  [Parameter(Mandatory)][string]$Work      # scratch folder for this run
)
$ErrorActionPreference = "Stop"
$bin = Join-Path $Work "bin"
$data = Join-Path $Work "data"
New-Item -ItemType Directory -Force $bin, $data | Out-Null

# The stand-in for Claude Code, named like the real one.
Copy-Item (Join-Path $Target "examples\fake_claude.exe") (Join-Path $bin "claude.exe")

# "Sin proyecto" is a fixed folder in the user's home. The app gets a home of
# its own inside $Work, so a real one is never touched; make that folder a git
# repo whose last commit has the file Claude will change.
$home_dir = Join-Path $Work "home"
$project = Join-Path $home_dir "Flowba\Sin proyecto"
New-Item -ItemType Directory -Force $project | Out-Null
Set-Content -Path (Join-Path $project "demo.txt") -Value @("uno", "dos", "tres", "cuatro", "cinco", "seis")
git -C $project init -q
git -C $project -c user.name=e2e -c user.email=e2e@example.com add .
git -C $project -c user.name=e2e -c user.email=e2e@example.com commit -q -m base

$vars = @{
  FLOWBA_EXE      = (Join-Path $Target "flowba.exe")
  FLOWBA_HOOK_BIN = (Join-Path $Target "flowba-hook.exe")
  FLOWBA_DATA_DIR = $data
  FLOWBA_DB       = (Join-Path $data "flowba.db")
  FLOWBA_WORKDIR  = $project
  FLOWBA_PROJECT  = $project
  USERPROFILE     = $home_dir
  HOME            = $home_dir
  PATH            = "$bin;$env:PATH"
}
foreach ($k in $vars.Keys) {
  if ($env:GITHUB_ENV) { "$k=$($vars[$k])" | Out-File -Append -Encoding utf8 $env:GITHUB_ENV }
  else { Write-Output "$k=$($vars[$k])" }
}
