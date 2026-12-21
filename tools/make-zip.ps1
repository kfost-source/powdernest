# Packs the built installer and a download README into one zip for distribution.
# Run build.ps1 first. Usage:  powershell -ExecutionPolicy Bypass -File tools\make-zip.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$cargo = [IO.File]::ReadAllText((Join-Path $root 'Cargo.toml'))
if ($cargo -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'No version found in Cargo.toml' }
$version = $Matches[1]

$dist = Join-Path $root 'dist'
$installerName = "PowderNest-Setup-$version.exe"
$installer = Join-Path $dist $installerName
if (-not (Test-Path $installer)) { throw "Installer not found: dist\$installerName. Run build.ps1 first." }

$bytes = (Get-Item $installer).Length
$sha = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLower()
$inv = [Globalization.CultureInfo]::InvariantCulture

$readme = [IO.File]::ReadAllText((Join-Path $root 'installer\README-download.md'))
$readme = $readme.Replace('{VERSION}', $version)
$readme = $readme.Replace('{SIZE_MB}', ($bytes / 1MB).ToString('0.0', $inv))
$readme = $readme.Replace('{SIZE_BYTES}', $bytes.ToString('N0', $inv))
$readme = $readme.Replace('{SHA256}', $sha)
if ($readme -match '\{[A-Z_0-9]+\}') { throw "Unfilled placeholder in the download README: $($Matches[0])" }

$stage = Join-Path $dist 'zip-stage'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $installer (Join-Path $stage $installerName)
[IO.File]::WriteAllText((Join-Path $stage 'README.md'), $readme, (New-Object Text.UTF8Encoding($false)))

$zip = Join-Path $dist "PowderNest-$version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal
Remove-Item -Recurse -Force $stage

$zbytes = (Get-Item $zip).Length
Write-Host "Zip:     dist\PowderNest-$version-windows-x64.zip"
Write-Host ("Size:    {0} MB ({1} bytes)" -f ($zbytes / 1MB).ToString('0.0', $inv), $zbytes.ToString('N0', $inv))
Write-Host "SHA-256: $((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower())"
