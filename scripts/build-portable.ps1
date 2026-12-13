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

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $ReleaseExe (Join-Path $StageDir "marktype.exe")
Copy-Item (Join-Path $Root "README.md") (Join-Path $StageDir "README.md")

if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal

$zipHash = Get-Sha256Hex $ZipPath
[System.IO.File]::WriteAllText("$ZipPath.sha256", "$zipHash  MarkType-windows-x64.zip`n")

$sizeMb = [Math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
Write-Host "Portable package created: $ZipPath ($sizeMb MB)"
Write-Host "Portable SHA-256 file  : $ZipPath.sha256"
