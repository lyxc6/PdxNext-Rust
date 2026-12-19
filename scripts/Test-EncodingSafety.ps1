#requires -Version 7.0
<#
.SYNOPSIS
    Isolated self-test for the encoding-safety tooling.
.DESCRIPTION
    Runs entirely inside a temporary directory under local-artifacts (never in
    src/), does not run Cargo, and exercises Chinese text and both straight and
    curly quotes: strict validation, snapshot + verify, guarded edit, refusal on
    concurrent change, and single-file restore.
.EXAMPLE
    scripts\Test-EncodingSafety.ps1 -Keep
#>
[CmdletBinding()]
param(
    [string]$WorkRoot,
    [switch]$Keep
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\PdxSafety.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $WorkRoot) { $WorkRoot = Join-Path $repoRoot 'local-artifacts' }
if (-not (Test-Path -LiteralPath $WorkRoot)) {
    New-Item -ItemType Directory -Path $WorkRoot -Force | Out-Null
}
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$work = Join-Path $WorkRoot "encoding-safety-test-$stamp"
New-Item -ItemType Directory -Path $work -Force | Out-Null

$failures = [System.Collections.Generic.List[string]]::new()

function Assert([bool]$Condition, [string]$Name) {
    if ($Condition) {
        Write-Host "PASS $Name"
    } else {
        Write-Host "FAIL $Name"
        $script:failures.Add($Name)
    }
}

function Invoke-ExpectSuccess([scriptblock]$Block, [string]$Name) {
    try {
        & $Block
        Write-Host "PASS $Name"
    } catch {
        Write-Host "FAIL $Name : $($_.Exception.Message)"
        $script:failures.Add($Name)
    }
}

function Invoke-ExpectFailure([scriptblock]$Block, [string]$Name) {
    try {
        & $Block
        Write-Host "FAIL $Name (expected a rejection)"
        $script:failures.Add($Name)
    } catch {
        Write-Host "PASS $Name (rejected: $($_.Exception.Message))"
    }
}

try {
    $src = Join-Path $work 'sample-src'
    New-Item -ItemType Directory -Path $src | Out-Null
    $samplePath = Join-Path $src 'sample.rs'
    $sampleText = @'
fn main() {
    // 中文注释：启动器「设置」与“引号” 'single' 混合
    let s = "中文 "quoted" 值";
}
'@
    [System.IO.File]::WriteAllBytes($samplePath, $script:Utf8NoBom.GetBytes($sampleText))
    $originalHash = Get-PdxSha256OfFile -Path $samplePath

    $check = Test-PdxStrictUtf8 -Bytes ([System.IO.File]::ReadAllBytes($samplePath))
    Assert $check.Ok 'strict UTF-8 accepts Chinese and quotes'
    Assert ($check.Cjk -gt 0) 'counts Chinese characters'
    Assert ($check.StraightQuotes -gt 0 -and $check.CurlyQuotes -gt 0) 'counts straight and curly quotes'

    $gbk = [byte[]](0xD6, 0xD0, 0xCE, 0xC4)
    Assert (-not (Test-PdxStrictUtf8 -Bytes $gbk).Ok) 'rejects invalid UTF-8 (GBK bytes)'

    $utf16 = [byte[]](([System.Text.Encoding]::Unicode.GetPreamble()) + [System.Text.Encoding]::Unicode.GetBytes('中文'))
    Assert (-not (Test-PdxStrictUtf8 -Bytes $utf16).Ok) 'rejects UTF-16LE with BOM'

    $withBom = [byte[]](([byte[]](0xEF, 0xBB, 0xBF)) + $script:Utf8NoBom.GetBytes('中文'))
    Assert (-not (Test-PdxStrictUtf8 -Bytes $withBom).Ok) 'rejects UTF-8 BOM by default'
    Assert ((Test-PdxStrictUtf8 -Bytes $withBom -AllowBom).Ok) 'accepts UTF-8 BOM when allowed'

    $snapshotOut = Join-Path $work 'snapshots'
    Invoke-ExpectSuccess {
        & (Join-Path $PSScriptRoot 'New-SourceSnapshot.ps1') -Source $src -OutRoot $snapshotOut -Label 'test-snapshot' -Reason 'isolated encoding-safety test'
    } 'creates a snapshot'
    $snapshotDir = (Get-ChildItem -LiteralPath $snapshotOut -Directory | Sort-Object Name | Select-Object -Last 1).FullName

    Invoke-ExpectSuccess {
        & (Join-Path $PSScriptRoot 'Verify-SourceSnapshot.ps1') -SnapshotDir $snapshotDir -SourceRoot $work -CheckSource
    } 'snapshot verifies and matches source'

    $newFile = Join-Path $work 'new-content.rs'
    $newText = @'
fn main() {
    // 修改后：中文与「引号」以及“弯引号”保持完整
    let s = "新的 "值"";
}
'@
    [System.IO.File]::WriteAllBytes($newFile, $script:Utf8NoBom.GetBytes($newText))
    $backupDir = Join-Path $work 'backups'

    Invoke-ExpectSuccess {
        & (Join-Path $PSScriptRoot 'Safe-EditFile.ps1') -Path $samplePath -ExpectedSha256 $originalHash -ContentFile $newFile -BackupDir $backupDir
    } 'guarded edit succeeds with the correct pre-edit hash'
    Assert ((Test-PdxStrictUtf8 -Bytes ([System.IO.File]::ReadAllBytes($samplePath))).Ok) 'edited file is still strict UTF-8'
    Assert ((Get-PdxSha256OfFile -Path $samplePath) -eq (Get-PdxSha256OfFile -Path $newFile)) 'edited file matches the intended bytes'

    $staleHash = Get-PdxSha256OfFile -Path $samplePath
    [System.IO.File]::AppendAllText($samplePath, "`n// concurrent change`n", $script:Utf8NoBom)
    Invoke-ExpectFailure {
        & (Join-Path $PSScriptRoot 'Safe-EditFile.ps1') -Path $samplePath -ExpectedSha256 $staleHash -Content $newText -BackupDir $backupDir
    } 'guarded edit refuses after a concurrent change'

    $changedHash = Get-PdxSha256OfFile -Path $samplePath
    Invoke-ExpectFailure {
        & (Join-Path $PSScriptRoot 'Restore-FileFromSnapshot.ps1') -SnapshotDir $snapshotDir -RelativePath 'sample-src/sample.rs' -TargetRoot $work -BackupDir $backupDir -ExpectedCurrentSha256 ('0' * 64)
    } 'restore refuses a wrong expected current hash'

    Invoke-ExpectSuccess {
        & (Join-Path $PSScriptRoot 'Restore-FileFromSnapshot.ps1') -SnapshotDir $snapshotDir -RelativePath 'sample-src/sample.rs' -TargetRoot $work -BackupDir $backupDir -ExpectedCurrentSha256 $changedHash
    } 'restores one file from the snapshot'
    $restoredHash = Get-PdxSha256OfFile -Path $samplePath
    Assert ($restoredHash -eq $originalHash) 'restored bytes equal the original snapshot bytes'
    $snapshotFile = Join-Path $snapshotDir 'sample-src\sample.rs'
    Assert ((Get-PdxSha256OfFile -Path $snapshotFile) -eq $restoredHash) 'restored file is byte-identical to the snapshot'

    Invoke-ExpectSuccess {
        & (Join-Path $PSScriptRoot 'Test-StrictUtf8.ps1') -Path $src
    } 'strict UTF-8 CLI passes on the sample tree'
} finally {
    if ($Keep) {
        Write-Host "Kept test workspace: $work"
    } else {
        $resolvedWork = (Resolve-Path -LiteralPath $work).Path
        $resolvedRoot = (Resolve-Path -LiteralPath $WorkRoot).Path
        if (-not $resolvedWork.StartsWith($resolvedRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing to clean outside WorkRoot: $resolvedWork"
        }
        Remove-Item -LiteralPath $resolvedWork -Recurse -Force
    }
}

if ($failures.Count -gt 0) {
    throw "$($failures.Count) encoding-safety test(s) failed: $($failures -join '; ')"
}
Write-Host 'All encoding-safety tests passed.'
