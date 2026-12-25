#requires -Version 7.0
<#
.SYNOPSIS
    Regression tests for the CI and distribution workflows and their helper
    scripts. Pure PowerShell: never runs cargo, never publishes, never talks to
    GitHub. Run locally or from the Dev Preview workflow.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [switch]$KeepFixtures
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'CiCommon.ps1')

$root = Get-CiRepoRoot $RepoRoot
$workflows = Join-Path $root '.github\workflows'
$script:passed = 0
$script:failed = 0
$script:failures = [System.Collections.Generic.List[string]]::new()

function Invoke-Case {
    param([string]$Name, [scriptblock]$Body)
    try {
        & $Body
        $script:passed++
        Write-Host "PASS $Name"
    } catch {
        $script:failed++
        $script:failures.Add("$Name :: $($_.Exception.Message)")
        Write-Host "FAIL $Name :: $($_.Exception.Message)"
    }
}

function Get-Text {
    param([string]$Relative)
    $path = Join-Path $root $Relative
    Assert-CiTrue (Test-Path -LiteralPath $path -PathType Leaf) "Missing file: $Relative"
    return ([IO.File]::ReadAllText($path) -replace "\r\n", "`n")
}

function Get-Section {
    param([string]$Text, [string]$From, [string]$To)
    $start = $Text.IndexOf($From)
    if ($start -lt 0) { throw "Section start not found: $From" }
    $rest = $Text.Substring($start)
    if ($To) {
        $end = $rest.IndexOf($To, $From.Length)
        if ($end -gt 0) { return $rest.Substring(0, $end) }
    }
    return $rest
}

# ---------------------------------------------------------------------------
# Workflow contract checks
# ---------------------------------------------------------------------------

Invoke-Case 'workflows-exist-and-are-plain-utf8' {
    foreach ($name in @('ci.yml', 'dev-preview.yml', 'release-draft.yml')) {
        $path = Join-Path $workflows $name
        Assert-CiTrue (Test-Path -LiteralPath $path -PathType Leaf) "Missing workflow: $name"
        $bytes = [IO.File]::ReadAllBytes($path)
        Assert-CiTrue (-not ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF)) "$name has a UTF-8 BOM"
        try { [void][Text.UTF8Encoding]::new($false, $true).GetString($bytes) } catch { throw "$name is not strict UTF-8" }
    }
}

Invoke-Case 'ci-triggers-main-dev-and-pull-requests' {
    $ci = Get-Text '.github\workflows\ci.yml'
    $on = Get-Section $ci "`non:`n" "`npermissions:"
    Assert-CiTrue ($on -match '(?m)^\s+pull_request:\s*$') 'ci.yml must run on pull_request'
    Assert-CiTrue ($on -match '(?m)^\s+push:\s*$') 'ci.yml must run on push'
    Assert-CiTrue ($on -match 'branches:\s*\[main,\s*dev\]') 'ci.yml push branches must be [main, dev]'
    Assert-CiTrue ($on -match '(?m)^\s+workflow_dispatch:\s*$') 'ci.yml must allow workflow_dispatch'
    Assert-CiTrue ($on -notmatch 'tags:') 'ci.yml must not run on tags'
}

Invoke-Case 'ci-is-read-only-and-locked-and-windows' {
    $ci = Get-Text '.github\workflows\ci.yml'
    Assert-CiTrue ($ci -match '(?m)^permissions:\s*\n\s+contents:\s*read\s*$') 'ci.yml permissions must be contents: read'
    Assert-CiTrue ($ci -notmatch 'contents:\s*write') 'ci.yml must never request write access'
    Assert-CiTrue ($ci -match 'runs-on:\s*windows-latest') 'ci.yml must run on windows-latest'
    foreach ($step in @('cargo check -j 2 --locked --all-targets', 'cargo test -j 2 --locked', 'cargo build -j 2 --release --locked --bins')) {
        Assert-CiTrue ($ci.Contains($step)) "ci.yml is missing step: $step"
    }
    $cargoLines = @($ci -split "`n" | Where-Object { $_ -match '\bcargo\s+(check|test|build)\b' -and $_ -notmatch '^\s*#' })
    Assert-CiTrue ($cargoLines.Count -ge 4) 'ci.yml should have the expected cargo invocations'
    foreach ($line in $cargoLines) {
        Assert-CiTrue ($line -match '(-j 2|--locked)') "ci.yml cargo line is not pinned to -j 2/--locked: $($line.Trim())"
    }
}

Invoke-Case 'dev-preview-checks-out-dev-by-default' {
    $preview = Get-Text '.github\workflows\dev-preview.yml'
    $on = Get-Section $preview "`non:`n" "`npermissions:"
    Assert-CiTrue ($on -match '(?m)^\s+workflow_dispatch:\s*$') 'dev-preview must be manually dispatchable'
    Assert-CiTrue ($on -match '(?m)^\s+schedule:\s*$') 'dev-preview keeps its schedule trigger'
    Assert-CiTrue ($on -match '(?s)ref:.*?default:\s*dev\b') 'dev-preview ref input must default to dev'
    Assert-CiTrue ($on -notmatch '(?m)^\s+push:\s*$') 'dev-preview must not run on every push'
    $checkout = Get-Section $preview '- name: Checkout selected ref' '- name: Install Rust toolchain'
    Assert-CiTrue ($checkout -match "ref:\s*\$\{\{\s*github\.event\.inputs\.ref\s*\|\|\s*'dev'\s*\}\}") 'dev-preview checkout must fall back to dev'
    Assert-CiTrue ($checkout -notmatch "ref:\s*main") 'dev-preview must never check out main implicitly'
}

Invoke-Case 'dev-preview-is-read-only-and-never-releases' {
    $preview = Get-Text '.github\workflows\dev-preview.yml'
    Assert-CiTrue ($preview -match '(?m)^permissions:\s*\n\s+contents:\s*read\s*$') 'dev-preview permissions must be contents: read'
    Assert-CiTrue ($preview -notmatch 'contents:\s*write') 'dev-preview must not request write access'
    Assert-CiTrue ($preview -notmatch 'gh\s+release') 'dev-preview must never create or modify releases'
    Assert-CiTrue ($preview -match 'cargo build -j 2 --release --locked --bins') 'dev-preview must build both release binaries'
    Assert-CiTrue ($preview -match 'Assemble-DevPreview\.ps1') 'dev-preview must assemble the preview through the checked helper'
    Assert-CiTrue ($preview -match 'upload-artifact@v4') 'dev-preview must upload the preview artifact'
    Assert-CiTrue ($preview -match 'if-no-files-found:\s*error') 'dev-preview artifact upload must fail when empty'
}

Invoke-Case 'dev-preview-ships-and-smokes-the-mcp-helper' {
    $preview = Get-Text '.github\workflows\dev-preview.yml'
    Assert-CiTrue ($preview -match 'pdxnext-mcp\.exe') 'dev-preview must ship pdxnext-mcp.exe next to the app'
    Assert-CiTrue ($preview -match '--help') 'dev-preview must smoke test the MCP helper'
    Assert-CiTrue ($preview -match 'SHA256SUMS\.txt') 'dev-preview must verify recorded checksums'
    Assert-CiTrue ($preview -notmatch 'app_sha256=') 'dev-preview must not use the old ad-hoc checksum file format'
}

Invoke-Case 'release-draft-is-only-explicitly-triggered' {
    $draft = Get-Text '.github\workflows\release-draft.yml'
    $on = Get-Section $draft "`non:`n" "`nrun-name:"
    Assert-CiTrue ($on -match '(?m)^\s+push:\s*$') 'release-draft push trigger missing'
    Assert-CiTrue ($on -match 'tags:\s*\n\s*-\s*"v\*"') 'release-draft push trigger must be limited to v* tags'
    Assert-CiTrue ($on -notmatch 'branches:') 'release-draft must not run on branch pushes'
    Assert-CiTrue ($on -match '(?m)^\s+workflow_dispatch:\s*$') 'release-draft manual trigger missing'
    Assert-CiTrue ($on -match '(?s)tag:.*?required:\s*true') 'release-draft manual tag input must be required'
    Assert-CiTrue ($on -notmatch 'schedule:') 'release-draft must not run on a schedule'
    Assert-CiTrue ($on -notmatch 'pull_request') 'release-draft must not run on pull requests'
}

Invoke-Case 'release-draft-never-publishes' {
    $draft = Get-Text '.github\workflows\release-draft.yml'
    Assert-CiTrue ($draft -match 'gh release create[^\n]*--draft') 'release-draft must create releases as drafts'
    Assert-CiTrue ($draft -notmatch '--draft=false') 'release-draft must never publish a draft'
    Assert-CiTrue ($draft -notmatch 'gh release edit') 'release-draft must never edit a release'
    Assert-CiTrue ($draft -match 'isDraft') 'release-draft must check whether a release is still a draft'
    Assert-CiTrue ($draft -match 'already published') 'release-draft must refuse to touch a published release'
    Assert-CiTrue ($draft -match 'gh release upload') 'release-draft updates an existing draft'
}

Invoke-Case 'release-draft-verifies-artifacts-before-releasing' {
    $draft = Get-Text '.github\workflows\release-draft.yml'
    $verifyIndex = $draft.IndexOf('Verify-ReleaseArtifacts.ps1')
    Assert-CiTrue ($verifyIndex -gt 0) 'release-draft must verify artifacts with Verify-ReleaseArtifacts.ps1'
    $createIndex = $draft.IndexOf('gh release create')
    $uploadIndex = $draft.IndexOf('gh release upload')
    Assert-CiTrue ($verifyIndex -lt $createIndex) 'artifact verification must run before gh release create'
    Assert-CiTrue ($verifyIndex -lt $uploadIndex) 'artifact verification must run before gh release upload'
    Assert-CiTrue ($draft -match 'cargo xtask package') 'release-draft must package through xtask'
    Assert-CiTrue ($draft -match 'INSTALLER_ISCC') 'release-draft must expose INSTALLER_ISCC to xtask'
    Assert-CiTrue ($draft -match 'Cargo\.toml') 'release-draft must tie the tag to Cargo.toml version'
    Assert-CiTrue ($draft -match 'does not match Cargo\.toml version') 'release-draft must reject tag/version mismatch'
}

Invoke-Case 'release-draft-uploads-the-whole-package-set' {
    $draft = Get-Text '.github\workflows\release-draft.yml'
    Assert-CiTrue ($draft -match 'PdxNext-Setup-\$version\.exe') 'release-draft must checksum the Setup exe'
    Assert-CiTrue ($draft -match 'PdxNext-Portable-\$version\.zip') 'release-draft must checksum the portable ZIP'
    Assert-CiTrue ($draft -match 'SHA256SUMS\.txt') 'release-draft must publish SHA256SUMS.txt'
    Assert-CiTrue ($draft -match 'update\.json') 'release-draft must publish update.json'
}

Invoke-Case 'workflow-helper-scripts-exist' {
    foreach ($rel in @('.github\scripts\CiCommon.ps1', '.github\scripts\Assemble-DevPreview.ps1', '.github\scripts\Verify-ReleaseArtifacts.ps1')) {
        Assert-CiTrue (Test-Path -LiteralPath (Join-Path $root $rel) -PathType Leaf) "Missing helper: $rel"
    }
}

# ---------------------------------------------------------------------------
# Functional regression tests for the helper scripts (synthetic inputs only)
# ---------------------------------------------------------------------------

$tempRoot = Join-Path $root "local-artifacts\ci-workflow-test-$([Guid]::NewGuid().ToString('N').Substring(0,8))"
[IO.Directory]::CreateDirectory($tempRoot) | Out-Null

function New-FakePe {
    param([string]$Path, [string]$Marker)
    $bytes = [byte[]](0x4D, 0x5A, 0x90, 0x00) + [Text.Encoding]::ASCII.GetBytes($Marker)
    [IO.File]::WriteAllBytes($Path, $bytes)
}

try {
    Invoke-Case 'assemble-preview-copies-both-binaries-and-records-hashes' {
        $repo = Join-Path $tempRoot 'repo-ok'
        $target = Join-Path $repo 'target\release'
        [IO.Directory]::CreateDirectory($target) | Out-Null
        [IO.Directory]::CreateDirectory((Join-Path $repo 'src\assets')) | Out-Null
        [IO.File]::WriteAllText((Join-Path $repo 'Cargo.toml'), "[package]`nname = `"pdxnext-rust`"`nversion = `"9.9.9`"`n", [Text.UTF8Encoding]::new($false))
        [IO.File]::WriteAllText((Join-Path $repo 'README.md'), '# fixture', [Text.UTF8Encoding]::new($false))
        New-FakePe (Join-Path $target 'pdxnext-rust.exe') 'app'
        New-FakePe (Join-Path $target 'pdxnext-mcp.exe') 'mcp'
        New-FakePe (Join-Path $repo 'src\assets\pdxnext.ico') 'ico'
        New-FakePe (Join-Path $repo 'src\assets\pdxnext.png') 'png'
        $script:repoOk = $repo
        $out = Join-Path $repo 'dist\preview-test'
        & (Join-Path $PSScriptRoot 'Assemble-DevPreview.ps1') -RepoRoot $repo -OutRoot $out -Stamp '20990101-000000' -Ref 'dev' -Commit 'abc123' | Out-Null
        $dir = Join-Path $out 'PdxNext-20990101-000000'
        foreach ($f in @('pdxnext-rust.exe', 'pdxnext-mcp.exe', 'README.md', 'pdxnext.ico', 'pdxnext.png', 'SHA256SUMS.txt', 'BUILD-INFO.txt')) {
            Assert-CiTrue (Test-Path -LiteralPath (Join-Path $dir $f) -PathType Leaf) "Preview missing $f"
        }
        $sums = [IO.File]::ReadAllLines((Join-Path $dir 'SHA256SUMS.txt'))
        Assert-CiTrue ($sums.Count -eq 5) 'Preview checksum file must cover all five payload files'
        foreach ($line in $sums) {
            $hash, $name = $line -split '  ', 2
            Assert-CiTrue ((Get-CiSha256 (Join-Path $dir $name)) -eq $hash) "Preview checksum mismatch for $name"
        }
        $info = [IO.File]::ReadAllLines((Join-Path $dir 'BUILD-INFO.txt'))
        Assert-CiTrue ($info -contains 'version=9.9.9') 'BUILD-INFO must record the Cargo.toml version'
        Assert-CiTrue ($info -contains 'ref=dev') 'BUILD-INFO must record the checked out ref'
        Assert-CiTrue ($info -contains 'commit=abc123') 'BUILD-INFO must record the commit'
        $appHash = Get-CiSha256 (Join-Path $dir 'pdxnext-rust.exe')
        Assert-CiTrue ($info -contains "app_sha256=$appHash") 'BUILD-INFO must record the app hash'
        $mcpHash = Get-CiSha256 (Join-Path $dir 'pdxnext-mcp.exe')
        Assert-CiTrue ($info -contains "mcp_sha256=$mcpHash") 'BUILD-INFO must record the MCP hash'
    }

    Invoke-Case 'assemble-preview-refuses-missing-mcp-and-non-pe' {
        $repo = Join-Path $tempRoot 'repo-missing'
        $target = Join-Path $repo 'target\release'
        [IO.Directory]::CreateDirectory($target) | Out-Null
        [IO.Directory]::CreateDirectory((Join-Path $repo 'src\assets')) | Out-Null
        [IO.File]::WriteAllText((Join-Path $repo 'Cargo.toml'), "[package]`nversion = `"1.0.0`"`n", [Text.UTF8Encoding]::new($false))
        [IO.File]::WriteAllText((Join-Path $repo 'README.md'), '# fixture', [Text.UTF8Encoding]::new($false))
        New-FakePe (Join-Path $target 'pdxnext-rust.exe') 'app'
        New-FakePe (Join-Path $repo 'src\assets\pdxnext.ico') 'ico'
        New-FakePe (Join-Path $repo 'src\assets\pdxnext.png') 'png'
        $threw = $false
        try { & (Join-Path $PSScriptRoot 'Assemble-DevPreview.ps1') -RepoRoot $repo -OutRoot (Join-Path $repo 'dist') -Stamp 'x' | Out-Null } catch { $threw = $true }
        Assert-CiTrue $threw 'Assembler must fail when pdxnext-mcp.exe is missing'

        New-FakePe (Join-Path $target 'pdxnext-mcp.exe') 'mcp'
        [IO.File]::WriteAllText((Join-Path $target 'pdxnext-rust.exe'), 'not a pe', [Text.UTF8Encoding]::new($false))
        $threw = $false
        try { & (Join-Path $PSScriptRoot 'Assemble-DevPreview.ps1') -RepoRoot $repo -OutRoot (Join-Path $repo 'dist') -Stamp 'y' | Out-Null } catch { $threw = $true }
        Assert-CiTrue $threw 'Assembler must reject a non-PE application binary'
    }

    Invoke-Case 'assemble-preview-refuses-to-overwrite-existing-folder' {
        $repo = $script:repoOk
        $threw = $false
        try { & (Join-Path $PSScriptRoot 'Assemble-DevPreview.ps1') -RepoRoot $repo -OutRoot (Join-Path $repo 'dist\preview-test') -Stamp '20990101-000000' | Out-Null } catch { $threw = $true }
        Assert-CiTrue $threw 'Assembler must not overwrite an existing preview folder'
    }

    Invoke-Case 'verify-release-artifacts-passes-on-consistent-package' {
        $dist = Join-Path $tempRoot 'dist-ok'
        [IO.Directory]::CreateDirectory($dist) | Out-Null
        $version = '2.3.4'
        $setup = Join-Path $dist "PdxNext-Setup-$version.exe"
        $portable = Join-Path $dist "PdxNext-Portable-$version.zip"
        New-FakePe $setup 'setup-payload'
        $payload = Join-Path $tempRoot 'release-payload'
        $payloadFiles = @('pdxnext-rust.exe', 'pdxnext-mcp.exe', 'runtime/sdk-versions.json',
            'runtime/steam/steam_api64.dll', 'runtime/paradox/ParadoxModsHost.exe',
            'runtime/paradox/coreclr.dll', 'runtime/paradox/PDX.SDK.dll',
            'runtime/paradox/PDX.SDK.Contracts.dll', 'runtime/paradox/PDX.SDK.Network.dll',
            'runtime/paradox/External.dll')
        $fileRecords = foreach ($name in $payloadFiles) {
            $path = Join-Path $payload $name
            [IO.Directory]::CreateDirectory((Split-Path -Parent $path)) | Out-Null
            if ($name -eq 'runtime/sdk-versions.json') {
                Write-CiUtf8 $path '{"development":false,"sdk":{"platform":"win-x64"}}'
            } else {
                New-FakePe $path $name
            }
            @{ path = $name; sha256 = Get-CiSha256 $path }
        }
        Write-CiUtf8 (Join-Path $payload 'release-files.json') (@{ schemaVersion = 1; files = @($fileRecords) } | ConvertTo-Json -Depth 4)
        Write-CiUtf8 (Join-Path $payload 'README.txt') 'readme'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = [IO.Compression.ZipFile]::Open($portable, 'Create')
        try {
            foreach ($name in $payloadFiles + @('README.txt', 'release-files.json')) {
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $payload $name), $name)
            }
        } finally { $zip.Dispose() }
        $setupHash = Get-CiSha256 $setup
        $portableHash = Get-CiSha256 $portable
        $manifest = [ordered]@{
            schemaVersion = 1
            product = 'pdxnext-rust'
            version = $version
            channel = 'stable'
            url = "https://github.com/example/PdxNext-Rust/releases/download/v$version/PdxNext-Setup-$version.exe"
            setupUrl = "https://github.com/example/PdxNext-Rust/releases/download/v$version/PdxNext-Setup-$version.exe"
            sha256 = $setupHash
            size = Get-CiFileLength $setup
            portable = [ordered]@{
                fileName = "PdxNext-Portable-$version.zip"
                url = "https://github.com/example/PdxNext-Rust/releases/download/v$version/PdxNext-Portable-$version.zip"
                sha256 = $portableHash
                size = Get-CiFileLength $portable
            }
        }
        Write-CiUtf8 (Join-Path $dist 'update.json') ($manifest | ConvertTo-Json -Depth 5)
        Write-CiUtf8 (Join-Path $dist 'SHA256SUMS.txt') ("$setupHash  PdxNext-Setup-$version.exe`n$portableHash  PdxNext-Portable-$version.zip`n")
        $env:GITHUB_REPOSITORY = 'example/PdxNext-Rust'
        try {
            & (Join-Path $PSScriptRoot 'Verify-ReleaseArtifacts.ps1') -RepoRoot $script:repoOk -DistDir $dist -Version $version | Out-Null
        } finally { Remove-Item Env:GITHUB_REPOSITORY -ErrorAction SilentlyContinue }
        $script:distOk = $dist
        $script:versionOk = $version
    }

    Invoke-Case 'verify-release-artifacts-rejects-manifest-hash-mismatch' {
        $dist = Join-Path $tempRoot 'dist-badhash'
        Copy-Item -LiteralPath $script:distOk -Destination $dist -Recurse
        $manifestPath = Join-Path $dist 'update.json'
        $text = [IO.File]::ReadAllText($manifestPath) -replace '"sha256":\s*"[0-9a-f]{64}"', '"sha256": "0000000000000000000000000000000000000000000000000000000000000000"'
        [IO.File]::WriteAllText($manifestPath, $text, [Text.UTF8Encoding]::new($false))
        $threw = $false
        try { & (Join-Path $PSScriptRoot 'Verify-ReleaseArtifacts.ps1') -RepoRoot $script:repoOk -DistDir $dist -Version $script:versionOk | Out-Null } catch { $threw = $true }
        Assert-CiTrue $threw 'Verifier must reject an update.json sha256 that does not match the Setup exe'
    }

    Invoke-Case 'verify-release-artifacts-rejects-portable-zip-without-app' {
        $dist = Join-Path $tempRoot 'dist-badzip'
        Copy-Item -LiteralPath $script:distOk -Destination $dist -Recurse
        $version = $script:versionOk
        $portable = Join-Path $dist "PdxNext-Portable-$version.zip"
        Remove-Item -LiteralPath $portable -Force
        $zip = [IO.Compression.ZipFile]::Open($portable, 'Create')
        try {
            $entry = $zip.CreateEntry('README.txt')
            $writer = [IO.StreamWriter]::new($entry.Open()); $writer.Write('readme'); $writer.Dispose()
        } finally { $zip.Dispose() }
        $portableHash = Get-CiSha256 $portable
        $manifestPath = Join-Path $dist 'update.json'
        $m = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
        $m.portable.sha256 = $portableHash
        $m.portable.size = Get-CiFileLength $portable
        Write-CiUtf8 $manifestPath ($m | ConvertTo-Json -Depth 5)
        $sumLines = [IO.File]::ReadAllLines((Join-Path $dist 'SHA256SUMS.txt'))
        $setupHash = Get-CiSha256 (Join-Path $dist "PdxNext-Setup-$version.exe")
        Write-CiUtf8 (Join-Path $dist 'SHA256SUMS.txt') ("$setupHash  PdxNext-Setup-$version.exe`n$portableHash  PdxNext-Portable-$version.zip`n")
        $threw = $false
        try { & (Join-Path $PSScriptRoot 'Verify-ReleaseArtifacts.ps1') -RepoRoot $script:repoOk -DistDir $dist -Version $version | Out-Null } catch { $threw = $true }
        Assert-CiTrue $threw 'Verifier must reject a portable ZIP that lacks pdxnext-rust.exe'
    }
} finally {
    if (-not $KeepFixtures -and (Test-Path -LiteralPath $tempRoot)) {
        # Only ever delete our own unique fixture directory inside local-artifacts.
        $resolvedTemp = [IO.Path]::GetFullPath($tempRoot)
        $allowedRoot = [IO.Path]::GetFullPath((Join-Path $root 'local-artifacts')) + [IO.Path]::DirectorySeparatorChar
        if ($resolvedTemp.StartsWith($allowedRoot, [StringComparison]::OrdinalIgnoreCase) -and (Split-Path -Leaf $resolvedTemp).StartsWith('ci-workflow-test-')) {
            Remove-Item -LiteralPath $resolvedTemp -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

Write-Host "CI_WORKFLOW_TESTS passed=$($script:passed) failed=$($script:failed)"
if ($script:failed -gt 0) {
    foreach ($failure in $script:failures) { Write-Host "  $failure" }
    throw "CI workflow contract tests failed: $($script:failed) of $($script:passed + $script:failed)"
}
