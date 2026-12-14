# Build Windows x64 portable package into dist/MarkType-windows-x64.zip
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
Set-Location $Root

if (-not $SkipBuild) {
    cargo build --locked --release --bin marktype
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$ReleaseExe = Join-Path $Root "target\release\marktype.exe"
if (-not (Test-Path $ReleaseExe)) {
    Write-Error "Release binary not found at $ReleaseExe"
    exit 1
}

$StageDir = Join-Path $Root "dist\MarkType"
$ZipPath = Join-Path $Root "dist\MarkType-windows-x64.zip"

New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $ReleaseExe (Join-Path $StageDir "marktype.exe")
Copy-Item (Join-Path $Root "README.md") (Join-Path $StageDir "README.md")

# Write only the two distribution files. Use maximum Deflate compression on
# modern .NET, with a Windows PowerShell 5.1 compatible fallback.
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$level = [System.IO.Compression.CompressionLevel]::Optimal
if ([Enum]::IsDefined([System.IO.Compression.CompressionLevel], 'SmallestSize')) {
    $level = [System.IO.Compression.CompressionLevel]::SmallestSize
}
$tempZip = "$ZipPath.$([Guid]::NewGuid().ToString('N')).tmp"
$archive = [System.IO.Compression.ZipFile]::Open($tempZip, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    try {
        foreach ($name in @('marktype.exe', 'README.md')) {
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $StageDir $name), $name, $level)
        }
    } finally { $archive.Dispose() }
    if ([System.IO.File]::Exists($ZipPath)) {
        [System.IO.File]::Replace($tempZip, $ZipPath, [System.Management.Automation.Language.NullString]::Value)
    } else {
        [System.IO.File]::Move($tempZip, $ZipPath)
    }
} finally {
    if ([System.IO.File]::Exists($tempZip)) { [System.IO.File]::Delete($tempZip) }
}

$zipHash = Get-Sha256Hex $ZipPath
[System.IO.File]::WriteAllText("$ZipPath.sha256", "$zipHash  MarkType-windows-x64.zip`n")

$sizeMb = [Math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
Write-Host "Portable package created: $ZipPath ($sizeMb MB)"
Write-Host "Portable SHA-256 file  : $ZipPath.sha256"
exit 0
