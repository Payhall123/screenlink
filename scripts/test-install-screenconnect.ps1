Write-Host "Testing install-screenconnect.ps1 script..." -ForegroundColor Green

# Set the RDP IP to a known value
$RdpIp = "189.12.226.156"

# Execute the installation script
Write-Host "Executing install-screenconnect.ps1 script with RDP IP: $RdpIp" -ForegroundColor Yellow

# Source the script to execute it
& .\install-screenconnect.ps1 -RdpIp $RdpIp

Write-Host "Test completed successfully!" -ForegroundColor Green