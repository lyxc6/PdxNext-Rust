#requires -Version 7.0
<#
.SYNOPSIS
    Creates a byte-exact, hashed snapshot of a source tree (default: src/).
.DESCRIPTION
    Copies every file recursively (including untracked files), writes
    MANIFEST.sha256, MANIFEST.sha256.sha256 and SNAPSHOT-INFO.txt.
    No source file is ever modified.
.EXAMPLE
    scripts\New-SourceSnapshot.ps1 -Reason 'Before encoding-sensitive edit'
#>
[CmdletBinding()]
param(
    [string]$Source,
    [string]$OutRoot,
    [string]$Label = 'src-snapshot',
    [string]$Reason = 'POST-INCIDENT safety snapshot before code edits'
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $Source)  { $Source  = Join-Path $repoRoot 'src' }
if (-not $OutRoot) { $OutRoot = Join-Path $repoRoot 'local-artifacts' }
$Source = (Resolve-Path -LiteralPath $Source).Path
if (-not (Test-Path -LiteralPath $OutRoot)) {
    New-Item -ItemType Directory -Path $OutRoot -Force | Out-Null
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$dest = Join-Path $OutRoot "$Label-$stamp"
if (Test-Path -LiteralPath $dest) { throw "Snapshot destination already exists: $dest" }
New-Item -ItemType Directory -Path $dest | Out-Null

$leaf = Split-Path -Leaf $Source
Copy-Item -LiteralPath $Source -Destination (Join-Path $dest $leaf) -Recurse

$files = @(Get-ChildItem -LiteralPath (Join-Path $dest $leaf) -Recurse -File)
$rows = foreach ($file in $files) {
    $rel = [System.IO.Path]::GetRelativePath($dest, $file.FullName).Replace('\', '/')
    '{0}  {1}  {2}' -f (Get-PdxSha256OfFile -Path $file.FullName), $file.Length, $rel
}

$manifestPath = Join-Path $dest 'MANIFEST.sha256'
[System.IO.File]::WriteAllLines($manifestPath, [string[]]$rows, $script:Utf8NoBom)
$manifestHash = Get-PdxSha256OfFile -Path $manifestPath
[System.IO.File]::WriteAllText(
    (Join-Path $dest 'MANIFEST.sha256.sha256'),
    $manifestHash + "  MANIFEST.sha256`n",
    $script:Utf8NoBom)

$total = ($files | Measure-Object -Property Length -Sum).Sum
$info = @(
    'PDXNEXT SOURCE SNAPSHOT',
    "Created: $((Get-Date).ToString('o'))",
    "Source: $Source",
    "Reason: $Reason",
    'Scope: full recursive byte copy, INCLUDING untracked files.',
    'Note: if git is unavailable, tracked and untracked files cannot be separated; the copy is a superset.',
    "File count: $($files.Count)",
    "Total bytes: $total",
    "Manifest SHA256: $manifestHash",
    'Verify with: scripts\Verify-SourceSnapshot.ps1 -SnapshotDir <this dir>'
)
[System.IO.File]::WriteAllLines(
    (Join-Path $dest 'SNAPSHOT-INFO.txt'),
    [string[]]$info,
    $script:Utf8NoBom)

Write-Host "Snapshot created: $dest"
Write-Host ("Files: {0}  Bytes: {1}" -f $files.Count, $total)
Write-Host "Manifest SHA256: $manifestHash"
