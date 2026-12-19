#requires -Version 7.0
<#
.SYNOPSIS
    Strictly validates text files as UTF-8 (no lossy decoding).
.DESCRIPTION
    Fails on invalid byte sequences, UTF-8/UTF-16 BOMs, NUL bytes and U+FFFD
    replacement characters. Reports Chinese characters and straight/curly
    quotes so damage to those is visible. Directories are filtered by -Include;
    an explicitly named file is always checked.
.EXAMPLE
    scripts\Test-StrictUtf8.ps1 -Path src -Detailed
#>
[CmdletBinding()]
param(
    [string[]]$Path = @('src'),
    [string[]]$Include = @('*.rs', '*.toml', '*.md', '*.json', '*.ps1', '*.txt', '*.lock', '*.yml', '*.yaml', '*.xml', '*.csv', '*.mod', '.gitignore'),
    [switch]$AllowBom,
    [switch]$AllowReplacementChar,
    [switch]$Detailed
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
$files = [System.Collections.Generic.List[object]]::new()
foreach ($item in $Path) {
    $resolved = $item
    if (-not [System.IO.Path]::IsPathRooted($resolved)) { $resolved = Join-Path $repoRoot $resolved }
    if (Test-Path -LiteralPath $resolved -PathType Container) {
        foreach ($file in Get-ChildItem -LiteralPath $resolved -Recurse -File) {
            $name = $file.Name
            $matched = $false
            foreach ($pattern in $Include) {
                if ($name -like $pattern) { $matched = $true; break }
            }
            if ($matched) { $files.Add($file) }
        }
    } elseif (Test-Path -LiteralPath $resolved -PathType Leaf) {
        $files.Add((Get-Item -LiteralPath $resolved))
    } else {
        throw "Path not found: $resolved"
    }
}

$unique = @($files | Sort-Object FullName -Unique)
$ok = 0
$bad = 0
foreach ($file in $unique) {
    $bytes = [System.IO.File]::ReadAllBytes($file.FullName)
    $result = Test-PdxStrictUtf8 -Bytes $bytes -AllowBom:$AllowBom
    if (-not $result.Ok -and $AllowReplacementChar -and $result.Reason -like '*U+FFFD*') {
        $result.Ok = $true
        $result.Reason = ''
    }
    if ($result.Ok) {
        $ok++
        if ($Detailed) {
            Write-Host ("OK   {0}  cjk={1} quotes={2}/{3} bom={4}" -f `
                $file.FullName, $result.Cjk, $result.StraightQuotes, $result.CurlyQuotes, $result.HasBom)
        }
    } else {
        $bad++
        Write-Host ("FAIL {0}: {1}" -f $file.FullName, $result.Reason)
    }
}

Write-Host ("Strict UTF-8 check: {0} ok, {1} failed, {2} file(s)." -f $ok, $bad, $unique.Count)
if ($bad -gt 0) { throw "Strict UTF-8 validation failed for $bad file(s)." }
