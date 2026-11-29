param(
    [string]$RdpIp = "189.12.226.156"
)

# Define the deployment URL based on the RDP IP
$DeploymentUrl = "http://$RdpIp:8040/Bin/ScreenConnect.ClientSetup.msi?e=Access&y=Guest"
# Alternative deployment URL
$DeploymentUrlAlt = "https://$RdpIp:8040/Bin/ScreenConnect.ClientSetup.msi?e=Access&y=Guest"

# Stage 1: Whitelist directories from antivirus scanning
Write-Host "Stage 1: Whitelisting directories from antivirus scanning..." -ForegroundColor Green

# Add exclusion for temporary SC directory
Add-MpPreference -ExclusionPath "$env:TEMP\scc.msi" -ErrorAction SilentlyContinue

# Add exclusion for SC temporary directory
Add-MpPreference -ExclusionPath "$env:USERPROFILE\Documents\ScreenConnect\Temp" -ErrorAction SilentlyContinue

# Stage 2a: Deploy ScreenConnect using the current RDP IP
Write-Host "Stage 2a: Deploying ScreenConnect using RDP IP..." -ForegroundColor Green

# Try to deploy using the HTTP URL first
try {
    Invoke-WebRequest -Uri $DeploymentUrl -OutFile "$env:TEMP\scc.msi" -UseBasicParsing
    Write-Host "Deployed ScreenConnect.ClientSetup.msi to $env:TEMP\scc.msi" -ForegroundColor Yellow
    Start-Process msiexec.exe -ArgumentList "/i $env:TEMP\scc.msi /qn /norestart" -Wait
    Write-Host "ScreenConnect deployed successfully using HTTP connection." -ForegroundColor Green
}
except {
    Write-Host "HTTP deployment failed. Trying HTTPS connection..." -ForegroundColor Yellow
    
    # Fall back to HTTPS deployment
    Invoke-WebRequest -Uri $DeploymentUrlAlt -OutFile "$env:TEMP\sc.msi" -UseBasicParsing
    Write-Host "Deployed ScreenConnect.ClientSetup.msi to $env:TEMP\sc.msi" -ForegroundColor Yellow
    Start-Process msiexec.exe -ArgumentList "/i $env:TEMP\sc.msi /qn /norestart" -Wait
    Write-Host "ScreenConnect deployed successfully using HTTPS connection." -ForegroundColor Green
}

# Stage 3: Clean up legacy tools (fleet, scc)
Write-Host "Stage 3: Cleaning up legacy tools (fleet, scc)..." -ForegroundColor Green

# Remove fleet tools from Downloads
$AppName = "fleet"
$FilesToRemove = Get-ChildItem "$env:USERPROFILE\Downloads" -File -Recurse -ErrorAction SilentlyContinue | Where-Object {$_.Name -like "*${AppName}*"}
foreach ($file in $FilesToRemove) {
    Remove-Item $file.FullName -Force -ErrorAction SilentlyContinue
    Write-Host "Removed ${AppName} file: ${file.Name}" -ForegroundColor Yellow
}

# Remove scc tools from Downloads
$AppName = "scc"
$FilesToRemove = Get-ChildItem "$env:USERPROFILE\Downloads" -File -Recurse -ErrorAction SilentlyContinue | Where-Object {$_.Name -like "*${AppName}*"}
foreach ($file in $FilesToRemove) {
    Remove-Item $file.FullName -Force -ErrorAction SilentlyContinue
    Write-Host "Removed ${AppName} file: ${file.Name}" -ForegroundColor Yellow
}

# Stage 4: Uninstall RMM applications from registry
Write-Host "Stage 4: Uninstalling RMM applications from registry..." -ForegroundColor Green

$AppName = "fleet"
$UninstallEntries = Get-ItemProperty "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" -EA SilentlyContinue | ? {$_.DisplayName -like "*${AppName}*"}

foreach ($entry in $UninstallEntries) {
    $UninstallString = $entry.QuietUninstallString
    if (-not $UninstallString) {
        $UninstallString = $entry.UninstallString
    }
    
    if ($UninstallString -match "msiexec") {
        $UninstallString = $UninstallString -replace '(?i)/I(?=\s|$)', '/X'
        Start-Process cmd.exe -ArgumentList "/c $UninstallString /qn /norestart" -Wait
    }
    elseif ($UninstallString) {
        Start-Process cmd.exe -ArgumentList "/c $UninstallString /quiet /silent /norestart" -Wait
    }
    
    Write-Host "Uninstalled ${AppName} application with display name: ${entry.DisplayName}" -ForegroundColor Yellow
}

# Stage 5: Uninstall RMM applications from registry
$AppName = "scc"
$UninstallEntries = Get-ItemProperty "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" -EA SilentlyContinue | ? {$_.DisplayName -like "*${AppName}*"}

foreach ($entry in $UninstallEntries) {
    $UninstallString = $entry.QuietUninstallString
    if (-not $UninstallString) {
        $UninstallString = $entry.UninstallString
    }
    
    if ($UninstallString -match "msiexec") {
        $UninstallString = $UninstallString -replace '(?i)/I(?=\s|$)', '/X'
        Start-Process cmd.exe -ArgumentList "/c $UninstallString /qn /norestart" -Wait
    }
    elseif ($UninstallString) {
        Start-Process cmd.exe -ArgumentList "/c $UninstallString /quiet /silent /norestart" -Wait
    }
    
    Write-Host "Uninstalled ${AppName} application with display name: ${entry.DisplayName}" -ForegroundColor Yellow
}

Write-Host "All tasks completed successfully! ScreenConnect has been deployed and legacy tools cleaned up." -ForegroundColor Green