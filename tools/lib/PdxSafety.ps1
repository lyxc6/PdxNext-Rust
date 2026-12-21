#requires -Version 7.0
# Shared helpers for PdxNext source-safety tooling.
# Strict UTF-8 validation, hashing, manifest parsing and guarded writes.
# This file never writes to src/ on its own.

Set-StrictMode -Version Latest

$script:Utf8Strict = [System.Text.UTF8Encoding]::new($false, $true)
$script:Utf8NoBom  = [System.Text.UTF8Encoding]::new($false, $false)
$script:PdxManifestPattern = '^(?<hash>[0-9A-Fa-f]{64})\s+(?<size>\d+)\s+(?<path>.+)$'

function Get-PdxSha256OfBytes {
    param([Parameter(Mandatory)][AllowEmptyCollection()][byte[]]$Bytes)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return [System.Convert]::ToHexString($sha.ComputeHash($Bytes))
    } finally {
        $sha.Dispose()
    }
}

function Get-PdxSha256OfFile {
    param([Parameter(Mandatory)][string]$Path)
    return Get-PdxSha256OfBytes -Bytes ([System.IO.File]::ReadAllBytes($Path))
}

function Test-PdxStrictUtf8 {
    param(
        [Parameter(Mandatory)][AllowEmptyCollection()][byte[]]$Bytes,
        [switch]$AllowBom
    )
    $result = [pscustomobject]@{
        Ok             = $true
        Reason         = ''
        HasBom         = $false
        Length         = $Bytes.Length
        Text           = $null
        NonAscii       = 0
        Cjk            = 0
        CurlyQuotes    = 0
        StraightQuotes = 0
    }

    $offset = 0
    if ($Bytes.Length -ge 3 -and $Bytes[0] -eq 0xEF -and $Bytes[1] -eq 0xBB -and $Bytes[2] -eq 0xBF) {
        $result.HasBom = $true
        if (-not $AllowBom) {
            $result.Ok = $false
            $result.Reason = 'UTF-8 BOM present (pass -AllowBom to accept)'
            return $result
        }
        $offset = 3
    } elseif ($Bytes.Length -ge 2 -and
              (($Bytes[0] -eq 0xFF -and $Bytes[1] -eq 0xFE) -or
               ($Bytes[0] -eq 0xFE -and $Bytes[1] -eq 0xFF))) {
        $result.Ok = $false
        $result.Reason = 'UTF-16/UTF-32 byte order mark detected; not UTF-8'
        return $result
    }

    if ([Array]::IndexOf($Bytes, [byte]0) -ge 0) {
        $result.Ok = $false
        $result.Reason = 'NUL byte detected (binary or UTF-16 content)'
        return $result
    }

    try {
        $text = $script:Utf8Strict.GetString($Bytes, $offset, $Bytes.Length - $offset)
    } catch {
        $result.Ok = $false
        $result.Reason = "Invalid UTF-8 sequence: $($_.Exception.Message)"
        return $result
    }

    $roundTrip = $script:Utf8Strict.GetBytes($text)
    if ($roundTrip.Length -ne ($Bytes.Length - $offset)) {
        $result.Ok = $false
        $result.Reason = 'UTF-8 round-trip length mismatch'
        return $result
    }
    for ($i = 0; $i -lt $roundTrip.Length; $i++) {
        if ($roundTrip[$i] -ne $Bytes[$offset + $i]) {
            $result.Ok = $false
            $result.Reason = "UTF-8 round-trip byte mismatch at offset $i"
            return $result
        }
    }

    if ($text.IndexOf([char]0xFFFD) -ge 0) {
        $result.Ok = $false
        $result.Reason = 'Contains U+FFFD replacement character (sign of a previous lossy decode)'
        return $result
    }

    $result.Text           = $text
    $result.NonAscii       = ([regex]::Matches($text, '[^\x00-\x7F]')).Count
    $result.Cjk            = ([regex]::Matches($text, '[\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF]')).Count
    $result.CurlyQuotes    = ([regex]::Matches($text, '[\u2018\u2019\u201C\u201D]')).Count
    $result.StraightQuotes = ([regex]::Matches($text, '["'']')).Count
    return $result
}

function Read-PdxManifest {
    param([Parameter(Mandatory)][string]$Path)
    $entries = [System.Collections.Generic.List[object]]::new()
    $lineNo = 0
    foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
        $lineNo++
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $match = [regex]::Match($line, $script:PdxManifestPattern)
        if (-not $match.Success) { throw "Malformed manifest line ${lineNo}: $line" }
        $entries.Add([pscustomobject]@{
            Hash         = $match.Groups['hash'].Value.ToUpperInvariant()
            Size         = [int64]$match.Groups['size'].Value
            RelativePath = $match.Groups['path'].Value
        })
    }
    return $entries.ToArray()
}

function Join-PdxRelativePath {
    param(
        [Parameter(Mandatory)][string]$Root,
        [Parameter(Mandatory)][string]$RelativePath
    )
    $path = $Root
    foreach ($part in ($RelativePath -split '/')) {
        if ($part) { $path = Join-Path $path $part }
    }
    return $path
}

function Write-PdxFileAtomic {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][AllowEmptyCollection()][byte[]]$Bytes
    )
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir)) { throw "Directory does not exist: $dir" }
    $tmp = Join-Path $dir ('.pdxnext-tmp-' + [guid]::NewGuid().ToString('N'))
    try {
        [System.IO.File]::WriteAllBytes($tmp, $Bytes)
        if (Test-Path -LiteralPath $Path) {
            [System.IO.File]::Move($tmp, $Path, $true)
        } else {
            [System.IO.File]::Move($tmp, $Path)
        }
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}

function Backup-PdxFile {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$BackupDir,
        [string]$Tag = 'backup'
    )
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    if (-not (Test-Path -LiteralPath $BackupDir)) {
        New-Item -ItemType Directory -Path $BackupDir -Force | Out-Null
    }
    $hash = Get-PdxSha256OfFile -Path $Path
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $name = "$stamp-$Tag-" + (Split-Path -Leaf $Path) + '-' + $hash.Substring(0, 8) + '.bak'
    $dest = Join-Path $BackupDir $name
    [System.IO.File]::Copy($Path, $dest, $false)
    if ((Get-PdxSha256OfFile -Path $dest) -ne $hash) {
        throw "Backup verification failed for $Path"
    }
    return $dest
}
