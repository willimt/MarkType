# Build Windows x64 Inno Setup installer (requires portable stage + iscc.exe)
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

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

$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
& (Join-Path $Root "scripts\build-portable.ps1") -SkipBuild:$SkipBuild
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$isccPath = $null
$isccCmd = Get-Command iscc -ErrorAction SilentlyContinue
if ($isccCmd) {
    $isccPath = $isccCmd.Source
} else {
    $candidates = @(
        "${env:LOCALAPPDATA}\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe"
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) {
            $isccPath = $candidate
            break
        }
    }
}

if (-not $isccPath) {
    Write-Error "Inno Setup 6 (iscc.exe) not found in PATH, LOCALAPPDATA\Programs, Program Files (x86), or Program Files."
    exit 1
}

$verMatch = Select-String -Path (Join-Path $Root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
$appVersion = if ($verMatch) { $verMatch.Matches[0].Groups[1].Value } else { "0.3.1" }

& $isccPath "/DAppVersion=$appVersion" (Join-Path $Root "packaging\windows\setup.iss")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$InstallerPath = Join-Path $Root "dist\MarkType-windows-x64-setup.exe"
if (-not (Test-Path $InstallerPath)) {
    Write-Error "Installer not found at $InstallerPath"
    exit 1
}

$installerHash = Get-Sha256Hex $InstallerPath
[System.IO.File]::WriteAllText("$InstallerPath.sha256", "$installerHash  MarkType-windows-x64-setup.exe`n")

$sizeMb = [Math]::Round((Get-Item $InstallerPath).Length / 1MB, 2)
Write-Host "Windows installer created: $InstallerPath ($sizeMb MB)"
Write-Host "Installer SHA-256 file   : $InstallerPath.sha256"
