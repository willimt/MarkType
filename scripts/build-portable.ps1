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
Set-Location -LiteralPath $Root

if (-not $SkipBuild) {
    cargo build --locked --release --bin marktype
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$ReleaseExe = Join-Path $Root "target\release\marktype.exe"
if (-not (Test-Path -LiteralPath $ReleaseExe)) {
    Write-Error "Release binary not found at $ReleaseExe"
    exit 1
}

$StageDir = Join-Path $Root "dist\MarkType"
$ZipPath = Join-Path $Root "dist\MarkType-windows-x64.zip"

$verMatch = Select-String -LiteralPath (Join-Path $Root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $verMatch) { throw "Missing MarkType version in Cargo.toml" }
$version = $verMatch.Matches[0].Groups[1].Value
if ((Get-Item -LiteralPath $ReleaseExe).VersionInfo.ProductVersion -cne $version) {
    throw "Rebuild marktype.exe before packaging version $version."
}
# Keep ZIP entry names relative to marktype.exe, using forward slashes so
# the README and the PDF guide retain their links after extraction.
$packageFiles = @(
    'marktype.exe', 'README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md',
    'docs/PDF_EXPORT.md', 'docs/WRITING_TOOLS.md', 'docs/template-gallery.png',
    'assets/icons/marktype.svg',
    'assets/template-samples/formal-spec/zh-body.png',
    'assets/template-samples/field-notes/en-body.png',
    'docs/ARCHITECTURE.md', 'docs/PERFORMANCE.md',
    'docs/images/workbench-overview.svg', 'docs/images/markdown-comparison.png',
    'docs/images/image-workflow.svg', 'docs/images/html-reader.png',
    'docs/images/templates-technical.png', 'docs/images/templates-writing.png',
    'docs/images/formal-spec-detail.png', 'docs/images/field-notes-detail.png',
    'docs/images/heading-navigation.svg', 'docs/images/theme-pairs.svg'
)

foreach ($name in $packageFiles) {
    $source = if ($name -eq 'marktype.exe') { $ReleaseExe } else { Join-Path $Root $name }
    $target = Join-Path $StageDir $name
    [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($target))
    Copy-Item -LiteralPath $source -Destination $target -Force
}

# Only include files in the manifest. Use maximum Deflate compression on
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
        foreach ($name in $packageFiles) {
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $StageDir $name), $name, $level)
        }
    } finally { $archive.Dispose() }
    $check = [System.IO.Compression.ZipFile]::OpenRead($tempZip)
    try {
        if ($check.Entries.Count -ne $packageFiles.Count) { throw "Unexpected ZIP contents" }
        foreach ($name in $packageFiles) {
            $entry = $check.GetEntry($name)
            $expected = (Get-Item -LiteralPath (Join-Path $StageDir $name)).Length
            if ($name.Contains('\') -or -not $entry -or $expected -eq 0 -or $entry.Length -ne $expected) {
                throw "Missing or incomplete portable package file: $name"
            }
        }
    } finally { $check.Dispose() }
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

$sizeMb = [Math]::Round((Get-Item -LiteralPath $ZipPath).Length / 1MB, 2)
Write-Host "Portable package created: $ZipPath ($sizeMb MB)"
Write-Host "Portable SHA-256 file  : $ZipPath.sha256"
exit 0
