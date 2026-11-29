# Runs the ScreenLink server (server-rs) with persistent logging and automatic restart.
# Started detached through WMI so it survives terminal/session cleanup.

$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$logDir = Join-Path $root "data"
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir "server.log"
$stopFlag = Join-Path $logDir "server.stop"

function Write-Log($message) {
  "[$(Get-Date -Format o)] $message" | Out-File -Append -Encoding utf8 $log
}

$exe = Join-Path $root "server-rs\target\release\server-rs.exe"
if (-not (Test-Path $exe)) { $exe = Join-Path $root "server-rs\target\debug\server-rs.exe" }
if (-not (Test-Path $exe)) {
  Write-Log "ERROR: server-rs.exe not found - run 'cargo build --release --manifest-path server-rs/Cargo.toml' first"
  exit 1
}

Write-Log "starting ScreenLink server wrapper (pid $PID)"
while (-not (Test-Path $stopFlag)) {
  Write-Log "starting $exe"
  & $exe 2>&1 | Out-File -Append -Encoding utf8 $log
  $code = $LASTEXITCODE
  Write-Log "server exited with code $code"
  if (Test-Path $stopFlag) { break }
  Write-Log "restarting in 5 seconds"
  Start-Sleep -Seconds 5
}
Remove-Item $stopFlag -Force -ErrorAction SilentlyContinue
Write-Log "wrapper stopped"
