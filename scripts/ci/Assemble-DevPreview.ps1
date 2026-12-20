#requires -Version 7.0
<#
.SYNOPSIS
    Assembles and validates the portable dev-preview folder used by the
    Dev Preview workflow (and runnable locally against any built binaries).
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [string]$OutRoot = '',
    [string]$Stamp = '',
    [string]$Ref = '',
    [string]$Commit = '',
    [string]$TargetDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'CiCommon.ps1')

$root = Get-CiRepoRoot $RepoRoot
if (-not $Stamp) { $Stamp = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss') }
if (-not $TargetDir) { $TargetDir = Join-Path $root 'target' }
$release = Join-Path $TargetDir 'release'
if (-not $OutRoot) { $OutRoot = Join-Path $root 'dist\dev-preview' }
$outRoot = [IO.Path]::GetFullPath($OutRoot)
$name = "PdxNext-$Stamp"
$out = Join-Path $outRoot $name

Assert-CiTrue (-not (Test-Path -LiteralPath $out)) "Preview folder already exists: $out"

$appExe = Join-Path $release 'pdxnext-rust.exe'
$mcpExe = Join-Path $release 'pdxnext-mcp.exe'
$assets = Join-Path $root 'src\assets'
$readme = Join-Path $root 'README.md'
$icon = Join-Path $assets 'pdxnext.ico'
$logo = Join-Path $assets 'pdxnext.png'
foreach ($required in @($appExe, $mcpExe, $readme, $icon, $logo)) {
    Assert-CiTrue (Test-Path -LiteralPath $required -PathType Leaf) "Missing preview input: $required"
}
Assert-CiTrue (Test-CiPeImage $appExe) "Not a PE image: $appExe"
Assert-CiTrue (Test-CiPeImage $mcpExe) "Not a PE image: $mcpExe"

$version = Get-CiCargoVersion (Join-Path $root 'Cargo.toml')

[IO.Directory]::CreateDirectory($out) | Out-Null
Copy-Item -LiteralPath $appExe -Destination (Join-Path $out 'pdxnext-rust.exe')
Copy-Item -LiteralPath $mcpExe -Destination (Join-Path $out 'pdxnext-mcp.exe')
Copy-Item -LiteralPath $readme -Destination (Join-Path $out 'README.md')
Copy-Item -LiteralPath $icon -Destination (Join-Path $out 'pdxnext.ico')
Copy-Item -LiteralPath $logo -Destination (Join-Path $out 'pdxnext.png')

$appHash = Get-CiSha256 (Join-Path $out 'pdxnext-rust.exe')
$mcpHash = Get-CiSha256 (Join-Path $out 'pdxnext-mcp.exe')
$readmeHash = Get-CiSha256 (Join-Path $out 'README.md')
$iconHash = Get-CiSha256 (Join-Path $out 'pdxnext.ico')
$logoHash = Get-CiSha256 (Join-Path $out 'pdxnext.png')

$sums = @(
    "$appHash  pdxnext-rust.exe"
    "$mcpHash  pdxnext-mcp.exe"
    "$readmeHash  README.md"
    "$iconHash  pdxnext.ico"
    "$logoHash  pdxnext.png"
)
Write-CiUtf8 (Join-Path $out 'SHA256SUMS.txt') (($sums -join "`n") + "`n")

$info = @(
    "product=pdxnext-rust"
    "version=$version"
    "stamp=$Stamp"
    "ref=$Ref"
    "commit=$Commit"
    "app_sha256=$appHash"
    "mcp_sha256=$mcpHash"
)
Write-CiUtf8 (Join-Path $out 'BUILD-INFO.txt') (($info -join "`n") + "`n")

# Self-check: the preview must contain a sibling MCP helper (the product looks
# for pdxnext-mcp.exe next to the running executable) and hashes that verify.
$expected = @('pdxnext-rust.exe', 'pdxnext-mcp.exe', 'README.md', 'pdxnext.ico', 'pdxnext.png', 'SHA256SUMS.txt', 'BUILD-INFO.txt')
foreach ($file in $expected) {
    Assert-CiTrue (Test-Path -LiteralPath (Join-Path $out $file) -PathType Leaf) "Preview is missing $file"
}
foreach ($line in (Get-CiFileLines (Join-Path $out 'SHA256SUMS.txt'))) {
    if (-not $line.Trim()) { continue }
    $hash, $file = $line -split '  ', 2
    $actual = Get-CiSha256 (Join-Path $out $file)
    Assert-CiTrue ($actual -eq $hash) "Checksum mismatch for $file in preview"
}
Assert-CiTrue (Test-CiPeImage (Join-Path $out 'pdxnext-mcp.exe')) 'Preview MCP helper is not a PE image'

Write-Host "PREVIEW_DIR=$out"
Write-Host "preview_app_sha256=$appHash"
Write-Host "preview_mcp_sha256=$mcpHash"
if ($env:GITHUB_OUTPUT) {
    "preview_dir=$out" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "preview_name=$name" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "preview_app_sha256=$appHash" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
    "preview_mcp_sha256=$mcpHash" | Out-File -Append -Encoding utf8 $env:GITHUB_OUTPUT
}
