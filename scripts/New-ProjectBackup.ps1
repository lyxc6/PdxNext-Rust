#requires -Version 7.0
<#
.SYNOPSIS
    Creates a byte-exact local backup of the project inputs with a manifest.
.DESCRIPTION
    Copies the whitelisted project inputs (Cargo files, src, tests, scripts,
    docs, config, ...) while pruning excluded directories and files (.git,
    target, runtime data, secrets, generated artifacts). Writes
    MANIFEST.sha256, MANIFEST.sha256.sha256 under tree/ and BACKUP-INFO.txt.
    Never touches .git or modifies source files.
.EXAMPLE
    scripts\New-ProjectBackup.ps1 -HeadCommit 15394ba71e32cbfbb63f035684bb9df91b5bf7ac
#>
[CmdletBinding()]
param(
    [string[]]$Include,
    [string[]]$ExcludePattern,
    [string]$OutRoot,
    [string]$Label = 'project-backup',
    [string]$Reason = 'Local rollback point for project inputs',
    [string]$HeadCommit
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $Include) {
    $Include = @(
        'AGENTS.md', 'README.md', 'Cargo.toml', 'Cargo.lock', '.gitignore', '.codex',
        'src', 'tests', 'scripts', 'docs', 'examples', 'fixtures', 'installer'
    )
}
if (-not $ExcludePattern) {
    $ExcludePattern = @(
        '.git', 'target', 'target-*', 'local-artifacts', 'dist', '.test-data-*', 'evidence',
        'installer/payload', 'installer/target',
        '*.log', '*.tmp', '*.pid', 'mcp-calls.jsonl', 'playsets.json',
        'Thumbs.db', '.DS_Store', 'desktop.ini',
        '.env', '.env.*', '*.pem', '*.key', '*.pfx', '*.p12', '*.jks', '*.keystore',
        'id_rsa', 'id_rsa.*', 'id_ed25519', 'id_ed25519.*', '*.secret'
    )
}
if (-not $OutRoot) { $OutRoot = Join-Path $repoRoot 'local-artifacts' }
if (-not (Test-Path -LiteralPath $OutRoot)) {
    New-Item -ItemType Directory -Path $OutRoot -Force | Out-Null
}

function Test-PdxExcluded {
    param([Parameter(Mandatory)][string]$RelativePath)
    $segments = $RelativePath -split '/'
    foreach ($pattern in $ExcludePattern) {
        if ($pattern.Contains('/')) {
            if ($RelativePath -like $pattern -or $RelativePath -like "$pattern/*") { return $true }
        } else {
            foreach ($segment in $segments) {
                if ($segment -like $pattern) { return $true }
            }
        }
    }
    return $false
}

$selected = [System.Collections.Generic.List[object]]::new()
$excluded = [System.Collections.Generic.List[string]]::new()

function Add-PdxTree {
    param([Parameter(Mandatory)][string]$Path)
    $rel = [System.IO.Path]::GetRelativePath($repoRoot, $Path).Replace('\', '/')
    if (Test-PdxExcluded -RelativePath $rel) {
        $script:excluded.Add($rel)
        return
    }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer) {
        foreach ($child in Get-ChildItem -LiteralPath $Path -Force) {
            Add-PdxTree -Path $child.FullName
        }
    } else {
        $script:selected.Add($item)
    }
}

foreach ($entry in $Include) {
    $path = Join-Path $repoRoot $entry
    if (Test-Path -LiteralPath $path) {
        Add-PdxTree -Path $path
    } else {
        Write-Warning "Include path missing: $entry"
    }
}

$seen = @{}
$uniqueFiles = @(foreach ($file in $selected) {
    if (-not $seen.ContainsKey($file.FullName)) {
        $seen[$file.FullName] = $true
        $file
    }
})
if ($uniqueFiles.Count -eq 0) { throw 'Nothing to back up.' }

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$dest = Join-Path $OutRoot "$Label-$stamp"
if (Test-Path -LiteralPath $dest) { throw "Backup destination already exists: $dest" }
$tree = Join-Path $dest 'tree'
New-Item -ItemType Directory -Path $tree -Force | Out-Null

$rows = [System.Collections.Generic.List[string]]::new()
foreach ($file in $uniqueFiles) {
    $rel = [System.IO.Path]::GetRelativePath($repoRoot, $file.FullName).Replace('\', '/')
    $target = Join-PdxRelativePath -Root $tree -RelativePath $rel
    $parent = Split-Path -Parent $target
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $sourceHash = Get-PdxSha256OfFile -Path $file.FullName
    [System.IO.File]::Copy($file.FullName, $target, $false)
    $copiedHash = Get-PdxSha256OfFile -Path $target
    if ($sourceHash -ne $copiedHash) {
        throw "Copy verification failed (source changed during copy?): $rel"
    }
    $rows.Add(('{0}  {1}  {2}' -f $copiedHash, $file.Length, $rel))
}

$manifestPath = Join-Path $tree 'MANIFEST.sha256'
[System.IO.File]::WriteAllLines($manifestPath, $rows.ToArray(), $script:Utf8NoBom)
$manifestHash = Get-PdxSha256OfFile -Path $manifestPath
[System.IO.File]::WriteAllText(
    (Join-Path $tree 'MANIFEST.sha256.sha256'),
    $manifestHash + "  MANIFEST.sha256`n",
    $script:Utf8NoBom)

$totalBytes = ($uniqueFiles | Measure-Object -Property Length -Sum).Sum
$lines = [System.Collections.Generic.List[string]]::new()
$lines.Add('PDXNEXT LOCAL PROJECT BACKUP')
$lines.Add("Created: $((Get-Date).ToString('o'))")
$lines.Add("Reason: $Reason")
$lines.Add("HEAD: $HeadCommit")
$lines.Add("Repository: $repoRoot")
$lines.Add("Include: $($Include -join ', ')")
$lines.Add("Exclude: $($ExcludePattern -join ', ')")
$lines.Add("Files: $($uniqueFiles.Count)")
$lines.Add("Bytes: $totalBytes")
$lines.Add("Manifest SHA256: $manifestHash")
$lines.Add('Excluded paths matched during the walk:')
foreach ($entry in ($excluded | Sort-Object -Unique)) { $lines.Add("  EXCLUDED $entry") }
$lines.Add('Restore one file: scripts\Restore-FileFromSnapshot.ps1 -SnapshotDir <this>\tree -RelativePath <path>')
[System.IO.File]::WriteAllLines((Join-Path $dest 'BACKUP-INFO.txt'), $lines.ToArray(), $script:Utf8NoBom)

Write-Host "Project backup created: $dest"
Write-Host ("Files: {0}  Bytes: {1}" -f $uniqueFiles.Count, $totalBytes)
Write-Host "Manifest SHA256: $manifestHash"
