param(
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\qa\real-machine-write.json'),
    [string]$UserDir = '',
    [string]$LoadFile = '',
    [string]$Cargo = 'cargo'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $UserDir) { $UserDir = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'Paradox Interactive\Hearts of Iron IV' }
if (-not $LoadFile) { $LoadFile = Join-Path $UserDir 'dlc_load.json' }

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$OutJson = [System.IO.Path]::GetFullPath($OutJson)
$LoadFile = [System.IO.Path]::GetFullPath($LoadFile)
$UserDir = [System.IO.Path]::GetFullPath($UserDir)
$statePath = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-real-machine-write-state-' + [guid]::NewGuid().ToString('N') + '.json')
$lockPath = Join-Path ([System.IO.Path]::GetTempPath()) 'pdxnext-real-machine-write.lock'
$originalBytes = $null
$originalBase64 = $null
$originalSha = $null
$lockHandle = $null
$testExit = 1
$result = 'FAIL'
$blockingProcessesBefore = @()
$blockingProcessesAtWrite = @()
$fallbackRestore = $false
$externalChange = $false
$finalSha = $null
$finalExact = $false

function Get-Processes([string[]]$Names) {
    $found = @(Get-Process -Name $Names -ErrorAction SilentlyContinue | Sort-Object Id)
    return @($found)
}

function Get-Sha256Bytes([byte[]]$Bytes) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $hash = $sha.ComputeHash($Bytes)
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Bytes-Equal([byte[]]$Left, [byte[]]$Right) {
    if ($null -eq $Left -or $null -eq $Right) { return $false }
    if ($Left.Length -ne $Right.Length) { return $false }
    return [System.Convert]::ToBase64String($Left) -eq [System.Convert]::ToBase64String($Right)
}

function Write-Utf8NoBom([string]$Path, [string]$Content) {
    $directory = [System.IO.Path]::GetDirectoryName($Path)
    if (-not [string]::IsNullOrWhiteSpace($directory)) {
        [System.IO.Directory]::CreateDirectory($directory) | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Write-AbortEvidence([string]$Reason) {
    $document = [ordered]@{
        schemaVersion = 1
        mode = 'real-machine-reversible-write'
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        result = 'ABORTED_BEFORE_WRITE'
        reason = $Reason
        loadFile = $LoadFile
        originalSha256 = $originalSha
        restoredByteExact = $true
        writeAttempted = $false
    }
    Write-Utf8NoBom -Path $OutJson -Content (($document | ConvertTo-Json -Depth 8) + "`n")
}

function ConvertTo-ProcessText($Items) {
    return , @(
        $Items | ForEach-Object {
            if ($null -eq $_) { return }
            $name = if ($_.PSObject.Properties.Name -contains 'ProcessName') { $_.ProcessName } else { 'unknown' }
            $id = if ($_.PSObject.Properties.Name -contains 'Id') { $_.Id } else { '?' }
            "$name($id)"
        }
    )
}

$blockingNames = @('pdxnext-rust', 'pdxnext-mcp', 'PdxLauncher.App', 'hoi4', 'HeartsOfIronIV')
try {
    if (-not (Test-Path -LiteralPath $LoadFile -PathType Leaf)) {
        throw "HOI4 load file does not exist: $LoadFile"
    }
    if (-not (Test-Path -LiteralPath $UserDir -PathType Container)) {
        throw "HOI4 user directory does not exist: $UserDir"
    }
    $blockingProcessesBefore = @(Get-Processes $blockingNames)
    if (@($blockingProcessesBefore).Count -gt 0) {
        $detail = (ConvertTo-ProcessText $blockingProcessesBefore) -join ', '
        Write-AbortEvidence "UI/game process may write HOI4: $detail"
        Write-Host "REAL_MACHINE_WRITE_RESULT=ABORTED_ACTIVE_PROCESSES: $detail"
        exit 4
    }

    try {
        $lockHandle = [System.IO.File]::Open(
            $lockPath,
            [System.IO.FileMode]::OpenOrCreate,
            [System.IO.FileAccess]::ReadWrite,
            [System.IO.FileShare]::None
        )
    } catch {
        Write-AbortEvidence 'another real-machine-write smoke holds the lock'
        Write-Host 'REAL_MACHINE_WRITE_RESULT=ABORTED_CONCURRENT_RUN'
        exit 5
    }

    $previousToolchain = [Environment]::GetEnvironmentVariable('RUSTUP_TOOLCHAIN', 'Process')
    $env:RUSTUP_TOOLCHAIN = '1.100.1'
    $compileOutput = & $Cargo test --locked --offline --test real_machine_write_smoke --no-run 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Host ($compileOutput -join "`r`n")
        throw "targeted test compile failed with exit code $LASTEXITCODE"
    }
    $blockingProcessesAtWrite = @(Get-Processes $blockingNames)
    if (@($blockingProcessesAtWrite).Count -gt 0) {
        $detail = (ConvertTo-ProcessText $blockingProcessesAtWrite) -join ', '
        Write-AbortEvidence "UI/game process appeared before write: $detail"
        Write-Host "REAL_MACHINE_WRITE_RESULT=ABORTED_ACTIVE_PROCESSES: $detail"
        exit 4
    }

    $originalBytes = [System.IO.File]::ReadAllBytes($LoadFile)
    $originalSha = Get-Sha256Bytes $originalBytes
    $originalBase64 = [System.Convert]::ToBase64String($originalBytes)
    $previousOut = [Environment]::GetEnvironmentVariable('PDXNEXT_REAL_MACHINE_OUT', 'Process')
    $previousState = [Environment]::GetEnvironmentVariable('PDXNEXT_REAL_MACHINE_STATE', 'Process')
    $previousDir = [Environment]::GetEnvironmentVariable('PDXNEXT_REAL_MACHINE_HOI4_DIR', 'Process')
    $env:PDXNEXT_REAL_MACHINE_OUT = $OutJson
    $env:PDXNEXT_REAL_MACHINE_STATE = $statePath
    $env:PDXNEXT_REAL_MACHINE_HOI4_DIR = $UserDir
    try {
        $testOutput = & $Cargo test --locked --offline --test real_machine_write_smoke -- --ignored --nocapture 2>&1
        $testExit = $LASTEXITCODE
        Write-Host ($testOutput -join "`r`n")
    } finally {
        if ($null -eq $previousOut) {
            Remove-Item Env:PDXNEXT_REAL_MACHINE_OUT -ErrorAction SilentlyContinue
        } else { $env:PDXNEXT_REAL_MACHINE_OUT = $previousOut }
        if ($null -eq $previousState) {
            Remove-Item Env:PDXNEXT_REAL_MACHINE_STATE -ErrorAction SilentlyContinue
        } else { $env:PDXNEXT_REAL_MACHINE_STATE = $previousState }
        if ($null -eq $previousDir) {
            Remove-Item Env:PDXNEXT_REAL_MACHINE_HOI4_DIR -ErrorAction SilentlyContinue
        } else { $env:PDXNEXT_REAL_MACHINE_HOI4_DIR = $previousDir }
        if ($null -ne $previousToolchain) { $env:RUSTUP_TOOLCHAIN = $previousToolchain }
    }
} catch {
    if ($null -eq $originalBytes) {
        try { Write-AbortEvidence "preflight failed: $($_.Exception.Message)" } catch {}
        Write-Host "REAL_MACHINE_WRITE_RESULT=FAIL_PREFLIGHT: $($_.Exception.Message)"
        exit 2
    }
    Write-Host "REAL_MACHINE_WRITE_ERROR=$($_.Exception.Message)"
    if ($testExit -eq 0) { $testExit = 1 }
} finally {
    if ($null -ne $originalBytes -and (Test-Path -LiteralPath $LoadFile -PathType Leaf)) {
        try {
            $currentBytes = [System.IO.File]::ReadAllBytes($LoadFile)
            $currentSha = Get-Sha256Bytes $currentBytes
            $expectedPostSha = $null
            if (Test-Path -LiteralPath $statePath -PathType Leaf) {
                try {
                    $state = Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json
                    $expectedPostSha = [string]$state.postWriteSha256
                } catch {}
            }
            if ([string]::IsNullOrWhiteSpace($expectedPostSha) -and (Test-Path -LiteralPath $OutJson -PathType Leaf)) {
                try {
                    $existingReport = Get-Content -LiteralPath $OutJson -Raw | ConvertFrom-Json
                    $expectedPostSha = [string]$existingReport.writeAndReadback.afterSha256
                } catch {}
            }
            if (Bytes-Equal $currentBytes $originalBytes) {
                $finalExact = $true
                $finalSha = $currentSha
            } elseif (-not [string]::IsNullOrWhiteSpace($expectedPostSha) -and $currentSha -eq $expectedPostSha) {
                $restoredBytes = [System.Convert]::FromBase64String($originalBase64)
                [System.IO.File]::WriteAllBytes($LoadFile, $restoredBytes)
                $currentBytes = [System.IO.File]::ReadAllBytes($LoadFile)
                $currentSha = Get-Sha256Bytes $currentBytes
                $fallbackRestore = $true
                $finalExact = Bytes-Equal $currentBytes $originalBytes
                $finalSha = $currentSha
            } else {
                $externalChange = $true
                $finalExact = $false
                $finalSha = $currentSha
            }
        } catch {
            try { $finalSha = (Get-FileHash -LiteralPath $LoadFile -Algorithm SHA256).Hash.ToLowerInvariant() } catch {}
            $finalExact = $false
        }
    }
    $scriptFinal = [ordered]@{
        attempted = $true
        blockingProcessesBefore = ConvertTo-ProcessText $blockingProcessesBefore
        blockingProcessesAtWrite = ConvertTo-ProcessText $blockingProcessesAtWrite
        testExitCode = $testExit
        originalSha256 = $originalSha
        finalSha256 = $finalSha
        exactBytesEqualOriginal = $finalExact
        fallbackRestorePerformed = $fallbackRestore
        externalChangeDetected = $externalChange
        completedUtc = (Get-Date).ToUniversalTime().ToString('o')
    }
    if (Test-Path -LiteralPath $OutJson -PathType Leaf) {
        try {
            $existing = Get-Content -LiteralPath $OutJson -Raw | ConvertFrom-Json
            if ($existing.PSObject.Properties.Name -contains 'scriptFinally') {
                $existing.scriptFinally = $scriptFinal
            } else {
                $existing | Add-Member -NotePropertyName scriptFinally -NotePropertyValue $scriptFinal -Force
            }
            if ($externalChange) { $existing.result = 'FAIL' }
            Write-Utf8NoBom -Path $OutJson -Content (($existing | ConvertTo-Json -Depth 20) + "`n")
        } catch {}
    } else {
        $fallback = [ordered]@{
            schemaVersion = 1
            mode = 'real-machine-reversible-write'
            result = if ($finalExact) { 'FAIL_TEST_NO_REPORT' } else { 'FAIL' }
            loadFile = $LoadFile
            originalSha256 = $originalSha
            finalSha256 = $finalSha
            restoredByteExact = $finalExact
            scriptFinally = $scriptFinal
        }
        try { Write-Utf8NoBom -Path $OutJson -Content (($fallback | ConvertTo-Json -Depth 12) + "`n") } catch {}
    }
    if (Test-Path -LiteralPath $statePath) { Remove-Item -LiteralPath $statePath -Force -ErrorAction SilentlyContinue }
    if ($null -ne $lockHandle) {
        try { $lockHandle.Dispose() } catch {}
        if (Test-Path -LiteralPath $lockPath) { Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue }
    }
}

if ($externalChange -or -not $finalExact) {
    Write-Host "REAL_MACHINE_WRITE_RESULT=FAIL originalSha=$originalSha finalSha=$finalSha exact=$finalExact"
    if ($externalChange) { Write-Host 'EXTERNAL_CHANGE_ABORTED_RESTORE=TRUE' }
    exit 1
}
if ($testExit -ne 0) {
    Write-Host "REAL_MACHINE_WRITE_RESULT=FAIL testExit=$testExit originalSha=$originalSha finalSha=$finalSha"
    exit $testExit
}
$result = 'PASS'
Write-Host "REAL_MACHINE_WRITE_RESULT=PASS originalSha=$originalSha finalSha=$finalSha restoredByteExact=$finalExact"
exit 0
