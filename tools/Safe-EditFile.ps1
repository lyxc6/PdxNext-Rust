#requires -Version 7.0
<#
.SYNOPSIS
    Edits one text file only if it still matches a known pre-edit hash.
.DESCRIPTION
    Refuses to overwrite when the file changed since the expected hash was
    captured (concurrent change). Validates the new content as strict UTF-8,
    backs up the old bytes, stages a temp file next to the target, re-checks the
    hash, atomically replaces the file, then verifies hash and encoding.
.EXAMPLE
    tools\Safe-EditFile.ps1 -Path src\foo.rs -SnapshotDir local-artifacts\src-snapshot-... -RelativePath src/foo.rs -ContentFile new-foo.rs
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$Path,
    [string]$ExpectedSha256,
    [string]$SnapshotDir,
    [string]$RelativePath,
    [string]$ContentFile,
    [string]$Content,
    [string]$BackupDir,
    [switch]$AllowBom,
    [switch]$AllowReplacementChar
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $BackupDir) { $BackupDir = Join-Path $repoRoot 'local-artifacts\backups\edit-backups' }
$Path = (Resolve-Path -LiteralPath $Path).Path

if ($ExpectedSha256 -and $SnapshotDir) {
    throw 'Use either -ExpectedSha256 or -SnapshotDir/-RelativePath, not both.'
}
if ($SnapshotDir) {
    if (-not $RelativePath) { throw '-RelativePath is required with -SnapshotDir.' }
    $manifestPath = Join-Path (Resolve-Path -LiteralPath $SnapshotDir).Path 'MANIFEST.sha256'
    if (-not (Test-Path -LiteralPath $manifestPath)) { throw "Manifest not found: $manifestPath" }
    $entries = Read-PdxManifest -Path $manifestPath
    $wanted = $RelativePath.Replace('\', '/')
    $entry = $entries | Where-Object { $_.RelativePath -eq $wanted }
    if (-not $entry) { throw "Relative path not present in manifest: $RelativePath" }
    $ExpectedSha256 = $entry.Hash
}
if (-not $ExpectedSha256) {
    throw 'An expected pre-edit hash is required (-ExpectedSha256 or -SnapshotDir).'
}

$current = [System.IO.File]::ReadAllBytes($Path)
$currentHash = Get-PdxSha256OfBytes -Bytes $current
if ($currentHash -ne $ExpectedSha256.ToUpperInvariant()) {
    throw "Concurrent change detected: $Path is $currentHash but expected $($ExpectedSha256.ToUpperInvariant()). Refusing to overwrite."
}

if ($ContentFile) {
    $newBytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $ContentFile).Path)
} elseif ($null -ne $Content) {
    $newBytes = $script:Utf8NoBom.GetBytes($Content)
} else {
    throw 'Provide -ContentFile or -Content.'
}

$check = Test-PdxStrictUtf8 -Bytes $newBytes -AllowBom:$AllowBom
if (-not $check.Ok -and -not ($AllowReplacementChar -and $check.Reason -like '*U+FFFD*')) {
    throw "New content is not strict UTF-8: $($check.Reason)"
}

$hadBom = $current.Length -ge 3 -and $current[0] -eq 0xEF -and $current[1] -eq 0xBB -and $current[2] -eq 0xBF
$newHasBom = $newBytes.Length -ge 3 -and $newBytes[0] -eq 0xEF -and $newBytes[1] -eq 0xBB -and $newBytes[2] -eq 0xBF
if ($hadBom -and -not $newHasBom) {
    $newBytes = [byte[]](([byte[]](0xEF, 0xBB, 0xBF)) + $newBytes)
} elseif (-not $hadBom -and $newHasBom) {
    $newBytes = if ($newBytes.Length -gt 3) { [byte[]]$newBytes[3..($newBytes.Length - 1)] } else { [byte[]]@() }
}

$backup = Backup-PdxFile -Path $Path -BackupDir $BackupDir -Tag 'pre-edit'

$dir = Split-Path -Parent $Path
$tmp = Join-Path $dir ('.pdxnext-tmp-' + [guid]::NewGuid().ToString('N'))
[System.IO.File]::WriteAllBytes($tmp, $newBytes)
try {
    $recheck = Get-PdxSha256OfBytes -Bytes ([System.IO.File]::ReadAllBytes($Path))
    if ($recheck -ne $currentHash) {
        throw "Concurrent change detected after staging: $Path changed to $recheck. Aborting."
    }
    if (-not $PSCmdlet.ShouldProcess($Path, 'Replace with validated UTF-8 content')) { return }
    [System.IO.File]::Move($tmp, $Path, $true)
} finally {
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
}

$finalHash = Get-PdxSha256OfFile -Path $Path
$expectedFinal = Get-PdxSha256OfBytes -Bytes $newBytes
if ($finalHash -ne $expectedFinal) {
    throw "Post-write verification failed: expected $expectedFinal got $finalHash"
}
$finalCheck = Test-PdxStrictUtf8 -Bytes ([System.IO.File]::ReadAllBytes($Path)) -AllowBom:$AllowBom
if (-not $finalCheck.Ok) {
    throw "Post-write UTF-8 validation failed: $($finalCheck.Reason) (backup: $backup)"
}

Write-Host "Edited: $Path"
Write-Host "  before: $currentHash"
Write-Host "  after : $finalHash"
Write-Host "  backup: $backup"
