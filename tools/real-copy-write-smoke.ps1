param(
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\qa\real-copy-write.json'),
    [string]$Cargo = 'cargo',
    [switch]$KeepTemp
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$OutJson = [System.IO.Path]::GetFullPath($OutJson)
$OutLog = [System.IO.Path]::ChangeExtension($OutJson, '.log')
$transcript = [System.Collections.Generic.List[string]]::new()

function Write-Log {
    param([string]$Message)
    $line = "[{0}] {1}" -f (Get-Date).ToUniversalTime().ToString('HH:mm:ss.fffZ'), $Message
    $transcript.Add($line)
    Write-Host $line
}

$previousOut = [Environment]::GetEnvironmentVariable('PDXNEXT_REAL_COPY_OUT', 'Process')
$previousKeep = [Environment]::GetEnvironmentVariable('PDXNEXT_REAL_COPY_KEEP_TEMP', 'Process')
$exitCode = 1
try {
    $outDir = [System.IO.Path]::GetDirectoryName($OutJson)
    if (-not [string]::IsNullOrWhiteSpace($outDir)) {
        [System.IO.Directory]::CreateDirectory($outDir) | Out-Null
    }
    if (Test-Path -LiteralPath $OutJson) {
        Remove-Item -LiteralPath $OutJson -Force
    }
    $env:PDXNEXT_REAL_COPY_OUT = $OutJson
    if ($KeepTemp) {
        $env:PDXNEXT_REAL_COPY_KEEP_TEMP = '1'
    } else {
        Remove-Item Env:PDXNEXT_REAL_COPY_KEEP_TEMP -ErrorAction SilentlyContinue
    }
    $previousToolchain = [Environment]::GetEnvironmentVariable('RUSTUP_TOOLCHAIN', 'Process')
    $env:RUSTUP_TOOLCHAIN = '1.100.1'
    Write-Log "Running isolated real-copy acceptance against installed games (read-only sources)"
    $stdout = & $Cargo test --locked --offline --test real_copy_write_acceptance -- --ignored --nocapture 2>&1
    $exitCode = $LASTEXITCODE
    foreach ($line in $stdout) {
        $text = [string]$line
        Write-Log $text
    }
    if (-not (Test-Path -LiteralPath $OutJson -PathType Leaf)) {
        throw "Test finished without writing $OutJson"
    }
    $report = Get-Content -LiteralPath $OutJson -Raw | ConvertFrom-Json
    Write-Log ("REAL_COPY_WRITE_RESULT={0} PASSED={1} FAILED={2}" -f `
        $(if ($report.summary.ok) { 'PASS' } else { 'FAIL' }), `
        $report.summary.passed, $report.summary.failed)
} catch {
    Write-Log "REAL_COPY_WRITE_RESULT=FAIL: $($_.Exception.Message)"
    if ($exitCode -eq 0) { $exitCode = 1 }
} finally {
    if ($null -eq $previousOut) {
        Remove-Item Env:PDXNEXT_REAL_COPY_OUT -ErrorAction SilentlyContinue
    } else {
        $env:PDXNEXT_REAL_COPY_OUT = $previousOut
    }
    if ($null -eq $previousKeep) {
        Remove-Item Env:PDXNEXT_REAL_COPY_KEEP_TEMP -ErrorAction SilentlyContinue
    } else {
        $env:PDXNEXT_REAL_COPY_KEEP_TEMP = $previousKeep
    }
    if ($null -ne $previousToolchain) {
        $env:RUSTUP_TOOLCHAIN = $previousToolchain
    }
    $logDir = [System.IO.Path]::GetDirectoryName($OutLog)
    if (-not [string]::IsNullOrWhiteSpace($logDir)) {
        [System.IO.Directory]::CreateDirectory($logDir) | Out-Null
    }
    [System.IO.File]::WriteAllText($OutLog, (($transcript -join "`r`n") + "`r`n"), [System.Text.UTF8Encoding]::new($false))
}

exit $exitCode
