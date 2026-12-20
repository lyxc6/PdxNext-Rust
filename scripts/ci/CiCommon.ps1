#requires -Version 7.0
# Shared helpers for the GitHub Actions packaging scripts.

Set-StrictMode -Version Latest

function Get-CiRepoRoot {
    param([string]$Hint = '')
    if ($Hint) { return [IO.Path]::GetFullPath($Hint) }
    return [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
}

function Assert-CiTrue {
    param([bool]$Value, [string]$Message)
    if (-not $Value) { throw $Message }
}

function Get-CiSha256 {
    param([Parameter(Mandatory)][string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-CiFileLength {
    param([Parameter(Mandatory)][string]$Path)
    return [int64](Get-Item -LiteralPath $Path).Length
}

function Test-CiPeImage {
    param([Parameter(Mandatory)][string]$Path)
    $stream = [IO.File]::OpenRead($Path)
    try {
        if ($stream.Length -lt 2) { return $false }
        $head = [byte[]]::new(2)
        $read = $stream.Read($head, 0, 2)
        return ($read -eq 2 -and $head[0] -eq 0x4D -and $head[1] -eq 0x5A)
    } finally {
        $stream.Dispose()
    }
}

function Test-CiZipHeader {
    param([Parameter(Mandatory)][string]$Path)
    $stream = [IO.File]::OpenRead($Path)
    try {
        if ($stream.Length -lt 4) { return $false }
        $head = [byte[]]::new(4)
        $read = $stream.Read($head, 0, 4)
        return ($read -eq 4 -and $head[0] -eq 0x50 -and $head[1] -eq 0x4B -and $head[2] -eq 0x03 -and $head[3] -eq 0x04)
    } finally {
        $stream.Dispose()
    }
}

function Write-CiUtf8 {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Text
    )
    $parent = Split-Path -Parent $Path
    if ($parent) { [IO.Directory]::CreateDirectory($parent) | Out-Null }
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}

function Get-CiCargoVersion {
    param([Parameter(Mandatory)][string]$CargoToml)
    Assert-CiTrue (Test-Path -LiteralPath $CargoToml -PathType Leaf) "Cargo.toml not found: $CargoToml"
    $inPackage = $false
    foreach ($line in [IO.File]::ReadAllLines($CargoToml)) {
        $trimmed = $line.Trim()
        if ($trimmed.StartsWith('[')) {
            $inPackage = ($trimmed -eq '[package]')
            continue
        }
        if (-not $inPackage -or -not $trimmed.StartsWith('version')) { continue }
        $rest = $trimmed.Substring('version'.Length).TrimStart()
        if (-not $rest.StartsWith('=')) { continue }
        $value = $rest.Substring(1).Trim().Trim('"')
        if ($value) { return $value }
    }
    throw "Cargo.toml [package] version not found: $CargoToml"
}

function Get-CiFileLines {
    param([Parameter(Mandatory)][string]$Path)
    return @([IO.File]::ReadAllLines($Path))
}
