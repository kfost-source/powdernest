<#
.SYNOPSIS
  Builds the PowderNest installer from a clean checkout.

.DESCRIPTION
  One command:   powershell -ExecutionPolicy Bypass -File build.ps1
  Output:        dist\PowderNest-Setup-<version>.exe

  Prerequisites (all install per user, no administrator rights):
    - Rust, GNU toolchain:   rustup-init -y --default-host x86_64-pc-windows-gnu
    - MinGW binutils:        winget install BrechtSanders.WinLibs.POSIX.MSVCRT --scope user
    - Inno Setup 6:          winget install JRSoftware.InnoSetup --scope user

  The version is read from Cargo.toml and stamped into the installer, both
  executables and every exported manifest.

.PARAMETER SkipTests
  Do not run the test suite before packaging.
#>
param([switch]$SkipTests)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

function Find-Tool([string]$name, [string[]]$candidates) {
    $cmd = Get-Command $name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($c in $candidates) { if ($c -and (Test-Path $c)) { return $c } }
    return $null
}

$cargo = Find-Tool 'cargo' @("$env:USERPROFILE\.cargo\bin\cargo.exe")
if (-not $cargo) { throw 'cargo was not found. Install Rust with the GNU toolchain (see the header of this script).' }

# The Rust GNU target needs dlltool and a GNU assembler on the PATH.
$binutils = Find-Tool 'dlltool' @()
if (-not $binutils) {
    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'mingw64\bin' } | Where-Object { Test-Path (Join-Path $_ 'dlltool.exe') } | Select-Object -First 1
    if (-not $winlibs) { throw 'dlltool was not found. Install WinLibs MinGW (see the header of this script).' }
    $env:PATH = "$winlibs;$env:PATH"
}
$env:PATH = "$(Split-Path -Parent $cargo);$env:PATH"

$iscc = Find-Tool 'iscc' @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe")
if (-not $iscc) { throw 'Inno Setup 6 (ISCC.exe) was not found. Install it (see the header of this script).' }

# Windows limits path lengths; keep build artefacts on a short path.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:USERPROFILE '.powdernest-build\target' }

# The compiler writes source paths into the programs (for panic messages).
# Shorten them so that no program contains the name of the account it was built in.
$home1 = $env:USERPROFILE
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $home1 '.cargo' }
$remap = @(
    "--remap-path-prefix=$home1=home",
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$($env:CARGO_TARGET_DIR)=target",
    "--remap-path-prefix=$($env:CARGO_TARGET_DIR.Replace('/', '\'))=target",
    "--remap-path-prefix=$root=powdernest"
)
$env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]0x1f

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Building PowderNest $version"

if (-not $SkipTests) {
    & $cargo test --release --locked --workspace
    if ($LASTEXITCODE -ne 0) { throw 'The test suite failed; not packaging.' }
}
& $cargo build --release --locked -p pn-app -p pn-cli
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }

foreach ($exe in 'PowderNest.exe', 'pnest.exe') {
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $env:CARGO_TARGET_DIR "release\$exe")))
    if ($text -match [regex]::Escape($home1) -or $text -match [regex]::Escape($home1.Replace('\', '/'))) { throw "$exe contains the path of this account's folder" }
}

$dist = Join-Path $root 'dist'
$stage = Join-Path $dist 'stage'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force (Join-Path $stage 'profiles') | Out-Null
$rel = Join-Path $env:CARGO_TARGET_DIR 'release'
Copy-Item (Join-Path $rel 'PowderNest.exe') $stage
Copy-Item (Join-Path $rel 'pnest.exe') $stage
Copy-Item (Join-Path $root 'profiles\default.json') (Join-Path $stage 'profiles')
Copy-Item (Join-Path $root 'README.md') (Join-Path $stage 'README.md')
if (Test-Path (Join-Path $root 'THIRD-PARTY.md')) { Copy-Item (Join-Path $root 'THIRD-PARTY.md') $stage }
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $stage 'LICENSE.txt')

& $iscc "/DAppVersion=$version" "/DStage=$stage" "/DOutDir=$dist" '/Qp' (Join-Path $root 'installer\powdernest.iss')
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed.' }

$setup = Join-Path $dist "PowderNest-Setup-$version.exe"
$size = (Get-Item $setup).Length
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
Write-Host ''
Write-Host "Installer: $setup"
Write-Host ("Size:      {0:N1} MB ({1:N0} bytes)" -f ($size / 1MB), $size)
Write-Host "SHA-256:   $hash"
