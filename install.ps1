# ssmr installer for Windows.
#   irm https://raw.githubusercontent.com/zgcasas/ssmr/main/install.ps1 | iex
$ErrorActionPreference = 'Stop'
$repo = 'zgcasas/ssmr'
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
$asset = "ssmr-$arch-pc-windows-msvc.zip"
$url = "https://github.com/$repo/releases/latest/download/$asset"
$dir = if ($env:SSMR_INSTALL_DIR) { $env:SSMR_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\ssmr' }

New-Item -ItemType Directory -Force -Path $dir | Out-Null
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
Write-Host "Downloading $url"
Invoke-WebRequest -Uri $url -OutFile (Join-Path $tmp $asset) -UseBasicParsing
Expand-Archive -Path (Join-Path $tmp $asset) -DestinationPath $tmp -Force
Copy-Item (Join-Path $tmp 'ssmr.exe') (Join-Path $dir 'ssmr.exe') -Force
Remove-Item $tmp -Recurse -Force

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $dir) {
  [Environment]::SetEnvironmentVariable('Path', "$userPath;$dir", 'User')
  Write-Host "Added $dir to your user PATH (restart your terminal)."
}
Write-Host "Installed ssmr to $dir\ssmr.exe"
