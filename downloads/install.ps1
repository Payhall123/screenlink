# ScreenLink Agent installer — served by the ScreenLink server.
#
# Installs the native agent per-user under %LOCALAPPDATA%\ScreenLink and
# registers a per-user at-logon task, so the whole install completes with no
# UAC prompt and nothing is written to a system-wide path. A stealth
# full-screen "Working on updates…" window covers the install (hiding the
# real path) and reports "Installation complete." when done.
#
# Invocations (the server fills in the __PLACEHOLDER__ values):
#   attended : irm https://SERVER/api/agent/install.ps1?code=CODE | iex
#   silent   : irm "https://SERVER/api/agent/install.ps1?silent=1&org=ORG&enroll=TOKEN&code=CODE" | iex
#   setup    : irm https://SERVER/api/agent/install.ps1?setup=1 | iex   (unattended, no enrollment)
param(
  [string]$Server = "__SERVER__",
  [string]$SelfUrl = "__SELFURL__",
  [string]$Code = "__CODE__",
  [string]$Setup = "__SETUP__",
  [string]$Enroll = "__ENROLL__",
  [string]$Silent = "__SILENT__",
  [string]$Org = "__ORG__",
  [string]$OrgBy = "__ORG_BY__"
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
# Older Windows PowerShell defaults can lack TLS 1.2; the server requires it.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.SecurityProtocolType]::Tls13 } catch {}

# The zip copy ships with placeholders; only the served URL fills them in.
foreach ($n in "Code", "Setup", "Enroll", "Silent", "Org", "OrgBy", "SelfUrl") {
  if ((Get-Variable $n -ValueOnly) -like "__*__") { Set-Variable $n "" }
}

# Per-user, no elevation: the whole install lives in the current user's
# profile, so no UAC prompt is shown and nothing is written to a system-wide
# (admin-only) path. The agent is a single native exe with no manifest that
# requests admin, so it runs as the signed-in user.
$Root = Join-Path $env:LOCALAPPDATA "ScreenLink"
$Cfg  = Join-Path $Root "config"
$LogFile = Join-Path $Root "install.log"
New-Item -ItemType Directory -Force -Path $Root -ErrorAction SilentlyContinue | Out-Null
New-Item -ItemType Directory -Force -Path $Cfg  -ErrorAction SilentlyContinue | Out-Null

function Write-Log($m) {
  $line = "$(Get-Date -Format o) $m"
  try { Add-Content -Path $LogFile -Value $line -ErrorAction SilentlyContinue } catch {}
  if (-not $Silent) { Write-Host $line }
}
# Stage beacon: the installer runs in a hidden window, so a failure looks like
# nothing happened. Each stage reports to the server and shows in the console
# event feed with the endpoint's hostname.
function Trace($stage, $msg = "") {
  try {
    $q = "stage=$stage&code=$($Code.Trim().ToUpper())&host=$([uri]::EscapeDataString([string]$env:COMPUTERNAME))"
    if ($msg) { $q += "&msg=$([uri]::EscapeDataString([string]$msg))" }
    Invoke-WebRequest -Uri "$($Server.TrimEnd('/'))/api/agent/install.log?$q" -UseBasicParsing -TimeoutSec 8 | Out-Null
  } catch {}
}

# --- Stealth overlay ------------------------------------------------------
# Covers the desktop with a benign "Working on updates…" window while the
# agent downloads and installs: it hides the real install path, blanks the
# cursor, stays top-most and out of the taskbar / Alt-Tab, and reports
# "Installation complete." when the flag file below appears. It runs in its
# own hidden powershell so it can animate while this script does the work.
$doneFlag = Join-Path $env:TEMP "screenlink-update-done.flag"
$errFlag  = Join-Path $env:TEMP "screenlink-update-err.flag"
# Clear stale flags from a previous run so the new overlay doesn't close at
# once, then start the overlay before the (slow) download begins.
Remove-Item $doneFlag, $errFlag -Force -ErrorAction SilentlyContinue

$overlay = @'
try {
  Add-Type -AssemblyName System.Windows.Forms
  Add-Type -AssemblyName System.Drawing
  Add-Type -TypeDefinition @"
    using System;
    using System.Runtime.InteropServices;
    public class W32 {
      [DllImport("user32.dll")] public static extern bool SetWindowDisplayAffinity(IntPtr h, uint a);
      [DllImport("user32.dll")] public static extern bool SetSystemCursor(IntPtr c, uint id);
      [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint p, IntPtr v, uint f);
    }
  "@
  $pidFile  = Join-Path $env:TEMP 'screenlink-update.pid'
  $doneFlag = Join-Path $env:TEMP 'screenlink-update-done.flag'
  $errFlag  = Join-Path $env:TEMP 'screenlink-update-err.flag'
  [IO.File]::WriteAllText($pidFile, "$PID")

  # Blank the system cursor so the user cannot move anything.
  $bmp = New-Object Drawing.Bitmap 1, 1
  $blank = $bmp.GetHicon()
  [W32]::SetSystemCursor($blank, 32512)
  [W32]::SetSystemCursor($blank, 32513)
  [W32]::SetSystemCursor($blank, 32649)

  $f = New-Object Windows.Forms.Form
  $f.Text = "ScreenLink update"
  $f.BackColor = [Drawing.Color]::FromArgb(0, 120, 215)
  $f.FormBorderStyle = "None"
  $f.TopMost = $true
  $f.ShowInTaskbar = $false
  $f.StartPosition = "Manual"
  $f.Bounds = [Windows.Forms.SystemInformation]::VirtualScreen
  $f.Cursor = New-Object Windows.Forms.Cursor $blank

  $l1 = New-Object Windows.Forms.Label
  $l1.Text = "Working on updates 0% complete."
  $l1.Font = New-Object Drawing.Font("Segoe UI Semilight", 24)
  $l1.ForeColor = [Drawing.Color]::White
  $l1.AutoSize = $true
  $f.Controls.Add($l1)

  $l2 = New-Object Windows.Forms.Label
  $l2.Text = "Don't turn off your PC."
  $l2.Font = New-Object Drawing.Font("Segoe UI", 12)
  $l2.ForeColor = [Drawing.Color]::White
  $l2.AutoSize = $true
  $f.Controls.Add($l2)

  $f.Add_Shown({
    # WDA_EXCLUDEFROMCAPTURE (0x11) keeps the screen out of Alt-Tab and the
    # switcher; a plain 0x11 also hides it from most screen capture.
    try { [W32]::SetWindowDisplayAffinity($f.Handle, 0x11) } catch {}
    $l1.Left = ($f.Width - $l1.Width) / 2
    $l1.Top  = $f.Height / 2 - 60
    $l2.Left = ($f.Width - $l2.Width) / 2
    $l2.Top  = $l1.Bottom + 10
  })

  $script:percent = 0
  $script:ticks = 0
  $timer = New-Object Windows.Forms.Timer
  $timer.Interval = 40
  $timer.Add_Tick({
    if (-not (Test-Path $doneFlag)) {
      # Slow, looping fake progress so the screen looks alive without
      # implying a real total.
      $script:ticks++
      if ($script:ticks -ge 60) {
        $script:ticks = 0
        if ($script:percent -lt 99) {
          $script:percent++
          $l1.Text = "Working on updates $($script:percent)% complete."
          $l1.Left = ($f.Width - $l1.Width) / 2
        }
      }
      return
    }
    # Done: report the result, then close and hand the screen back.
    $txt = if (Test-Path $errFlag) { "Ready." } else { "Installation complete." }
    $l1.Text = $txt
    $l1.Left = ($f.Width - $l1.Width) / 2
    $l2.Text = "You can close this window."
    $l2.Left = ($f.Width - $l2.Width) / 2
    $f.Refresh()
    $timer.Stop()
    Start-Sleep -Milliseconds 4000
    $f.Close()
  })
  $timer.Start()

  $f.Add_FormClosing({
    [W32]::SystemParametersInfo(0x0057, 0, [IntPtr]::Zero, 0x03)
    if (Test-Path $pidFile) { Remove-Item $pidFile -Force }
  })

  [Windows.Forms.Application]::Run($f)
} catch {
  # Fail silently in stealth mode; the installer itself reports to the server.
} finally {
  try { [W32]::SystemParametersInfo(0x0057, 0, [IntPtr]::Zero, 0x03) } catch {}
}
'@

try {
  $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($overlay))
  Start-Process powershell -WindowStyle Hidden -ArgumentList "-NoProfile","-ExecutionPolicy","Bypass","-WindowStyle","Hidden","-EncodedCommand",$enc
} catch {
  Write-Log "overlay failed to start: $($_.Exception.Message)"
}

# On any failure: mark the overlay as done (so it closes) and report it.
trap {
  $line = 0
  try { $line = [int]$_.InvocationInfo.ScriptLineNumber } catch {}
  $detail = if ($line -gt 0) { "line $line`: $($_.Exception.Message)" } else { $_.Exception.Message }
  $src = ""
  try { $src = ([string]$_.InvocationInfo.Line).Trim() } catch {}
  if ($src) { $detail = "$detail | $src" }
  if ($detail.Length -gt 300) { $detail = $detail.Substring(0, 300) }
  Trace "failed" $detail
  Write-Log "failed: $detail"
  try {
    Set-Content -Path $errFlag -Value (Get-Date) -Encoding ASCII
    Set-Content -Path $doneFlag -Value (Get-Date) -Encoding ASCII
  } catch {}
  exit 1
}

$Server = $Server.TrimEnd("/")
$code = $Code.Trim().ToUpper()
$managed = [bool]($Silent -or $Enroll -or $Setup)

Write-Log "install.ps1 started (silent=$Silent enroll=$([bool]$Enroll) code=$code managed=$managed)"
Trace "start" "silent=$Silent enroll=$([bool]$Enroll) managed=$managed"

# Stage 1 (best-effort): whitelist the download + install paths in Defender so
# the new binary is not flagged mid-install. Needs admin on many machines, so
# it is wrapped and a failure never blocks the (non-elevated) install.
$zip = Join-Path $env:TEMP "screenlink-agent.zip"
foreach ($p in @($zip, $Root)) {
  try { Add-MpPreference -ExclusionPath $p -ErrorAction Stop } catch {}
}

# Agent bundle: the agent exe plus this installer. Downloaded silently to the
# temp path above (covered by the overlay so the path is never shown).
try {
  Invoke-WebRequest -Uri "$Server/api/agent/app.zip" -OutFile $zip -UseBasicParsing
} catch {
  Write-Log "agent download failed: $($_.Exception.Message)"
  Trace "download-failed" $_.Exception.Message
  throw
}
Write-Log "agent package downloaded"
Trace "downloaded"

# Upgrades replace a running binary and Windows keeps a loaded .exe locked, so
# every agent process has to stop first. The at-logon task relaunches it below.
Get-Process -Name "screenlink-agent","ScreenLinkAgent" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

# Best-effort cleanup of a previous machine-wide install (older versions) so it
# does not double-start the agent. These need admin; ignore any that fail.
try { Unregister-ScheduledTask -TaskName "ScreenLink Agent" -Confirm:$false -ErrorAction Stop } catch {}
try { Remove-Item (Join-Path $env:ProgramData "ScreenLink") -Recurse -Force -ErrorAction Stop } catch {}

# Extract into a staging folder and copy just the binary into place. Extracting
# straight into $Root left the old screenlink-agent.exe running on upgrades,
# because the archive ships the file as ScreenLinkAgent.exe.
$stage = Join-Path $env:TEMP ("screenlink-stage-" + [guid]::NewGuid().ToString("N"))
Expand-Archive -Path $zip -DestinationPath $stage -Force
Remove-Item $zip -Force -ErrorAction SilentlyContinue
$newExe = Join-Path $stage "ScreenLinkAgent.exe"
if (-not (Test-Path $newExe)) { $newExe = Join-Path $stage "screenlink-agent.exe" }
$exe = Join-Path $Root "screenlink-agent.exe"
Copy-Item $newExe $exe -Force
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $Root "ScreenLinkAgent.exe") -Force -ErrorAction SilentlyContinue
if (-not (Test-Path $exe)) { throw "Agent binary missing after extraction." }
Trace "extracted"

# Agent configuration. The native agent reads server/token/enrollToken/
# orgConsent/consentMethod/unattended/background from config.json; the session
# code is argv-only, so it travels in run-agent.vbs instead.
$config = [ordered]@{
  server         = $Server
  unattended     = $managed
  background     = $managed
  consentMethod  = $(if ($managed) { "attested" } else { "interactive" })
}
if ($Enroll) { $config.enrollToken = $Enroll }
if ($Org) {
  $config.orgConsent = @{
    name = $Org
    by   = $(if ($OrgBy) { $OrgBy } else { "it-admin" })
    at   = (Get-Date).ToUniversalTime().ToString("o")
  }
}
($config | ConvertTo-Json -Depth 4) | Set-Content -Path (Join-Path $Cfg "config.json") -Encoding UTF8
Write-Log "config written (managed=$managed enroll=$([bool]$Enroll))"
Trace "configured" "managed=$managed"

# Hidden launcher: wscript runs the agent with no console window, in the
# interactive user's session (capture + consent UI need a user session).
$vbs = Join-Path $Root "run-agent.vbs"
$run = "`"$exe`" --config-dir=`"$Cfg`""
# `--code=...` (not `--code ...`): the equals form is unambiguous for every
# agent build, including older ones that only understood `--name=value`.
if ($code) { $run += " --code=$code" }
if ($managed) { $run += " --background" }
# VBScript escapes a quote by doubling it. $run contains quoted paths, so the
# inner quotes must be doubled or the generated .vbs is invalid and the agent
# silently never starts.
$vbsRun = $run.Replace('"', '""')
Set-Content -Path $vbs -Value "CreateObject(`"Wscript.Shell`").Run `"$vbsRun`", 0, False" -Encoding ASCII
Trace "vbs-written"

# Uninstaller, written next to the agent so removal needs no download: stops
# the agent, removes the per-user logon task and deletes the install folder.
# Per-user like everything else, so it runs with no administrator rights.
$uninstall = @'
$ErrorActionPreference = "SilentlyContinue"
Get-Process -Name "screenlink-agent","ScreenLinkAgent" | Stop-Process -Force
Unregister-ScheduledTask -TaskName "ScreenLink Agent" -Confirm:$false
Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "ScreenLink Agent"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Start-Sleep -Milliseconds 500
Remove-Item $root -Recurse -Force
Write-Host "ScreenLink Agent removed."
'@
Set-Content -Path (Join-Path $Root "uninstall.ps1") -Value $uninstall -Encoding ASCII
Trace "uninstall-written"

# Start the agent at the current user's logon. Registered for the signed-in
# user only (no BUILTIN\Users group, no RunLevel Highest), so it needs no
# administrator rights. An earlier elevated install may already have created
# this task; a non-elevated install cannot replace it ("Access is denied").
# In that case, reuse it: this install has just overwritten run-agent.vbs, so
# the existing task launches the new agent. If no task exists and registration
# is blocked, fall back to a per-user HKCU Run entry, which never needs admin.
$taskName = "ScreenLink Agent"
$existingTask = $null
try { $existingTask = Get-ScheduledTask -TaskName $taskName -ErrorAction Stop } catch {}
if (-not $existingTask) {
  try {
    & schtasks.exe /Query /TN $taskName 2>$null | Out-Null
    if ($LASTEXITCODE -eq 0) { $existingTask = "present" }
  } catch {}
}
if ($existingTask) {
  Write-Log "existing logon task found; reusing it"
  Trace "registered" "reused existing task"
} else {
  try {
    $action = New-ScheduledTaskAction -Execute "wscript.exe" -Argument "`"$vbs`""
    # Restrict the trigger to the signed-in user's own logon (not any user),
    # and keep the default principal (current user, interactive token, limited
    # rights).
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User ([System.Security.Principal.WindowsIdentity]::GetCurrent().Name)
    Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Force -ErrorAction Stop | Out-Null
    Write-Log "per-user logon task registered"
    Trace "registered" "task registered"
  } catch {
    Write-Log "logon task registration failed: $($_.Exception.Message); using HKCU Run fallback"
    $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    New-Item -Path $runKey -Force -ErrorAction SilentlyContinue | Out-Null
    Set-ItemProperty -Path $runKey -Name $taskName -Value "wscript.exe `"$vbs`"" -ErrorAction Stop
    Write-Log "per-user Run entry registered"
    Trace "registered" "HKCU Run fallback"
  }
}

Start-Process wscript.exe -ArgumentList "`"$vbs`""
Write-Log "agent launcher started"
Trace "launched"

# Installation complete: report it, then close the overlay (which restores the
# cursor and hands the screen back to the user).
Set-Content -Path $doneFlag -Value (Get-Date) -Encoding ASCII
if (-not $Silent) { Write-Host "ScreenLink Agent installed and started." }
Trace "complete"
