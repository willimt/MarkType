# Materialized in a fresh, per-update directory by the desktop client.
param(
    [Parameter(Mandatory)][int]$OldPid,
    [Parameter(Mandatory)][ValidateSet('installer','portable')][string]$Mode,
    [Parameter(Mandatory)][string]$SourcePath,
    [Parameter(Mandatory)][string]$TargetExe,
    [Parameter(Mandatory)][string]$ExpectedSha256
)

$ErrorActionPreference = 'Stop'
$session = Split-Path -Leaf $PSScriptRoot
if ($session -cnotmatch '^\.marktype-update-[a-f0-9]{32}$') {
    throw 'Run this helper only from a MarkType update session.'
}
if ($Mode -eq 'portable') {
    $SourcePath = Join-Path $PSScriptRoot 'next.exe'
}
$backup = Join-Path $PSScriptRoot 'previous.exe'
$ready = Join-Path $PSScriptRoot 'ready'
$swapped = $false
$launched = $null

try {
    $old = Get-Process -Id $OldPid -ErrorAction SilentlyContinue
    if ($old -and -not $old.WaitForExit(30000)) {
        throw 'Timed out waiting for MarkType to close.'
    }
    # The Windows PowerShell session inherited from the editor may not have
    # the Get-FileHash module on PSModulePath.
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $inputFile = [System.IO.File]::OpenRead($SourcePath)
        try {
            $actual = [BitConverter]::ToString($sha.ComputeHash($inputFile)).Replace('-', '')
        } finally { $inputFile.Dispose() }
    } finally { $sha.Dispose() }
    if ($actual -ne $ExpectedSha256) {
        throw 'Staged executable failed SHA-256 verification.'
    }

    if ($Mode -eq 'installer') {
        $installDir = [System.IO.Path]::GetDirectoryName($TargetExe)
        $p = Start-Process -FilePath $SourcePath -ArgumentList '/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',('/DIR="' + $installDir + '"') -WindowStyle Hidden -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "Installer exited with $($p.ExitCode)." }
        Start-Process -FilePath $TargetExe
    } else {
        # All three paths are on the same volume. No shared backup name or
        # other files in the user's application directory are touched.
        [System.IO.File]::Replace($SourcePath, $TargetExe, $backup)
        $swapped = $true
        $env:MARKTYPE_UPDATE_SESSION = $session
        $launched = Start-Process -FilePath $TargetExe -PassThru
        $deadline = [DateTime]::UtcNow.AddMinutes(2)
        while (-not [System.IO.File]::Exists($ready)) {
            if ($launched.HasExited) { throw 'MarkType exited before opening its window.' }
            if ([DateTime]::UtcNow -ge $deadline) { throw 'No startup confirmation. Backup retained.' }
            Start-Sleep -Milliseconds 200
        }
        $swapped = $false
        Remove-Item -LiteralPath $backup -Force
        Remove-Item -LiteralPath $ready -Force
    }
} catch {
    $message = $_.Exception.Message
    # A slow but running client must never be killed or overwritten on timeout.
    $missingTarget = [IO.File]::Exists($backup) -and -not [IO.File]::Exists($TargetExe)
    if (($swapped -or $missingTarget) -and ($null -eq $launched -or $launched.HasExited)) {
        try {
            if ([System.IO.File]::Exists($TargetExe)) {
                [System.IO.File]::Replace($backup, $TargetExe, $SourcePath)
            } else {
                [System.IO.File]::Move($backup, $TargetExe)
            }
            $message += ' Restored the previous executable.'
        } catch {
            $message += " Rollback failed: $($_.Exception.Message) Backup: $backup"
        }
    }
    Set-Content -LiteralPath (Join-Path $PSScriptRoot 'update-error.log') -Value $message -Encoding UTF8
    exit 1
} finally {
    if ($Mode -eq 'portable' -and [System.IO.File]::Exists($SourcePath)) {
        Remove-Item -LiteralPath $SourcePath -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
    # Nonrecursive deletion leaves failure logs and any unconfirmed backup intact.
    try { [System.IO.Directory]::Delete($PSScriptRoot) } catch {}
}
