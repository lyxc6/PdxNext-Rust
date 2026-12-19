#requires -Version 7.0
<#
.SYNOPSIS
    Verifies a snapshot's integrity, and optionally that a source tree still matches it.
.DESCRIPTION
    Re-hashes every file listed in MANIFEST.sha256. With -CheckSource it also
    reports drift, missing files and extra files in the live source tree, which
    is how concurrent changes are detected before an edit.
.EXAMPLE
    scripts\Verify-SourceSnapshot.ps1 -SnapshotDir local-artifacts\src-snapshot-20261219-104255 -CheckSource
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SnapshotDir,
    [string]$SourceRoot,
    [switch]$CheckSource
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $SourceRoot) { $SourceRoot = $repoRoot }
$SnapshotDir = (Resolve-Path -LiteralPath $SnapshotDir).Path
$manifestPath = Join-Path $SnapshotDir 'MANIFEST.sha256'
if (-not (Test-Path -LiteralPath $manifestPath)) { throw "Manifest not found: $manifestPath" }

$manifestHashFile = Join-Path $SnapshotDir 'MANIFEST.sha256.sha256'
if (Test-Path -LiteralPath $manifestHashFile) {
    $expectedManifest = ([System.IO.File]::ReadAllText($manifestHashFile)).Split(' ')[0].Trim()
    $actualManifest = Get-PdxSha256OfFile -Path $manifestPath
    if ($expectedManifest -and $expectedManifest -ne $actualManifest) {
        throw "Manifest hash mismatch: expected $expectedManifest got $actualManifest"
    }
}

$entries = Read-PdxManifest -Path $manifestPath
$problems = [System.Collections.Generic.List[string]]::new()

foreach ($entry in $entries) {
    $path = Join-PdxRelativePath -Root $SnapshotDir -RelativePath $entry.RelativePath
    if (-not (Test-Path -LiteralPath $path)) {
        $problems.Add("MISSING in snapshot: $($entry.RelativePath)")
        continue
    }
    $hash = Get-PdxSha256OfFile -Path $path
    if ($hash -ne $entry.Hash) {
        $problems.Add("CHANGED in snapshot: $($entry.RelativePath) expected $($entry.Hash) got $hash")
    }
}

if ($CheckSource) {
    $known = @{}
    foreach ($entry in $entries) { $known[$entry.RelativePath] = $entry }

    foreach ($entry in $entries) {
        $path = Join-PdxRelativePath -Root $SourceRoot -RelativePath $entry.RelativePath
        if (-not (Test-Path -LiteralPath $path)) {
            $problems.Add("MISSING in source: $($entry.RelativePath)")
            continue
        }
        $hash = Get-PdxSha256OfFile -Path $path
        if ($hash -ne $entry.Hash) {
            $problems.Add("DRIFT in source: $($entry.RelativePath) snapshot $($entry.Hash) now $hash")
        }
    }

    $roots = $entries | ForEach-Object { ($_.RelativePath -split '/')[0] } | Select-Object -Unique
    foreach ($root in $roots) {
        $rootPath = Join-Path $SourceRoot $root
        if (-not (Test-Path -LiteralPath $rootPath)) { continue }
        foreach ($file in Get-ChildItem -LiteralPath $rootPath -Recurse -File) {
            $rel = [System.IO.Path]::GetRelativePath($SourceRoot, $file.FullName).Replace('\', '/')
            if (-not $known.ContainsKey($rel)) {
                $problems.Add("EXTRA in source (not in snapshot): $rel")
            }
        }
    }
}

if ($problems.Count -gt 0) {
    foreach ($problem in $problems) { Write-Host $problem }
    throw "Snapshot verification failed with $($problems.Count) problem(s)."
}

$suffix = if ($CheckSource) { ' (source tree matches snapshot)' } else { '' }
Write-Host ("Snapshot OK: {0} files verified{1}." -f $entries.Count, $suffix)
