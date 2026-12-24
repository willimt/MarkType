<#
.SYNOPSIS
    One-click Windows build script for MarkType.

.DESCRIPTION
    Builds MarkType into dist\marktype.exe (release) or dist\marktype-debug.exe (debug),
    optionally running workspace checks, staging the portable ZIP, or building the Inno Setup installer.
#>
[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [switch]$Check,
    [switch]$Portable,
    [switch]$Installer,
    [switch]$Clean,
    [switch]$Open,
    [switch]$Run,
    [switch]$Preview,
    [switch]$NoPause,
    [switch]$Help
)

$ErrorActionPreference = "Stop"

function Show-Usage {
    @"
MarkType One-Click Build Script

Usage:
  .\build.bat [options]
  .\scripts\build.ps1 [options]

Options:
  -Profile <release|debug>   Build profile (default: release)
  -Check                     Run scripts\check.ps1 before building
  -Portable                  Package dist\MarkType-windows-x64.zip + .sha256
  -Installer                 Build Inno Setup installer (implies -Portable)
  -Clean                     Run cargo clean before building
  -Open                      Open Explorer and select the output executable
  -Preview                   Launch output executable with --preview after build
  -Run                       Launch output executable after build
  -NoPause                   Do not pause at exit even when launched from Explorer
  -Help                      Show this help message and exit

Examples:
  .\build.bat
  .\build.bat -Check -Portable
  .\build.bat -Open
  .\scripts\build.ps1 -Profile debug -Preview
"@ | Write-Host
}

function Get-Sha256Hex {
    param([string]$FilePath)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($FilePath)
    try {
        $hashBytes = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($hashBytes).Replace("-", "").ToLowerInvariant())
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Test-LaunchedFromExplorer {
    if ($NoPause -or $env:MT_BATCH_LAUNCH -ne "1") {
        return $false
    }
    try {
        $me = Get-CimInstance Win32_Process -Filter "ProcessId=$PID" -ErrorAction Stop
        if (-not $me -or -not $me.ParentProcessId) { return $false }
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($me.ParentProcessId)" -ErrorAction Stop
        if (-not $parent -or $parent.Name -ne "cmd.exe" -or -not $parent.ParentProcessId) { return $false }
        $grand = Get-CimInstance Win32_Process -Filter "ProcessId=$($parent.ParentProcessId)" -ErrorAction Stop
        return ($null -ne $grand -and $grand.Name -eq "explorer.exe")
    } catch {
        return $false
    }
}

if ($Help) {
    Show-Usage
    exit 0
}

$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$OrigLocation = Get-Location
$exitCode = 0
$skipPause = $false

try {
    Set-Location $Root

    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "cargo not found in PATH. Install Rust via https://rustup.rs and restart your terminal."
    }

    if ($Profile -eq "debug" -and ($Portable -or $Installer)) {
        throw "-Portable and -Installer require -Profile release."
    }

    $verMatch = Select-String -Path (Join-Path $Root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    $version = if ($verMatch) { $verMatch.Matches[0].Groups[1].Value } else { "unknown" }

    Write-Host "==> MarkType v$version [$Profile]" -ForegroundColor Cyan
    $sw = [System.Diagnostics.Stopwatch]::StartNew()

    if ($Clean) {
        Write-Host "==> Cleaning target artifacts..."
        cargo clean
        if ($LASTEXITCODE -ne 0) { throw "cargo clean failed (exit $LASTEXITCODE)." }
    }

    if ($Check) {
        Write-Host "==> Running verification gate (scripts\check.ps1)..."
        & (Join-Path $Root "scripts\check.ps1")
        if ($LASTEXITCODE -ne 0) { throw "Verification gate failed (exit $LASTEXITCODE)." }
    }

    $buildJobsArgs = @()
    $lowVm = $false
    try {
        $freeVmKb = (Get-CimInstance Win32_OperatingSystem -ErrorAction Stop).FreeVirtualMemory
        if ($freeVmKb -and $freeVmKb -lt 6291456) {
            $lowVm = $true
            $freeVmGb = [Math]::Round($freeVmKb / 1MB, 2)
            Write-Host "==> Low free virtual memory (${freeVmGb} GB < 6 GB); limiting cargo to -j 1." -ForegroundColor Yellow
            $buildJobsArgs = @("-j", "1")
        }
    } catch {
        # Non-fatal: fall back to Cargo's default parallelism.
    }

    Write-Host "==> Building marktype ($Profile)..."
    if ($Profile -eq "release") {
        cargo build --locked --release --bin marktype @buildJobsArgs
        if ($LASTEXITCODE -ne 0) {
            if ($lowVm) {
                throw "cargo build --release failed (exit $LASTEXITCODE). Low free virtual memory detected: try '.\build.bat -Profile debug' for a local build without LTO, or free commit memory / increase the Windows pagefile before retrying release."
            }
            throw "cargo build --release failed (exit $LASTEXITCODE)."
        }
        $srcExe = Join-Path $Root "target\release\marktype.exe"
        $outExeName = "marktype.exe"
    } else {
        cargo build --locked --bin marktype @buildJobsArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build (debug) failed (exit $LASTEXITCODE)." }
        $srcExe = Join-Path $Root "target\debug\marktype.exe"
        $outExeName = "marktype-debug.exe"
    }

    if (-not (Test-Path $srcExe)) {
        throw "Built binary not found at: $srcExe"
    }

    $distDir = Join-Path $Root "dist"
    New-Item -ItemType Directory -Force -Path $distDir | Out-Null
    $outExe = Join-Path $distDir $outExeName

    try {
        Copy-Item -Path $srcExe -Destination $outExe -Force
    } catch {
        throw "Failed to copy executable to '$outExe' (close any running MarkType window and retry): $($_.Exception.Message)"
    }

    if ($Installer) {
        Write-Host "==> Building portable stage & Windows installer..."
        & (Join-Path $Root "scripts\build-installer.ps1") -SkipBuild
        if ($LASTEXITCODE -ne 0) { throw "Installer build failed (exit $LASTEXITCODE)." }
    } elseif ($Portable) {
        Write-Host "==> Packaging portable ZIP..."
        & (Join-Path $Root "scripts\build-portable.ps1") -SkipBuild
        if ($LASTEXITCODE -ne 0) { throw "Portable packaging failed (exit $LASTEXITCODE)." }
    }

    $sw.Stop()
    $sizeMb = [Math]::Round((Get-Item $outExe).Length / 1MB, 2)
    $sha256 = Get-Sha256Hex $outExe
    $elapsed = [Math]::Round($sw.Elapsed.TotalSeconds, 1)

    Write-Host ""
    Write-Host "Build succeeded in ${elapsed}s" -ForegroundColor Green
    Write-Host "  Version : $version ($Profile)"
    Write-Host "  Output  : $outExe"
    Write-Host "  Size    : $sizeMb MB"
    Write-Host "  SHA-256 : $sha256"

    if ($Open) {
        Start-Process explorer.exe -ArgumentList "/select,`"$outExe`""
    }
    if ($Preview) {
        Start-Process -FilePath $outExe -ArgumentList "--preview"
    } elseif ($Run) {
        Start-Process -FilePath $outExe
    }
} catch {
    $exitCode = 1
    Write-Host ""
    Write-Host "[ERROR] $($_.Exception.Message)" -ForegroundColor Red
} finally {
    Set-Location $OrigLocation
    if (-not $skipPause -and (Test-LaunchedFromExplorer)) {
        Write-Host ""
        $null = Read-Host "Press Enter to close"
    }
}

exit $exitCode
