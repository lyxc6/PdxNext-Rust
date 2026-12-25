#requires -Version 7.0
<#
.SYNOPSIS
    Safely restores a single file from a verified snapshot.
.DESCRIPTION
    Checks the snapshot file against its manifest hash, optionally checks the
    current target hash, backs up the current file, restores atomically and
    verifies the restored bytes.
.EXAMPLE
    tools\Restore-FileFromSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-... -RelativePath src\ui\pages\saves.rs
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$SnapshotDir,
    [Parameter(Mandatory)][string]$RelativePath,
    [string]$TargetRoot,
    [string]$BackupDir,
    [string]$ExpectedCurrentSha256
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $TargetRoot) { $TargetRoot = $repoRoot }
if (-not $BackupDir)  { $BackupDir  = Join-Path $repoRoot 'local-artifacts\backups\edit-backups' }
$SnapshotDir = (Resolve-Path -LiteralPath $SnapshotDir).Path

$manifestPath = Join-Path $SnapshotDir 'MANIFEST.sha256'
if (-not (Test-Path -LiteralPath $manifestPath)) { throw "Manifest not found: $manifestPath" }
$entries = Read-PdxManifest -Path $manifestPath
$relative = $RelativePath.Replace('\', '/')
$entry = $entries | Where-Object { $_.RelativePath -eq $relative }
if (-not $entry) { throw "Not in snapshot manifest: $relative" }

$snapshotFile = Join-PdxRelativePath -Root $SnapshotDir -RelativePath $relative
if (-not (Test-Path -LiteralPath $snapshotFile)) { throw "Snapshot file missing: $snapshotFile" }
$snapshotHash = Get-PdxSha256OfFile -Path $snapshotFile
if ($snapshotHash -ne $entry.Hash) {
    throw "Snapshot file is corrupt: expected $($entry.Hash) got $snapshotHash"
}

$target = Join-PdxRelativePath -Root $TargetRoot -RelativePath $relative
if ($ExpectedCurrentSha256 -and (Test-Path -LiteralPath $target)) {
    $currentHash = Get-PdxSha256OfFile -Path $target
    if ($currentHash -ne $ExpectedCurrentSha256.ToUpperInvariant()) {
        throw "Target changed: expected $($ExpectedCurrentSha256.ToUpperInvariant()) got $currentHash. Refusing to restore."
    }
}

$backup = Backup-PdxFile -Path $target -BackupDir $BackupDir -Tag 'pre-restore'
if (-not $PSCmdlet.ShouldProcess($target, "Restore from snapshot $SnapshotDir")) { return }

Write-PdxFileAtomic -Path $target -Bytes ([System.IO.File]::ReadAllBytes($snapshotFile))
$finalHash = Get-PdxSha256OfFile -Path $target
if ($finalHash -ne $entry.Hash) {
    throw "Restore verification failed: expected $($entry.Hash) got $finalHash"
}

Write-Host "Restored: $target"
Write-Host "  sha256: $finalHash"
Write-Host "  previous backup: $backup"
