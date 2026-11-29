# ScreenLink launcher for Windows (Rust server — no Node.js required)
# Usage: right-click -> Run with PowerShell, or:  .\start.ps1

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$exe = "server-rs\target\release\server-rs.exe"
if (-not (Test-Path $exe)) {
  $exe = "server-rs\target\debug\server-rs.exe"
}
if (-not (Test-Path $exe)) {
  Write-Host "Building server-rs (one time, requires Rust toolchain)..." -ForegroundColor Cyan
  cargo build --release --manifest-path "server-rs\Cargo.toml"
  $exe = "server-rs\target\release\server-rs.exe"
}

Write-Host ""
Write-Host "  ScreenLink is starting..." -ForegroundColor Green
Write-Host "  Console:  http://localhost:3000" -ForegroundColor Cyan
Write-Host "  Sign in:  admin@screenlink.local / screenlink123" -ForegroundColor Cyan
Write-Host ""

Start-Job -ScriptBlock { Start-Sleep -Seconds 2; Start-Process "http://localhost:3000" } | Out-Null
& $exe
