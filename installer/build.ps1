# Build the ScreenLink setup stub (installer\ScreenLinkSetup.exe).
#
# The server appends "SCREENLINK_URL:<install script URL>" to a copy of this
# binary for every download link, so one base build serves all deployments.
# The manifest runs at asInvoker (no UAC prompt); the install script is per-user.
#
# Usage:  powershell -ExecutionPolicy Bypass -File installer\build.ps1

$ErrorActionPreference = "Stop"
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path $dir -Parent
$source = Join-Path $dir "SetupStub.cs"
$manifest = Join-Path $dir "SetupStub.manifest"
$icon = Join-Path $dir "ScreenLink.ico"
$outDir = Join-Path $root "downloads"
$output = Join-Path $outDir "ScreenLinkSetup.exe"

$csc = Join-Path $env:WINDIR "Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $csc)) {
    $csc = Join-Path $env:WINDIR "Microsoft.NET\Framework\v4.0.30319\csc.exe"
}
if (-not (Test-Path $csc)) { throw "Could not find csc.exe (the .NET Framework compiler)." }

if (-not (Test-Path $icon)) { Copy-Item (Join-Path $root "desktop\ScreenLink.ico") $icon -Force }

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$args = @(
    "/nologo", "/target:winexe", "/optimize+", "/platform:anycpu",
    "/win32icon:$icon", "/win32manifest:$manifest",
    "/r:System.dll", "/r:System.Drawing.dll", "/r:System.Windows.Forms.dll",
    "/out:$output", $source
)
& $csc $args
if ($LASTEXITCODE -ne 0) { throw "csc failed with exit code $LASTEXITCODE" }
$item = Get-Item $output
Write-Host ("Built {0} ({1:N0} bytes)" -f $item.FullName, $item.Length)
