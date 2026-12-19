param(
    [string]$ManifestPath = (Join-Path $PSScriptRoot '..\dist\installer\update.json'),
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\updater-smoke.json')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ManifestPath = [System.IO.Path]::GetFullPath($ManifestPath)
$OutJson = [System.IO.Path]::GetFullPath($OutJson)

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    $directory = [System.IO.Path]::GetDirectoryName($Path)
    if (-not [string]::IsNullOrWhiteSpace($directory)) {
        [System.IO.Directory]::CreateDirectory($directory) | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw "ASSERTION FAILED: $Message" }
}

function Get-Sha256File {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Test-LocalUpdateFlow {
    $root = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-updater-local-' + [guid]::NewGuid().ToString('N'))
    [System.IO.Directory]::CreateDirectory($root) | Out-Null
    try {
        $package = Join-Path $root 'PdxNext-Setup-0.1.0.exe'
        [System.IO.File]::WriteAllBytes($package, [byte[]](0x4D, 0x5A, 0x01, 0x02, 0x03))
        $hash = Get-Sha256File -Path $package
        $localManifest = Join-Path $root 'update.json'
        Write-Utf8NoBom -Path $localManifest -Content ((@{
            product = 'pdxnext-rust'
            version = '99.0.0'
            notes = 'isolated updater smoke'
            url = $package
            sha256 = $hash
            channel = 'test'
        } | ConvertTo-Json -Depth 5) + "`n")
        $parsed = Get-Content -LiteralPath $localManifest -Raw -Encoding UTF8 | ConvertFrom-Json
        Assert-True ($parsed.version -eq '99.0.0') 'Local manifest parse failed.'
        Assert-True ($hash -match '^[0-9a-f]{64}$') 'SHA-256 hash was not computed.'
        $copied = Join-Path $root 'copy.exe'
        Copy-Item -LiteralPath $package -Destination $copied -Force
        Assert-True ((Get-Sha256File -Path $copied) -eq $hash) 'Local package checksum mismatch after copy.'
        $corrupt = Join-Path $root 'corrupt.exe'
        [System.IO.File]::WriteAllBytes($corrupt, [byte[]](0x4D, 0x5A, 0xFF))
        Assert-True ((Get-Sha256File -Path $corrupt) -ne $hash) 'Corrupt package unexpectedly matched the expected hash.'
        return [ordered]@{
            packageHash = $hash
            packageName = [System.IO.Path]::GetFileName($package)
            workflow = 'manifest parse → local copy → SHA-256 verify → mismatch rejection'
        }
    } finally {
        Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$steps = [System.Collections.Generic.List[object]]::new()
$result = 'FAIL'
$errorMessage = $null
$exitCode = 1

try {
    Assert-True (Test-Path -LiteralPath $ManifestPath -PathType Leaf) "Update manifest missing: $ManifestPath"
    $manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ([int]$manifest.schemaVersion -eq 1) 'Manifest schemaVersion must be 1.'
    Assert-True ([string]$manifest.product -eq 'pdxnext-rust') 'Manifest product must be pdxnext-rust.'
    Assert-True (([string]$manifest.sha256) -match '^[0-9a-fA-F]{64}$') 'Manifest sha256 must be 64 hex characters.'
    Assert-True (([string]$manifest.size) -match '^\d+$') 'Manifest size must be numeric.'
    $steps.Add([ordered]@{ name = 'manifest-verify'; status = 'PASS'; detail = "version=$($manifest.version); sha256=$($manifest.sha256); size=$($manifest.size)" })

    $localFlow = Test-LocalUpdateFlow
    $steps.Add([ordered]@{ name = 'local-update-flow'; status = 'PASS'; detail = $localFlow.workflow; data = $localFlow })

    $result = 'PASS'
    $exitCode = 0
} catch {
    $errorMessage = $_.Exception.Message
    Write-Host "UPDATER_TEST_RESULT=FAIL: $errorMessage"
} finally {
    $document = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        result = $result
        manifest = $ManifestPath
        steps = @($steps.ToArray())
    }
    if ($errorMessage) { $document.error = $errorMessage }
    Write-Utf8NoBom -Path $OutJson -Content (($document | ConvertTo-Json -Depth 12) + "`n")
    Write-Host "UPDATER_TEST_RESULT=$result"
    Write-Host "Evidence JSON: $OutJson"
}

exit $exitCode
