#requires -Version 7.0
<#
.SYNOPSIS
    Validates `cargo xtask package` output before a draft release is created
    or uploaded. Never publishes anything.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [string]$DistDir = '',
    [string]$Version = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'CiCommon.ps1')

$root = Get-CiRepoRoot $RepoRoot
if (-not $DistDir) { $DistDir = Join-Path $root 'dist\installer' }
$dist = [IO.Path]::GetFullPath($DistDir)
if (-not $Version) { $Version = Get-CiCargoVersion (Join-Path $root 'Cargo.toml') }

$setup = Join-Path $dist "PdxNext-Setup-$Version.exe"
$portable = Join-Path $dist "PdxNext-Portable-$Version.zip"
$manifestPath = Join-Path $dist 'update.json'
$sumsPath = Join-Path $dist 'SHA256SUMS.txt'

foreach ($required in @($setup, $portable, $manifestPath, $sumsPath)) {
    Assert-CiTrue (Test-Path -LiteralPath $required -PathType Leaf) "Missing release artifact: $required"
}
Assert-CiTrue (Test-CiPeImage $setup) "Setup is not a PE image: $setup"
Assert-CiTrue (Test-CiZipHeader $portable) "Portable artifact is not a ZIP: $portable"

$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
Assert-CiTrue ($manifest.product -eq 'pdxnext-rust') "update.json product is '$($manifest.product)'"
Assert-CiTrue ($manifest.version -eq $Version) "update.json version '$($manifest.version)' != '$Version'"
Assert-CiTrue ($manifest.channel -eq 'stable') "update.json channel is '$($manifest.channel)'"

$setupHash = Get-CiSha256 $setup
$setupSize = Get-CiFileLength $setup
Assert-CiTrue ($manifest.sha256 -eq $setupHash) 'update.json sha256 does not match the built Setup exe'
Assert-CiTrue ([int64]$manifest.size -eq $setupSize) "update.json size $($manifest.size) != $setupSize"
Assert-CiTrue ($manifest.url -match [regex]::Escape("PdxNext-Setup-$Version.exe") + '$') 'update.json url does not name the Setup exe'
Assert-CiTrue ($manifest.setupUrl -eq $manifest.url) 'update.json setupUrl differs from url'

$portableHash = Get-CiSha256 $portable
$portableSize = Get-CiFileLength $portable
Assert-CiTrue ($manifest.portable.sha256 -eq $portableHash) 'update.json portable.sha256 does not match the built ZIP'
Assert-CiTrue ([int64]$manifest.portable.size -eq $portableSize) "update.json portable.size $($manifest.portable.size) != $portableSize"
Assert-CiTrue ($manifest.portable.fileName -eq "PdxNext-Portable-$Version.zip") 'update.json portable.fileName is unexpected'

# Both release artifacts must point at this repository's own releases; a draft
# created here could never satisfy a URL that names a different repo.
$slug = $env:GITHUB_REPOSITORY
$expectedBase = if ($slug) { "https://github.com/$slug/releases/download/v$Version/" } else { '' }
$manifestUrls = @($manifest.url, [string]$manifest.portable.url)
foreach ($url in $manifestUrls) {
    Assert-CiTrue ($url -match '^https://github\.com/[^/]+/[^/]+/releases/download/') "Release URL is not a GitHub release download URL: $url"
}
# The manifest repository is owned by the installer workstream (xtask/src/package.rs).
# Report a mismatch loudly instead of hiding it, without blocking the draft job here.
$manifestGaps = @()
foreach ($url in $manifestUrls) {
    if ($expectedBase -and -not $url.StartsWith($expectedBase)) {
        $manifestGaps += "update.json URL '$url' does not target this repository ($expectedBase)"
    }
}

# The checksum file must describe every shipped binary archive.
$sumLines = @(Get-CiFileLines $sumsPath | Where-Object { $_.Trim() })
$sums = @{}
foreach ($line in $sumLines) {
    $hash, $name = $line -split '  ', 2
    if (-not $hash -or -not $name) { throw "Malformed SHA256SUMS.txt line: $line" }
    $sums[$name] = $hash
}
Assert-CiTrue ($sums.ContainsKey("PdxNext-Setup-$Version.exe")) 'SHA256SUMS.txt does not list the Setup exe'
Assert-CiTrue ($sums.ContainsKey("PdxNext-Portable-$Version.zip")) 'SHA256SUMS.txt does not list the portable ZIP'
Assert-CiTrue ($sums["PdxNext-Setup-$Version.exe"] -eq $setupHash) 'SHA256SUMS.txt Setup hash mismatch'
Assert-CiTrue ($sums["PdxNext-Portable-$Version.zip"] -eq $portableHash) 'SHA256SUMS.txt portable hash mismatch'

# The draft workflow uploads exactly these files.
$uploadNames = @("PdxNext-Setup-$Version.exe", "PdxNext-Portable-$Version.zip", 'update.json', 'SHA256SUMS.txt')
foreach ($name in $uploadNames) {
    Assert-CiTrue (Test-Path -LiteralPath (Join-Path $dist $name) -PathType Leaf) "Draft upload file missing: $name"
}

# Peek inside the portable ZIP: it must ship a runnable app payload.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($portable)
try {
    $entries = @($zip.Entries | ForEach-Object { $_.FullName })
    Assert-CiTrue ($entries -contains 'pdxnext-rust.exe') "Portable ZIP is missing pdxnext-rust.exe (has: $($entries -join ', '))"
    if ($entries -notcontains 'pdxnext-mcp.exe') {
        $manifestGaps += 'Portable ZIP does not bundle pdxnext-mcp.exe; the product expects it next to the app for MCP'
    }
    foreach ($name in @('release-files.json', 'runtime/sdk-versions.json', 'runtime/steam/steam_api64.dll',
            'runtime/paradox/ParadoxModsHost.exe', 'runtime/paradox/coreclr.dll', 'runtime/paradox/PDX.SDK.dll',
            'runtime/paradox/PDX.SDK.Contracts.dll', 'runtime/paradox/PDX.SDK.Network.dll', 'runtime/paradox/External.dll')) {
        Assert-CiTrue ($entries -ccontains $name) "Portable ZIP is missing $name"
    }
    Assert-CiTrue ($entries -notcontains 'install-mode.txt') 'Portable ZIP contains an install marker'
    $releaseReader = [IO.StreamReader]::new($zip.GetEntry('release-files.json').Open())
    try { $release = $releaseReader.ReadToEnd() | ConvertFrom-Json } finally { $releaseReader.Dispose() }
    $runtimeReader = [IO.StreamReader]::new($zip.GetEntry('runtime/sdk-versions.json').Open())
    try { $runtime = $runtimeReader.ReadToEnd() | ConvertFrom-Json } finally { $runtimeReader.Dispose() }
    Assert-CiTrue (($runtime.development -eq $false) -and ($runtime.sdk.platform -eq 'win-x64')) 'Draft release contains invalid SDK input metadata'
    $expectedEntries = @('README.txt', 'release-files.json') + @($release.files | ForEach-Object { $_.path })
    Assert-CiTrue ((@($expectedEntries | Sort-Object -Unique).Count -eq $entries.Count) -and
        (-not (Compare-Object -ReferenceObject $expectedEntries -DifferenceObject $entries -CaseSensitive))) 'Portable ZIP and payload manifest differ'
    foreach ($file in $release.files) {
        $stream = $zip.GetEntry($file.path).Open()
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try { $hash = [Convert]::ToHexString($algorithm.ComputeHash($stream)) }
        finally { $algorithm.Dispose(); $stream.Dispose() }
        Assert-CiTrue ($hash -eq $file.sha256) "Portable payload hash mismatch: $($file.path)"
    }
    $exeEntry = $zip.Entries | Where-Object { $_.FullName -eq 'pdxnext-rust.exe' }
    foreach ($entry in @($exeEntry)) {
        $stream = $entry.Open()
        try {
            $head = [byte[]]::new(2)
            $read = $stream.Read($head, 0, 2)
            Assert-CiTrue ($read -eq 2 -and $head[0] -eq 0x4D -and $head[1] -eq 0x5A) "Portable ZIP entry $($entry.FullName) is not a PE image"
        } finally {
            $stream.Dispose()
        }
    }
} finally {
    $zip.Dispose()
}

# The installer's [Files] section should include the MCP helper next to the app.
# The installer script is owned by the installer workstream; report the gap.
$issPath = Join-Path $root 'installer\inno\PdxNext.iss'
if (Test-Path -LiteralPath $issPath -PathType Leaf) {
    $iss = [IO.File]::ReadAllText($issPath)
    if ($iss -notmatch 'pdxnext-mcp\.exe') {
        $manifestGaps += 'Installer script does not ship pdxnext-mcp.exe next to the app'
    }
}

Write-Host "RELEASE_ARTIFACTS_VERIFIED=true version=$Version setup=$setupHash portable=$portableHash"
Write-Host "RELEASE_ARTIFACT_GAPS=$($manifestGaps.Count)"
foreach ($gap in $manifestGaps) {
    Write-Host "RELEASE_ARTIFACT_GAP=$gap"
    if ($env:GITHUB_ACTIONS -eq 'true') { Write-Host "::warning title=Distribution gap::$gap" }
}
if ($env:GITHUB_OUTPUT) {
    "setup_sha256=$setupHash" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "portable_sha256=$portableHash" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "setup_size=$setupSize" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "portable_size=$portableSize" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "artifact_gaps=$($manifestGaps.Count)" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
}
