# Build script for the native ScreenLink agent (Rust rewrite).
#
# Builds release binaries for x64 and arm64 into dist\ and writes
# dist\manifest.json (version + sha256 per file) - the format the
# installer's native-first path verifies. See docs/NATIVE-AGENT-PLAN.md.
#
# Usage:
#   .\build.ps1                 # both architectures
#   .\build.ps1 -Targets x64    # single architecture
#
# Prerequisites (README.md has details): rustup stable-msvc and VS Build
# Tools with the C++ workload (incl. ARM64 build tools). arm64 builds also
# need LLVM clang (ring requirement for Windows ARM64): winget install
# LLVM.LLVM. rust-toolchain.toml makes rustup auto-install missing targets
# on the first build.

param(
  [ValidateSet("x64", "arm64")]
  [string[]]$Targets = @("x64", "arm64")
)

$ErrorActionPreference = "Stop"
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $dir

try {
  # cargo may be installed but missing from PATH in freshly-opened shells
  # (rustup only edits the user profile; already-running processes keep the
  # old PATH).
  if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if (Test-Path (Join-Path $cargoBin "cargo.exe")) {
      $env:PATH = "$cargoBin;$env:PATH"
    }
  }
  if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found. Install the Rust toolchain first; see agent-native\README.md."
  }

  # arm64 builds compile ring's C code with clang (a hard ring requirement
  # on Windows ARM64). The LLVM installer edits the machine PATH, which
  # already-running shells do not pick up, so fall back to its default
  # location just like cargo above.
  if ($Targets -contains "arm64" -and -not (Get-Command clang -ErrorAction SilentlyContinue)) {
    $llvmBin = "C:\Program Files\LLVM\bin"
    if (Test-Path (Join-Path $llvmBin "clang.exe")) {
      $env:PATH = "$llvmBin;$env:PATH"
    } else {
      throw "clang not found - arm64 builds need LLVM (winget install LLVM.LLVM). x64-only: .\build.ps1 -Targets x64"
    }
  }

  $triple = @{
    "x64"   = "x86_64-pc-windows-msvc"
    "arm64" = "aarch64-pc-windows-msvc"
  }

  # Read the crate version straight out of Cargo.toml so the manifest always
  # matches the built binary.
  $cargoToml = Get-Content (Join-Path $dir "Cargo.toml") -Raw
  if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not read the crate version from Cargo.toml."
  }
  $version = $Matches[1]

  $outDir = Join-Path $dir "dist"
  New-Item -ItemType Directory -Force -Path $outDir | Out-Null

  $files = @{}
  foreach ($t in $Targets) {
    Write-Host "Building screenlink-agent for $($triple[$t])..." -ForegroundColor Cyan
    cargo build --release --target $triple[$t]
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed for $($triple[$t])" }

    $exe = Join-Path $outDir "screenlink-agent-$t.exe"
    Copy-Item (Join-Path $dir "target\$($triple[$t])\release\screenlink-agent.exe") $exe -Force

    # Smoke-test the architecture this host can actually run (arm64 exes
    # cannot execute on an x64 host).
    if ($t -eq "x64" -and $env:PROCESSOR_ARCHITECTURE -eq "AMD64") {
      $out = & $exe --version 2>&1 | Out-String
      if ($LASTEXITCODE -ne 0) { throw "x64 smoke test failed: $out" }
      Write-Host "Smoke test: $($out.Trim())" -ForegroundColor DarkGray
    }

    $files["screenlink-agent-$t.exe"] = [ordered]@{
      arch   = $t
      bytes  = (Get-Item $exe).Length
      sha256 = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    }

    Write-Host ("Built screenlink-agent-{0}.exe ({1:N1} MB)" -f $t, ((Get-Item $exe).Length / 1MB)) -ForegroundColor Green
  }

  $manifest = [ordered]@{
    name    = "screenlink-agent"
    version = $version
    built   = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    files   = $files
  }
  $manifestPath = Join-Path $outDir "manifest.json"
  ($manifest | ConvertTo-Json -Depth 4) | Set-Content $manifestPath -Encoding utf8

  Write-Host "Wrote dist\manifest.json (agent version $version)" -ForegroundColor Green
} finally {
  Pop-Location
}
