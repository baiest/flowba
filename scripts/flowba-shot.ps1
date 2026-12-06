# Captures Flowba's window (and only it) to a PNG and prints the path.
#
# PrintWindow draws the window as the app paints it, so other windows covering
# it do not show up. Read-only: it never moves, restores or focuses anything.
param(
  [int]$ProcessId = 0,   # default: the first running flowba with a window
  [string]$Out = ""      # default: %TEMP%\flowba-shots\<timestamp>.png
)
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FlowbaShot {
  public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
}
'@

$procs = if ($ProcessId -gt 0) { Get-Process -Id $ProcessId } else { Get-Process flowba -ErrorAction SilentlyContinue }
$proc = $procs | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
if (-not $proc) { throw "No Flowba window found. Is Flowba running?" }
$h = $proc.MainWindowHandle
if ([FlowbaShot]::IsIconic($h)) { throw "Flowba is minimized; restore it and retry." }

$r = New-Object FlowbaShot+RECT
[FlowbaShot]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L
$ht = $r.B - $r.T
if ($w -le 0 -or $ht -le 0) { throw "Flowba's window has no size ($w x $ht)." }

if (-not $Out) {
  $dir = Join-Path $env:TEMP "flowba-shots"
  New-Item -ItemType Directory -Force $dir | Out-Null
  $Out = Join-Path $dir ((Get-Date -Format "yyyyMMdd-HHmmss") + ".png")
}

$bmp = New-Object System.Drawing.Bitmap $w, $ht
$g = [System.Drawing.Graphics]::FromImage($bmp)
$dc = $g.GetHdc()
# 2 = PW_RENDERFULLCONTENT: also captures GPU-rendered content.
[FlowbaShot]::PrintWindow($h, $dc, 2) | Out-Null
$g.ReleaseHdc($dc)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output $Out
