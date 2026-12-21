param(
    [string]$Version = '0.1.0',
    [switch]$SkipAppBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repo = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$appExe = Join-Path $repo 'target\release\pdxnext-rust.exe'
if (-not $SkipAppBuild) {
    Push-Location $repo
    try {
        & cargo build --release --locked --offline --bin pdxnext-rust
        if ($LASTEXITCODE -ne 0) { throw "App release build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}
if (-not (Test-Path -LiteralPath $appExe -PathType Leaf)) {
    throw "Release executable missing: $appExe"
}

$payloadDir = Join-Path $repo 'installer\payload'
New-Item -ItemType Directory -Force -Path $payloadDir | Out-Null
Copy-Item -LiteralPath $appExe -Destination (Join-Path $payloadDir 'pdxnext-rust.exe') -Force

Push-Location (Join-Path $repo 'installer')
try {
    & cargo build --release --offline
    if ($LASTEXITCODE -ne 0) { throw "Installer build failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

$distDir = Join-Path $repo 'dist\installer'
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
$setupExe = Join-Path $distDir "PdxNext-Setup-$Version.exe"
Copy-Item -LiteralPath (Join-Path $repo 'installer\target\release\PdxNext-Setup.exe') -Destination $setupExe -Force
$hash = (Get-FileHash -LiteralPath $setupExe -Algorithm SHA256).Hash.ToLowerInvariant()
$size = (Get-Item -LiteralPath $setupExe).Length
$published = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
$manifest = [ordered]@{
    schemaVersion = 1
    product = 'pdxnext-rust'
    version = $Version
    channel = 'stable'
    notes = "PdxNext-Rust $Version full-feature rewrite"
    releaseNotes = "PdxNext-Rust $Version full-feature rewrite"
    url = "https://github.com/lyxc6/pdxnext/releases/download/v$Version/PdxNext-Setup-$Version.exe"
    setupUrl = "https://github.com/lyxc6/pdxnext/releases/download/v$Version/PdxNext-Setup-$Version.exe"
    sha256 = $hash
    size = $size
    releaseNotesUrl = "https://github.com/lyxc6/pdxnext/releases/tag/v$Version"
    publishedUtc = $published
}
[System.IO.File]::WriteAllText(
    (Join-Path $distDir 'update.json'),
    (($manifest | ConvertTo-Json -Depth 5) + "`n"),
    [System.Text.UTF8Encoding]::new($false)
)

[pscustomobject]@{
    SetupExe = $setupExe
    Size = $size
    Sha256 = $hash
    UpdateManifest = (Join-Path $distDir 'update.json')
} | Format-List
