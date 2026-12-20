#requires -Version 7.0
<#
.SYNOPSIS
    Isolated, opt-in lifecycle verification for the Inno Setup installer.
.DESCRIPTION
    Default mode is a preflight/plan only: it never starts an installer.
    Passing -RunIsolated starts the Setup compiled from installer/inno/PdxNext.iss
    with /DIsolatedVerify=1 (temporary AppId, temporary default directory,
    CreateUninstallRegKey=no and UpdateUninstallLogAppName=no). That test-only
    build never writes HKCU, Start-menu or desktop shortcuts and never requests
    elevation. It still uses Inno's real directory resolution, file copy,
    uninstaller creation and uninstaller.

    The registry-free build cannot prove Inno's real "remember the previous
    directory" behaviour (UsePreviousAppDir reads the uninstall key that is
    intentionally disabled in this mode). That item is reported separately as
    BLOCKED/real-registry-not-verified, never as PASS. No real install, real
    desktop, real registry write or elevation happens here.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$Iscc = '',
    [string]$OutJson = '',
    [string]$LogPath = '',
    [switch]$RunIsolated,
    [switch]$KeepTemp
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath($RepoRoot)
if (-not $OutJson) { $OutJson = Join-Path $repoRoot 'evidence\qa\inno-isolated-lifecycle.json' }
if (-not $LogPath) { $LogPath = Join-Path $repoRoot 'evidence\logs\installer\inno-isolated-lifecycle.log' }
$OutJson = [IO.Path]::GetFullPath($OutJson)
$LogPath = [IO.Path]::GetFullPath($LogPath)

$transcript = [System.Collections.Generic.List[string]]::new()
function Write-Log {
    param([string]$Message)
    $line = "[{0}] {1}" -f (Get-Date).ToUniversalTime().ToString('HH:mm:ss.fffZ'), $Message
    $transcript.Add($line)
    Write-Host $line
}
function Assert-True {
    param([bool]$Value, [string]$Message)
    if (-not $Value) { throw "ASSERTION FAILED: $Message" }
}
function Write-Utf8 {
    param([string]$Path, [string]$Text)
    $parent = Split-Path -Parent $Path
    if ($parent) { [IO.Directory]::CreateDirectory($parent) | Out-Null }
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}
function Get-Iscc {
    param([string]$Explicit)
    if ($Explicit) {
        if (Test-Path -LiteralPath $Explicit -PathType Leaf) { return [IO.Path]::GetFullPath($Explicit) }
        throw "ISCC not found: $Explicit"
    }
    $candidates = @()
    if ($env:INSTALLER_ISCC) { $candidates += $env:INSTALLER_ISCC }
    if ($env:PDXNEXT_ISCC) { $candidates += $env:PDXNEXT_ISCC }
    $cmd = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($cmd) { $candidates += $cmd.Source }
    foreach ($base in @($env:LOCALAPPDATA, $env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if (-not $base) { continue }
        foreach ($edition in @('Inno Setup 7', 'Inno Setup 6')) {
            $p = if ($base -eq $env:LOCALAPPDATA) { Join-Path $base "Programs\$edition\ISCC.exe" } else { Join-Path $base "$edition\ISCC.exe" }
            $candidates += $p
        }
    }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) { return [IO.Path]::GetFullPath($candidate) }
    }
    throw 'ISCC.exe not found. Set INSTALLER_ISCC or pass -Iscc.'
}
function Invoke-Process {
    param([string]$FilePath, [string[]]$Arguments, [hashtable]$Environment = @{})
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    foreach ($arg in $Arguments) { [void]$psi.ArgumentList.Add($arg) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.WorkingDirectory = $repoRoot
    foreach ($entry in $Environment.GetEnumerator()) { $psi.Environment[$entry.Key] = [string]$entry.Value }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $psi
    [void]$process.Start()
    $stdout = $process.StandardOutput.ReadToEnd()
    $stderr = $process.StandardError.ReadToEnd()
    if (-not $process.WaitForExit(180000)) {
        try { $process.Kill() } catch {}
        throw "Process timed out: $FilePath $($Arguments -join ' ')"
    }
    $code = $process.ExitCode
    $process.Dispose()
    return [ordered]@{ exitCode = $code; stdout = $stdout.TrimEnd(); stderr = $stderr.TrimEnd() }
}
function Save-Evidence {
    param([hashtable]$Document)
    Write-Utf8 -Path $OutJson -Text (($Document | ConvertTo-Json -Depth 20) + "`n")
    Write-Utf8 -Path $LogPath -Text (($transcript -join "`r`n") + "`r`n")
}
function New-Sentinel {
    param([string]$Path, [string]$Text)
    [IO.Directory]::CreateDirectory((Split-Path -Parent $Path)) | Out-Null
    Write-Utf8 -Path $Path -Text $Text
}
function Assert-Sentinel {
    param([string]$Path, [string]$Text, [string]$Why)
    Assert-True (Test-Path -LiteralPath $Path -PathType Leaf) "Sentinel missing ($Why): $Path"
    $actual = [IO.File]::ReadAllText($Path, [Text.UTF8Encoding]::new($false))
    Assert-True ($actual -eq $Text) "Sentinel changed ($Why): $Path"
}
function Get-RegistryProbe {
    param([string]$Key)
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = 'reg.exe'
    $psi.ArgumentList.Add('query')
    $psi.ArgumentList.Add($Key)
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [Diagnostics.Process]::new()
    $p.StartInfo = $psi
    [void]$p.Start()
    [void]$p.StandardOutput.ReadToEnd()
    [void]$p.StandardError.ReadToEnd()
    $p.WaitForExit()
    $code = $p.ExitCode
    $p.Dispose()
    return $code -eq 0
}

$startedUtc = (Get-Date).ToUniversalTime().ToString('o')
$isolatedRoot = Join-Path $repoRoot ("local-artifacts\inno-isolated-lifecycle-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $PID)
$steps = [System.Collections.Generic.List[object]]::new()
$cases = [System.Collections.Generic.List[object]]::new()
$document = [ordered]@{
    schemaVersion = 1
    capturedUtc = $startedUtc
    kind = 'isolated-inno-lifecycle'
    result = 'FAIL'
    realInstallExecuted = $false
    realRegistryWriteAttempted = $false
    realDesktopTouched = $false
    elevationRequested = $false
    defaultMode = 'plan-only'
    runMode = 'plan-only'
    releasePayloadPresent = $false
    releasePayloadSha256 = ''
    scope = 'isolated registry-free Inno test build in local-artifacts; never real HKCU or desktop'
    cases = @()
    steps = @()
    blocked = @()
    cleanup = [ordered]@{ attempted = $false; tempRootRemoved = $false }
}
function Add-Step {
    param([string]$Name, [string]$Status, [string]$Detail, [hashtable]$Data = @{})
    $row = [ordered]@{ name = $Name; status = $Status; detail = $Detail; data = $Data }
    $steps.Add($row)
    Write-Log "STEP $Name = $Status - $Detail"
}

try {
    $issPath = Join-Path $repoRoot 'installer\inno\PdxNext.iss'
    $releasePayload = Join-Path $repoRoot 'target\release\pdxnext-rust.exe'
    $legacyPayload = Join-Path $repoRoot 'installer\payload\pdxnext-rust.exe'
    $payload = if (Test-Path -LiteralPath $releasePayload -PathType Leaf) { $releasePayload } else { $legacyPayload }
    Assert-True (Test-Path -LiteralPath $issPath -PathType Leaf) "Missing Inno script: $issPath"
    Assert-True (Test-Path -LiteralPath $payload -PathType Leaf) "Missing payload: $payload"
    $payloadSource = if ($payload -eq $releasePayload) { 'target-release' } else { 'installer-payload' }
    $document.releasePayloadPresent = (Test-Path -LiteralPath $releasePayload -PathType Leaf)
    if ($document.releasePayloadPresent) { $document.releasePayloadSha256 = (Get-FileHash -LiteralPath $releasePayload -Algorithm SHA256).Hash.ToLowerInvariant() }
    if ($RunIsolated) { $document.runMode = 'isolated-lifecycle' }
    $issText = [IO.File]::ReadAllText($issPath)
    Assert-True ($issText -match '#ifdef IsolatedVerify') 'IsolatedVerify compile block missing from Inno script'
    Assert-True ($issText -match '(?m)^CreateUninstallRegKey=no\s*$') 'Isolated test build must disable uninstall registry writes'
    Assert-True ($issText -match '(?m)^UpdateUninstallLogAppName=no\s*$') 'Isolated test build must not update uninstall app name'
    Assert-True ($issText -match 'if IsolatedVerify then Exit;') 'Isolated test build must skip legacy uninstall key cleanup'
    Assert-True ($issText -match '(?m)^UsePreviousAppDir=yes\s*$') 'Real installer must keep UsePreviousAppDir=yes'
    Assert-True ($issText -match '(?m)^DisableDirPage=no\s*$') 'Real installer must keep the directory page visible'
    Add-Step -Name 'isolated-source-contract' -Status 'PASS' -Detail 'test-only compile switches and real upgrade directives present'

    $isccExe = Get-Iscc $Iscc
    [IO.Directory]::CreateDirectory($isolatedRoot) | Out-Null
    $guid = [guid]::NewGuid().ToString().ToUpperInvariant()
    $defaultParent = Join-Path $isolatedRoot 'Default Parent'
    $compileArgs = @(
        '/Qp',
        '/DAppVersion=0.1.0',
        ('/DRepoRoot=' + $repoRoot),
        ('/DPayload=' + $payload),
        ('/DOutputDir=' + $isolatedRoot),
        '/DIsolatedVerify=1',
        ('/DIsolatedAppGuid=' + $guid),
        ('/DIsolatedDefaultDir=' + $defaultParent),
        $issPath
    )
    $compiled = Invoke-Process -FilePath $isccExe -Arguments $compileArgs
    Assert-True ($compiled.exitCode -eq 0) "Isolated ISCC compile failed: $($compiled.stdout) $($compiled.stderr)"
    $setupPath = Join-Path $isolatedRoot 'PdxNext-Setup-0.1.0.exe'
    Assert-True (Test-Path -LiteralPath $setupPath -PathType Leaf) "Isolated Setup missing: $setupPath"
    Add-Step -Name 'isolated-compile' -Status 'PASS' -Detail 'compiled test-only Setup into local-artifacts' -Data @{ setup = $setupPath; appIdGuid = $guid; defaultDir = $defaultParent; setupSha256 = (Get-FileHash -LiteralPath $setupPath -Algorithm SHA256).Hash.ToLowerInvariant() }
    $document.plan = [ordered]@{ setup = $setupPath; appIdGuid = $guid; defaultDirectory = $defaultParent; payloadSource = $payloadSource; payload = $payload; payloadSha256 = (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash.ToLowerInvariant(); realInstallWouldRun = $false }
    if ($payload -eq $legacyPayload -and (Test-Path -LiteralPath $releasePayload -PathType Leaf)) { Write-Log 'WARNING: using stale installer\\payload\\pdxnext-rust.exe; target\\release exists' }

    if (-not $RunIsolated) {
        Add-Step -Name 'isolated-execution' -Status 'NOT_RUN' -Detail 'PlanOnly default: installer not executed; pass -RunIsolated to run the registry-free test build'
        $document.blocked += [ordered]@{ item = 'real-install-upgrade-uninstall'; status = 'NOT_RUN'; reason = 'Default plan-only; explicit -RunIsolated required for the registry-free isolated lifecycle.' }
        $document.blocked += [ordered]@{ item = 'real-remember-previous-directory'; status = 'BLOCKED'; reason = 'Registry-free test build disables the uninstall key; only a real isolated registry environment can prove UsePreviousAppDir.' }
        $document.result = 'PASS'
    } else {

        $payloadHash = (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash.ToLowerInvariant()
        $legacyDir = Join-Path $isolatedRoot 'Legacy PdxNext'
        $legacyExe = Join-Path $legacyDir 'PdxLauncher.App.exe'
        $legacyDll = Join-Path $legacyDir 'PdxLauncher.App.dll'
        New-Sentinel -Path $legacyExe -Text 'legacy-winui-executable'
        New-Sentinel -Path $legacyDll -Text 'legacy-winui-dll'
        $neighborDir = Join-Path $isolatedRoot 'Neighbor App'
        $neighborSentinel = Join-Path $neighborDir 'keep-me.txt'
        New-Sentinel -Path $neighborSentinel -Text 'neighbor-data-must-survive'

        $customParent = Join-Path $isolatedRoot 'Custom Apps'
        $customInstall = Join-Path $customParent 'PdxNext-Rust'
        $customExe = Join-Path $customInstall 'pdxnext-rust.exe'
        $customData = Join-Path $customInstall 'data'
        $customSentinel = Join-Path $customData 'user-sentinel.txt'
        $desktopSentinel = Join-Path $isolatedRoot 'desktop-sentinel.txt'
        New-Sentinel -Path $desktopSentinel -Text 'desktop-must-not-change'

        $uninstallRoot = 'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\' + $guid + '_is1'
        Assert-True (-not (Get-RegistryProbe $uninstallRoot)) "Isolated test AppId key must not pre-exist: $uninstallRoot"

        $installArgs = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', ('/DIR=' + $customParent), ('/LOG=' + (Join-Path $isolatedRoot 'install.log')))
        $install = Invoke-Process -FilePath $setupPath -Arguments $installArgs
        Assert-True ($install.exitCode -eq 0) "Isolated install failed: $($install.stdout) $($install.stderr)"
        Assert-True (Test-Path -LiteralPath $customInstall -PathType Container) "Custom parent was not resolved to one PdxNext-Rust child: $customInstall"
        $installedCount = @(Get-ChildItem -LiteralPath $customParent -Directory -Filter 'PdxNext-Rust' -ErrorAction SilentlyContinue).Count
        Assert-True ($installedCount -eq 1) "Expected exactly one PdxNext-Rust child under custom parent, found $installedCount"
        Assert-True (Test-Path -LiteralPath $customExe -PathType Leaf) "Installed executable missing: $customExe"
        $installedHash = (Get-FileHash -LiteralPath $customExe -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-True ($installedHash -eq $payloadHash) 'Installed executable hash differs from payload'
        Assert-True (Test-Path -LiteralPath (Join-Path $customInstall 'install-mode.txt') -PathType Leaf) 'install-mode.txt missing'
        Assert-True ([IO.File]::ReadAllText((Join-Path $customInstall 'install-mode.txt')).Trim() -eq 'perUser') 'install-mode.txt must be perUser'
        Assert-True (Test-Path -LiteralPath (Join-Path $customInstall 'unins000.exe') -PathType Leaf) 'Inno uninstaller unins000.exe missing'
        Assert-True (Test-Path -LiteralPath (Join-Path $customInstall 'unins000.dat') -PathType Leaf) 'Inno uninstaller log unins000.dat missing'
        New-Sentinel -Path $customSentinel -Text 'user-data-sentinel-1'
        Add-Step -Name 'fresh-install-custom-parent' -Status 'PASS' -Detail 'custom parent appended exactly one PdxNext-Rust child; payload and uninstaller installed' -Data @{ parent = $customParent; installDir = $customInstall; childCount = $installedCount; exeSha256 = $installedHash; installLog = (Join-Path $isolatedRoot 'install.log') }
        $cases.Add([ordered]@{ name = 'fresh-install-custom-parent'; status = 'PASS'; installDir = $customInstall; customParent = $customParent; childCount = $installedCount })

        $upgrade = Invoke-Process -FilePath $setupPath -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', ('/DIR=' + $customInstall), ('/LOG=' + (Join-Path $isolatedRoot 'upgrade.log')))
        Assert-True ($upgrade.exitCode -eq 0) "Isolated upgrade failed: $($upgrade.stdout) $($upgrade.stderr)"
        $nested = Join-Path $customInstall 'PdxNext-Rust'
        Assert-True (-not (Test-Path -LiteralPath $nested)) "Upgrade appended a second PdxNext-Rust directory: $nested"
        Assert-True (Test-Path -LiteralPath $customExe -PathType Leaf) 'Upgrade removed the executable'
        $upgradeHash = (Get-FileHash -LiteralPath $customExe -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-True ($upgradeHash -eq $payloadHash) 'Upgrade changed the payload hash unexpectedly'
        Assert-Sentinel -Path $customSentinel -Text 'user-data-sentinel-1' 'upgrade must preserve per-user data'
        Add-Step -Name 'in-place-upgrade-no-double-append' -Status 'PASS' -Detail 'upgrade in existing PdxNext-Rust did not append another child and preserved data sentinel' -Data @{ installDir = $customInstall; nestedChildPresent = $false; dataSentinel = $customSentinel; upgradeLog = (Join-Path $isolatedRoot 'upgrade.log') }
        $cases.Add([ordered]@{ name = 'in-place-upgrade-no-double-append'; status = 'PASS'; installDir = $customInstall; nestedChildPresent = $false })

        $legacyAttempt = Invoke-Process -FilePath $setupPath -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', ('/DIR=' + $legacyDir), ('/LOG=' + (Join-Path $isolatedRoot 'legacy-target.log')))
        Assert-True ($legacyAttempt.exitCode -ne 0) 'Legacy WinUI target must be refused (non-zero exit)'
        Assert-Sentinel -Path $legacyExe -Text 'legacy-winui-executable' 'legacy directory must not be overwritten'
        Assert-Sentinel -Path $legacyDll -Text 'legacy-winui-dll' 'legacy companion DLL must not be overwritten'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $legacyDir 'pdxnext-rust.exe'))) 'New executable was written into legacy WinUI directory'
        Add-Step -Name 'legacy-directory-refused-and-preserved' -Status 'PASS' -Detail 'legacy WinUI directory refused; legacy exe/dll sentinels preserved' -Data @{ legacyDir = $legacyDir; installExitCode = $legacyAttempt.exitCode; exeSentinel = $legacyExe; dllSentinel = $legacyDll; log = (Join-Path $isolatedRoot 'legacy-target.log') }
        $cases.Add([ordered]@{ name = 'legacy-directory-refused-and-preserved'; status = 'PASS'; installExitCode = $legacyAttempt.exitCode })

        Assert-Sentinel -Path $neighborSentinel -Text 'neighbor-data-must-survive' 'neighbor directory must survive install/upgrade'
        Add-Step -Name 'neighbor-directory-sentinel' -Status 'PASS' -Detail 'neighbor directory sentinel survived install and upgrade' -Data @{ neighborSentinel = $neighborSentinel }

        $unlockDir = Join-Path $isolatedRoot 'Unwritable Target'
        [IO.Directory]::CreateDirectory($unlockDir) | Out-Null
        $acl = Get-Acl -LiteralPath $unlockDir
        $rule = [System.Security.AccessControl.FileSystemAccessRule]::new([Security.Principal.WindowsIdentity]::GetCurrent().User, [System.Security.AccessControl.FileSystemRights]::Write, [System.Security.AccessControl.AccessControlType]::Deny)
        $acl.AddAccessRule($rule)
        try {
            Set-Acl -LiteralPath $unlockDir -AclObject $acl
            $denyResult = Invoke-Process -FilePath $setupPath -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', ('/DIR=' + $unlockDir), ('/LOG=' + (Join-Path $isolatedRoot 'unwritable.log')))
            Assert-True ($denyResult.exitCode -ne 0) 'Unwritable directory must be refused'
            Assert-True (-not (Test-Path -LiteralPath (Join-Path $unlockDir 'pdxnext-rust.exe'))) 'Executable was written to an unwritable directory'
            Add-Step -Name 'unwritable-directory-refused' -Status 'PASS' -Detail 'ACL-denied target refused without elevation; no executable written' -Data @{ target = $unlockDir; exitCode = $denyResult.exitCode; log = (Join-Path $isolatedRoot 'unwritable.log') }
        } finally {
            try {
                $acl = Get-Acl -LiteralPath $unlockDir
                [void]$acl.RemoveAccessRule($rule)
                Set-Acl -LiteralPath $unlockDir -AclObject $acl
            } catch {}
        }
        $cases.Add([ordered]@{ name = 'unwritable-directory-refused'; status = 'PASS'; target = $unlockDir })

        Assert-True (-not (Get-RegistryProbe $uninstallRoot)) "Registry-free isolated build wrote HKCU key: $uninstallRoot"
        Assert-Sentinel -Path $desktopSentinel -Text 'desktop-must-not-change' 'isolated build must not change desktop sentinel'
        Add-Step -Name 'no-real-registry-or-desktop-write' -Status 'PASS' -Detail 'isolated build did not create HKCU uninstall key or touch desktop sentinel' -Data @{ registryKey = $uninstallRoot; desktopSentinel = $desktopSentinel }

        $uninstaller = Join-Path $customInstall 'unins000.exe'
        $uninstall = Invoke-Process -FilePath $uninstaller -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', ('/LOG=' + (Join-Path $isolatedRoot 'uninstall.log')))
        Assert-True ($uninstall.exitCode -eq 0) "Isolated uninstall failed: $($uninstall.stdout) $($uninstall.stderr)"
        $deadline = (Get-Date).AddSeconds(30)
        while ((Test-Path -LiteralPath $customExe) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
        Assert-True (-not (Test-Path -LiteralPath $customExe)) "Uninstaller left executable behind: $customExe"
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $customInstall 'unins000.exe'))) 'Uninstaller left itself behind'
        Assert-Sentinel -Path $customSentinel -Text 'user-data-sentinel-1' 'uninstall must preserve data'
        Assert-Sentinel -Path $legacyExe -Text 'legacy-winui-executable' 'uninstall must not touch legacy exe'
        Assert-Sentinel -Path $legacyDll -Text 'legacy-winui-dll' 'uninstall must not touch legacy dll'
        Assert-Sentinel -Path $neighborSentinel -Text 'neighbor-data-must-survive' 'uninstall must not touch neighbor directory'
        Add-Step -Name 'uninstall-preserves-data-and-neighbors' -Status 'PASS' -Detail 'Inno uninstaller removed program files and itself; data, legacy and neighbor sentinels preserved' -Data @{ installDir = $customInstall; dataSentinel = $customSentinel; legacyDir = $legacyDir; neighborSentinel = $neighborSentinel; uninstallLog = (Join-Path $isolatedRoot 'uninstall.log') }
        $cases.Add([ordered]@{ name = 'uninstall-preserves-data-and-neighbors'; status = 'PASS'; dataPreserved = $true; uninstallerRemoved = $true })

        $document.blocked += [ordered]@{ item = 'real-remember-previous-directory'; status = 'BLOCKED'; reason = 'Registry-free isolated build uses CreateUninstallRegKey=no, so UsePreviousAppDir cannot be exercised; requires an isolated real registry hive or disposable Windows VM.' }
        Add-Step -Name 'real-remember-previous-directory' -Status 'BLOCKED' -Detail 'real HKCU uninstall-key prefill is not exercised by a registry-free test build'
    }
} catch {
    $document.error = $_.Exception.Message
    Write-Log "ISOLATED_INNO_FAIL: $($_.Exception.Message)"
    $document.result = 'FAIL'
} finally {
    $document.capturedUtc = $startedUtc
    $document.cases = @($cases.ToArray())
    $document.steps = @($steps.ToArray())
    $document.cleanup.attempted = $true
    if ($RunIsolated -and -not $KeepTemp -and (Test-Path -LiteralPath $isolatedRoot)) {
        $resolvedRoot = (Resolve-Path -LiteralPath $isolatedRoot).Path
        $resolvedBase = (Resolve-Path -LiteralPath (Join-Path $repoRoot 'local-artifacts')).Path
        Assert-True ($resolvedRoot.StartsWith($resolvedBase, [StringComparison]::OrdinalIgnoreCase)) 'Refusing to clean outside local-artifacts'
        for ($i = 0; $i -lt 8 -and (Test-Path -LiteralPath $resolvedRoot); $i++) {
            try { Remove-Item -LiteralPath $resolvedRoot -Recurse -Force -ErrorAction Stop } catch { Start-Sleep -Milliseconds 300 }
        }
    }
    $document.cleanup.tempRootRemoved = -not (Test-Path -LiteralPath $isolatedRoot)
    if ($RunIsolated -and -not $KeepTemp -and -not $document.cleanup.tempRootRemoved) {
        if ($document.result -eq 'PASS') { $document.result = 'FAIL'; $document.error = 'Isolated temp root was not removed' }
    }
    Save-Evidence -Document $document
}
Write-Host "INNO_ISOLATED_RESULT=$($document.result)"
Write-Host "Evidence JSON: $OutJson"
if ($document.result -ne 'PASS') { exit 1 }
