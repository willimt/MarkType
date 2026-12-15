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

$verMatch = Select-String -LiteralPath (Join-Path $Root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $verMatch) { throw "Missing MarkType version in Cargo.toml" }
$appVersion = $verMatch.Matches[0].Groups[1].Value
$setupScript = Join-Path $Root "packaging\windows\setup.iss"
# Match each staged file and its installation directory to the verified ZIP.
$setupFiles = Get-Content -LiteralPath $setupScript | Where-Object { $_.StartsWith('Source: ') }
$portable = [System.IO.Compression.ZipFile]::OpenRead((Join-Path $Root "dist\MarkType-windows-x64.zip"))
try {
    if ($setupFiles.Count -ne $portable.Entries.Count) { throw "Installer and portable file counts differ" }
    foreach ($entry in $portable.Entries) {
        $relative = $entry.FullName.Replace('/', '\')
        $destDir = [System.IO.Path]::GetDirectoryName("{app}\$relative")
        $required = 'Source: "..\..\dist\MarkType\{0}"; DestDir: "{1}"; Flags: ignoreversion' -f $relative, $destDir
        if ($setupFiles -cnotcontains $required) { throw "Installer manifest is missing $relative in $destDir" }
    }
} finally { $portable.Dispose() }

$numericVersion = ($appVersion -split '[-+]')[0]
& $isccPath "/DAppVersion=$appVersion" "/DAppNumericVersion=$numericVersion" $setupScript
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$InstallerPath = Join-Path $Root "dist\MarkType-windows-x64-setup.exe"
if (-not (Test-Path -LiteralPath $InstallerPath)) {
    Write-Error "Installer not found at $InstallerPath"
    exit 1
}

# Inno Setup pads the version string resources to a fixed width.
$versionInfo = (Get-Item -LiteralPath $InstallerPath).VersionInfo
if ($versionInfo.ProductVersion.Trim() -cne $appVersion -or $versionInfo.FileVersion.Trim() -cne $appVersion) {
    throw "Installer version does not match $appVersion."
}
$installerHash = Get-Sha256Hex $InstallerPath
[System.IO.File]::WriteAllText("$InstallerPath.sha256", "$installerHash  MarkType-windows-x64-setup.exe`n")

$sizeMb = [Math]::Round((Get-Item -LiteralPath $InstallerPath).Length / 1MB, 2)
Write-Host "Windows installer created: $InstallerPath ($sizeMb MB)"
Write-Host "Installer SHA-256 file   : $InstallerPath.sha256"
