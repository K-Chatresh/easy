# Installs the newest Easy release for the current user. No admin rights needed.
$ErrorActionPreference = 'Stop'
$url = 'https://github.com/K-Chatresh/easy/releases/latest/download/easy-windows-x64.zip'
$dir = "$env:LOCALAPPDATA\Programs\easy"
$zip = "$env:TEMP\easy-windows-x64.zip"

Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
Expand-Archive -Path $zip -DestinationPath $dir -Force
Remove-Item $zip

$path = [string][Environment]::GetEnvironmentVariable('Path', 'User')
if (($path -split ';') -notcontains $dir) {
    [Environment]::SetEnvironmentVariable('Path', $path.TrimEnd(';') + ";$dir", 'User')
}

Write-Host "Easy installed in $dir. Open a new terminal and type: easy yourfile.ez"