#requires -Version 7.0
<#
.SYNOPSIS
    Compile-only and static validation for the Inno Setup installer.
.DESCRIPTION
    Never launches the installer, never writes to the real install locations, and
    never changes the desktop or registry. It checks the actual source script,
    preprocesses it with ISCC, compiles a PE into local-artifacts, and reads the
    embedded UAC manifest from the produced executable. Optional -PublishInvariant
    checks the generated updater script and package manifest as text as well.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$Iscc = '',
    [string]$OutJson = '',
    [switch]$SkipCompile,
    [switch]$ShowPreprocessed
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath($RepoRoot)
if (-not $OutJson) { $OutJson = Join-Path $repoRoot 'evidence\qa\inno-static.json' }
$OutJson = [IO.Path]::GetFullPath($OutJson)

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
        foreach ($edition in @('Inno Setup 7', 'Inno Setup 6', 'Inno Setup 5')) {
            $p = if ($base -eq $env:LOCALAPPDATA) { Join-Path $base "Programs\$edition\ISCC.exe" } else { Join-Path $base "$edition\ISCC.exe" }
            $candidates += $p
        }
    }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) { return [IO.Path]::GetFullPath($candidate) }
    }
    throw 'ISCC.exe not found. Set INSTALLER_ISCC or pass -Iscc.'
}
function Read-PeManifest {
    param([string]$Exe)
    $pyLines = @(
        'import sys',
        'import pefile',
        'p = pefile.PE(sys.argv[1])',
        'for e in p.DIRECTORY_ENTRY_RESOURCE.entries:',
        '    if e.id == 24:',
        '        for lang in e.directory.entries:',
        '            for item in lang.directory.entries:',
        '                d = item.data.struct',
        '                sys.stdout.write(p.get_data(d.OffsetToData, d.Size).decode("utf-8"))'
    )
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = 'python'
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    [void]$psi.ArgumentList.Add('-c')
    [void]$psi.ArgumentList.Add(($pyLines -join "`n"))
    [void]$psi.ArgumentList.Add($Exe)
    $proc = [Diagnostics.Process]::Start($psi)
    $out = $proc.StandardOutput.ReadToEnd()
    $err = $proc.StandardError.ReadToEnd()
    $proc.WaitForExit()
    Assert-True ($proc.ExitCode -eq 0) ('manifest extraction failed: ' + $err)
    Assert-True (-not [string]::IsNullOrWhiteSpace($out)) 'No embedded manifest found in compiled Setup'
    [xml]$xml = $out
    $ns = [Xml.XmlNamespaceManager]::new($xml.NameTable)
    $ns.AddNamespace('asmv3', 'urn:schemas-microsoft-com:asm.v3')
    $levels = @($xml.SelectNodes('//asmv3:requestedExecutionLevel', $ns))
    Assert-True ($levels.Count -eq 1) "Expected one requestedExecutionLevel, found $($levels.Count)"
    Assert-True ($levels[0].GetAttribute('level') -eq 'asInvoker') "Compiled manifest requests $($levels[0].GetAttribute('level')), expected asInvoker"
    return [ordered]@{ level = $levels[0].GetAttribute('level'); uiAccess = $levels[0].GetAttribute('uiAccess'); manifestBytes = $out.Length }
}
function Read-UpdateInvariant {
    param([string]$RepoRoot)
    $iss = [IO.File]::ReadAllText((Join-Path $RepoRoot 'installer\inno\PdxNext.iss'))
    Assert-True ($iss -match 'procedure InitializeWizard') 'Inno wizard hook missing'
    Assert-True ($iss -match 'function PrepareToInstall') 'Silent install validation hook missing'
    Assert-True ($iss -match 'if not ValidateInstallDir\(WizardDirValue, Message\) then') 'Silent installs must call directory validation before copying'
    Assert-True ($iss -match 'DirWritable\(Final\)') 'Writable-directory preflight missing'
    Assert-True ($iss -match "安装器不会静默提升权限") 'Unwritable-directory message must explicitly refuse silent elevation'
    Assert-True ($iss -match '(?m)^PrivilegesRequired=lowest\s*$') 'Inno source must set PrivilegesRequired=lowest'
    Assert-True ($iss -match '(?m)^PrivilegesRequiredOverridesAllowed=commandline\s*$') 'Inno source must only allow command-line override'
    Assert-True ($iss -notmatch '(?m)^PrivilegesRequiredOverridesAllowed=.*dialog') 'Inno source must not show a scope dialog'
    Assert-True ($iss -match '(?m)^DefaultDirName=\{autopf\}\\PdxNext-Rust\s*$') 'Inno default dir must be {autopf}\PdxNext-Rust'
    Assert-True ($iss -notmatch '\{\{commonpf(?:32|64)?\}\}\s*\\?\s*PdxNext-Rust') 'Global default dir found'
    Assert-True ($iss -match "AppUserModelId\s+\`"PdxNext\.Launcher\`"") 'Inno AUMID must match src/main.rs'
    Assert-True ($iss -match 'PdxLauncher\.App\.exe') 'WinUI legacy executable protection missing'
    Assert-True ($iss -match "PdxLauncher\.App\.dll") 'WinUI companion DLL protection missing'
    Assert-True ($iss -match "unins000\.(?:exe|dat)") 'WinUI Inno uninstaller protection missing'
    Assert-True ($iss -match "not IsLegacyWinUiDir\(Dir\)") 'Existing Rust install must reject legacy WinUI directory'
    Assert-True ($iss -match "not FileExists\(Base \+ 'pdxnext-rust\.exe'\)") 'WinUI folder with stray Rust files must stay protected'
    Assert-True ($iss -notmatch "if not IsOurInstall\(Picked\) then\s*\r?\n\s*Picked := '';") 'Migration must reject WinUI directory explicitly'
    Assert-True ($iss -match "if IsLegacyWinUiDir\(Picked\) or not DirExists\(Picked\) then") 'Migration must check foreground WinUI signatures before reuse'
    Assert-True ($iss -match 'install-mode\.txt') 'Inno must write install-mode.txt'
    $updater = [IO.File]::ReadAllText((Join-Path $RepoRoot 'src\updates\install.ps1'))
    Assert-True ($updater -notmatch '(?m)^\s*\$machine\s*=') 'Updater must not read machine mode'
    Assert-True ($updater -notmatch '(?i)-Verb\s+RunAs') 'Updater must not request elevation'
    Assert-True ($updater -notmatch '\.Verb\s*=') 'Updater must not set Start-Process Verb'
    Assert-True ($updater -match '/VERYSILENT') 'Updater must pass Inno silent switch'
    Assert-True ($updater -match '/SUPPRESSMSGBOXES') 'Updater must suppress Inno message boxes'
    Assert-True ($updater -match '/CURRENTUSER') 'Updater must pin current-user install mode'
    Assert-True ($updater -notmatch '/(?:ALLUSERS|VERYSILENT\s*[^\r\n]*ALLUSERS)|--machine') 'Updater must not pass machine-wide flags'
    $parent = [IO.File]::ReadAllText((Join-Path $RepoRoot 'src\updates\installation.rs'))
    Assert-True ($parent -notmatch 'PDXNEXT_UPDATE_MACHINE') 'Parent must not send machine mode to helper'
    Assert-True ($parent -match 'installation\.mode == InstallMode::PerMachine[\s\S]{0,220}不会自动提权') 'PerMachine must fail with explicit manual-update guidance'
    $package = [IO.File]::ReadAllText((Join-Path $RepoRoot 'xtask\src\package.rs'))
    Assert-True ($package -notmatch '(?i)"perMachine"\s*:\s*"/ALLUSERS"') 'Package manifest must not advertise /ALLUSERS'
    Assert-True ($package -match '"elevation"\s*:\s*"never"') 'Package manifest must declare elevation=never'
    Assert-True ($package -match '"scope"\s*:\s*"perUser"') 'Package manifest must declare perUser scope'
    Assert-True ($package -match '"silent"\s*:\s*\[\s*"/VERYSILENT",\s*"/SUPPRESSMSGBOXES",\s*"/NORESTART",\s*"/CURRENTUSER"\s*\]') 'Package manifest must describe native current-user silent args'
    Assert-True ($package -notmatch 'D:\\app\\Games|C:\\Users\\17147') 'No personal path may be hard-coded in package.rs'
    $legacy = [IO.File]::ReadAllText((Join-Path $RepoRoot 'installer\src\main.rs'))
    Assert-True ($legacy -match 'PdxLauncher\.App\.exe|LEGACY_UNINSTALL_ROOT_USER') 'Legacy WinUI handling disappeared'
    return [ordered]@{
        innodPrivileges = 'lowest'
        innoCommandLineOnly = $true
        noScopeDialog = $true
        defaultDir = '{autopf}\PdxNext-Rust'
        updaterAutoElevation = $false
        updaterCurrentUser = $true
        manifestElevation = 'never'
        manifestScope = 'perUser'
        legacyWinUiProtected = $true
        appUserModelId = 'PdxNext.Launcher'
    }
}

$result = 'FAIL'
$reason = $null
$document = [ordered]@{
    schemaVersion = 1
    capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
    kind = 'static-compile-only'
    result = $result
    realInstallExecuted = $false
    desktopTouched = $false
    elevationRequested = $false
    steps = @()
}
try {
    $issPath = Join-Path $repoRoot 'installer\inno\PdxNext.iss'
    Assert-True (Test-Path -LiteralPath $issPath -PathType Leaf) "Missing $issPath"
    $issText = [IO.File]::ReadAllText($issPath)
    Assert-True ($issText -match '(?m)^PrivilegesRequired=lowest\s*$') 'Source script must set lowest'
    Assert-True ($issText -match '(?m)^PrivilegesRequiredOverridesAllowed=commandline\s*$') 'Source must use commandline override'
    Assert-True ($issText -notmatch '(?m)^PrivilegesRequiredOverridesAllowed=.*dialog') 'Source must not use dialog override'
    Assert-True ($issText -match '(?m)^DefaultDirName=\{autopf\}\\PdxNext-Rust\s*$') 'Source must default to per-user folder'
    Assert-True ($issText -notmatch 'D:\\app\\Games|C:\\Users\\17147') 'No personal path may be hard-coded'
    $invariant = Read-UpdateInvariant $repoRoot
    $document.steps += [ordered]@{ name = 'source-and-updater-invariants'; status = 'PASS'; detail = $invariant }

    if (-not $SkipCompile) {
        $isccExe = Get-Iscc $Iscc
        $isolated = Join-Path $repoRoot ("local-artifacts\inno-static-verify-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $PID)
        [IO.Directory]::CreateDirectory($isolated) | Out-Null
        $payload = Join-Path $repoRoot 'installer\payload\pdxnext-rust.exe'
        Assert-True (Test-Path -LiteralPath $payload -PathType Leaf) "Static payload missing: $payload"
        $isccArgs = @(
            '/Qp',
            '/DAppVersion=0.1.0',
            ("/DRepoRoot=" + $repoRoot),
            ("/DPayload=" + $payload),
            ("/DOutputDir=" + $isolated),
            $issPath
        )
        $proc = Start-Process -FilePath $isccExe -ArgumentList $isccArgs -WorkingDirectory $repoRoot -PassThru -Wait -WindowStyle Hidden
        Assert-True ($proc.ExitCode -eq 0) "ISCC compile failed with exit code $($proc.ExitCode)"
        $setup = Join-Path $isolated 'PdxNext-Setup-0.1.0.exe'
        Assert-True (Test-Path -LiteralPath $setup -PathType Leaf) "ISCC did not produce $setup"
        $manifest = Read-PeManifest $setup
        Assert-True ($manifest.level -eq 'asInvoker') 'Compiled Setup EXE manifest must be asInvoker'
        Assert-True ($manifest.manifestBytes -gt 0) 'Compiled Setup has no manifest XML'
        $document.steps += [ordered]@{ name = 'inno-compile-only'; status = 'PASS'; detail = [ordered]@{ iscc = $isccExe; output = $setup; sha256 = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant(); manifest = $manifest } }
        if ($ShowPreprocessed) {
            $pre = Start-Process -FilePath $isccExe -ArgumentList (@('-e', '/DAppVersion=0.1.0', ("/DRepoRoot=" + $repoRoot), ("/DPayload=" + $payload), ("/DOutputDir=" + $isolated), $issPath)) -WorkingDirectory $repoRoot -PassThru -Wait -WindowStyle Hidden -RedirectStandardOutput (Join-Path $isolated 'preprocessed.iss')
            Assert-True ($pre.ExitCode -eq 0) 'ISCC preprocess failed'
            $preText = [IO.File]::ReadAllText((Join-Path $isolated 'preprocessed.iss'))
            Assert-True ($preText -match '(?m)^PrivilegesRequired=lowest\s*$') 'Generated/preprocessed script lost lowest privileges'
            Assert-True ($preText -notmatch '(?m)^PrivilegesRequiredOverridesAllowed=.*dialog') 'Generated/preprocessed script gained a dialog override'
            $document.steps += [ordered]@{ name = 'inno-preprocessed-script'; status = 'PASS'; detail = @{ privileges = 'lowest'; override = 'commandline'; generated = (Join-Path $isolated 'preprocessed.iss') } }
        }
    } else {
        $document.steps += [ordered]@{ name = 'inno-compile-only'; status = 'NOT_RUN'; detail = 'SkipCompile requested' }
    }
    $document.result = 'PASS'
} catch {
    $reason = $_.Exception.Message
    $document.error = $reason
}
if ($reason) { $document.steps += [ordered]@{ name = 'failure'; status = 'FAIL'; detail = $reason } }
if (-not (Test-Path -LiteralPath (Split-Path -Parent $OutJson))) { [IO.Directory]::CreateDirectory((Split-Path -Parent $OutJson)) | Out-Null }
Write-Utf8 -Path $OutJson -Text (($document | ConvertTo-Json -Depth 16) + "`n")
Write-Host "INNO_STATIC_RESULT=$($document.result)"
Write-Host "Evidence JSON: $OutJson"
if ($reason) { Write-Host "Reason: $reason" }
exit $(if ($document.result -eq 'PASS') { 0 } else { 1 })
