param(
    [string]$WebView2Dir = "",
    [string]$Output = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
if (-not $Output) { $Output = Join-Path $root "agent\ScreenLinkDesktop.exe" }
$source = Join-Path $PSScriptRoot "ScreenLinkDesktop.cs"
$manifest = Join-Path $PSScriptRoot "ScreenLinkDesktop.manifest"
$icon = Join-Path $PSScriptRoot "ScreenLink.ico"

$csc = Join-Path $env:WINDIR "Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $csc)) {
    $csc = Join-Path $env:WINDIR "Microsoft.NET\Framework\v4.0.30319\csc.exe"
}
if (-not (Test-Path $csc)) { throw "Could not find csc.exe (the .NET Framework compiler)." }

function Find-WebView2Dlls {
    param([string]$dir)
    $core = Join-Path $dir "Microsoft.Web.WebView2.Core.dll"
    $forms = Join-Path $dir "Microsoft.Web.WebView2.WinForms.dll"
    $loader = Join-Path $dir "WebView2Loader.dll"
    if ((Test-Path $core) -and (Test-Path $forms) -and (Test-Path $loader)) {
        return @{ Core = $core; Forms = $forms; Loader = $loader }
    }

    $core = Get-ChildItem $dir -Recurse -Filter "Microsoft.Web.WebView2.Core.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "net4" } | Select-Object -First 1
    $forms = Get-ChildItem $dir -Recurse -Filter "Microsoft.Web.WebView2.WinForms.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "net4" } | Select-Object -First 1
    $loader = Get-ChildItem $dir -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "win-x64" } | Select-Object -First 1
    if (-not $loader) {
        $loader = Get-ChildItem $dir -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
            Select-Object -First 1
    }
    if (-not ($core -and $forms -and $loader)) {
        throw "WebView2 SDK files were not found in $dir. Pass -WebView2Dir with a folder containing the NuGet SDK."
    }
    return @{ Core = $core.FullName; Forms = $forms.FullName; Loader = $loader.FullName }
}

if (-not $WebView2Dir) {
    # Reuse an SDK copy already present on the machine (Teams, WSL settings and
    # other Microsoft apps ship the redistributable assemblies).
    $candidates = @(
        "$env:LOCALAPPDATA\Microsoft\TeamsMeetingAdd-in",
        "$env:ProgramFiles\WSL\wslsettings",
        "$env:ProgramFiles(x86)\Microsoft\EdgeWebView"
    )
    foreach ($candidate in $candidates) {
        if (Test-Path $candidate) {
            try {
                $dlls = Find-WebView2Dlls $candidate
                $WebView2Dir = $candidate
                break
            } catch { }
        }
    }
}
if (-not $dlls -and $WebView2Dir) {
    $dlls = Find-WebView2Dlls $WebView2Dir
}
if (-not $dlls) {
    $version = "1.0.2903.40"
    $cache = Join-Path $env:TEMP "screenlink-webview2-sdk-$version"
    try { $dlls = Find-WebView2Dlls $cache } catch { $dlls = $null }
    if (-not $dlls) {
        Write-Host "Downloading Microsoft.Web.WebView2 $version..."
        New-Item -ItemType Directory -Force -Path $cache | Out-Null
        $nupkg = Join-Path $cache "webview2.zip"
        $url = "https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/$version"
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            & curl.exe -sSL --retry 3 --max-time 300 -o $nupkg $url
        } else {
            Invoke-WebRequest -Uri $url -OutFile $nupkg -UseBasicParsing
        }
        if (-not (Test-Path $nupkg)) { throw "Could not download the WebView2 SDK." }
        Expand-Archive -Path $nupkg -DestinationPath (Join-Path $cache "pkg") -Force
        $dlls = Find-WebView2Dlls (Join-Path $cache "pkg")
    }
}
if (-not $dlls) { throw "Could not locate the WebView2 SDK assemblies." }

function New-AppIcon {
    param([string]$path)
    Add-Type -AssemblyName System.Drawing
    $size = 256
    $bmp = New-Object System.Drawing.Bitmap($size, $size)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)

    $bg = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(59, 130, 246))
    $pathBg = New-Object System.Drawing.Drawing2D.GraphicsPath
    $r = 52
    $pathBg.AddArc(6, 6, $r, $r, 180, 90)
    $pathBg.AddArc($size - 6 - $r, 6, $r, $r, 270, 90)
    $pathBg.AddArc($size - 6 - $r, $size - 6 - $r, $r, $r, 0, 90)
    $pathBg.AddArc(6, $size - 6 - $r, $r, $r, 90, 90)
    $pathBg.CloseFigure()
    $g.FillPath($bg, $pathBg)

    $white = New-Object System.Drawing.Pen([System.Drawing.Color]::White, 12)
    $white.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $white.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $screen = New-Object System.Drawing.Drawing2D.GraphicsPath
    $sr = 18
    $x = 58; $y = 70; $w = 140; $h = 96
    $screen.AddArc($x, $y, $sr, $sr, 180, 90)
    $screen.AddArc($x + $w - $sr, $y, $sr, $sr, 270, 90)
    $screen.AddArc($x + $w - $sr, $y + $h - $sr, $sr, $sr, 0, 90)
    $screen.AddArc($x, $y + $h - $sr, $sr, $sr, 90, 90)
    $screen.CloseFigure()
    $g.DrawPath($white, $screen)
    $g.DrawLine($white, 128, 166, 128, 188)
    $g.DrawLine($white, 100, 190, 156, 190)

    $png = New-Object System.IO.MemoryStream
    $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
    $bytes = $png.ToArray()

    $fs = [System.IO.File]::Create($path)
    $bw = New-Object System.IO.BinaryWriter($fs)
    $bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]1)
    $bw.Write([Byte]0); $bw.Write([Byte]0); $bw.Write([Byte]0); $bw.Write([Byte]0)
    $bw.Write([UInt16]1); $bw.Write([UInt16]32)
    $bw.Write([UInt32]$bytes.Length); $bw.Write([UInt32]22)
    $bw.Write($bytes)
    $bw.Close()

    $white.Dispose(); $bg.Dispose(); $screen.Dispose(); $pathBg.Dispose()
    $g.Dispose(); $bmp.Dispose(); $png.Dispose()
}

if (-not (Test-Path $icon)) { New-AppIcon $icon }

New-Item -ItemType Directory -Force -Path (Split-Path $Output -Parent) | Out-Null
$args = @(
    "/nologo", "/target:winexe", "/optimize+", "/platform:anycpu",
    "/win32icon:$icon", "/win32manifest:$manifest",
    "/r:System.dll", "/r:System.Drawing.dll", "/r:System.Windows.Forms.dll",
    "/r:Microsoft.CSharp.dll",
    "/r:$($dlls.Core)", "/r:$($dlls.Forms)",
    "/resource:$($dlls.Core),Microsoft.Web.WebView2.Core.dll",
    "/resource:$($dlls.Forms),Microsoft.Web.WebView2.WinForms.dll",
    "/resource:$($dlls.Loader),WebView2Loader.dll",
    "/out:$Output", $source
)
& $csc $args
if ($LASTEXITCODE -ne 0) { throw "csc failed with exit code $LASTEXITCODE" }
$item = Get-Item $Output
Write-Host ("Built {0} ({1:N0} bytes)" -f $item.FullName, $item.Length)
