#requires -Version 7.0
<#
.SYNOPSIS
    Compile-only and static validation for the Inno Setup installer.
.DESCRIPTION
    Never launches the installer, never writes to the real install locations, and
    never changes the desktop or registry. It checks the actual source script,
    preprocesses it with ISCC, compiles a PE into local-artifacts, and reads the
    embedded UAC manifest from the produced executable. Use -ShowPreprocessed
    to also verify the preprocessed/generated script keeps the lowest privilege scope.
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
    $python = @(
        'import sys',
        'data = open(sys.argv[1], "rb").read()',
        'def u16(o): return int.from_bytes(data[o:o+2], "little")',
        'def u32(o): return int.from_bytes(data[o:o+4], "little")',
        'pe = u32(0x3c)',
        'opt = pe + 24',
        'magic = u16(opt)',
        'section_base = opt + u16(pe + 20)',
        'sections = []',
        'for i in range(u16(pe + 6)):',
        '    s = section_base + i * 40',
        '    sections.append((u32(s + 12), max(u32(s + 8), u32(s + 16)), u32(s + 20)))',
        'data_dir = opt + (112 if magic == 0x20b else 96)',
        'resource_rva = u32(data_dir + 16)',
        'assert resource_rva, "no resource directory"',
        'def rva_offset(value):',
        '    for va, span, raw in sections:',
        '        if va <= value < va + span: return raw + value - va',
        '    raise ValueError("unmapped RVA")',
        'root = rva_offset(resource_rva)',
        'def entries(offset):',
        '    count = u16(offset + 12) + u16(offset + 14)',
        '    return [(u32(offset + 16 + i * 8), u32(offset + 20 + i * 8)) for i in range(count)]',
        'def id_entries(offset):',
        '    return [(name, child) for name, child in entries(offset) if name < 0x80000000]',
        'kind = next(child for name, child in id_entries(root) if name == 24)',
        'manifest = next(child for name, child in id_entries(root + (kind & 0x7fffffff)) if name == 1)',
        'language = entries(root + (manifest & 0x7fffffff))[0][1]',
        'entry = root + (language & 0x7fffffff)',
        'size = u32(entry + 4)',
        'start = rva_offset(u32(entry))',
        'sys.stdout.buffer.write(data[start:start + size])'
    )
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = 'python'
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [Text.Encoding]::UTF8
    $psi.UseShellExecute = $false
    [void]$psi.ArgumentList.Add('-c')
    [void]$psi.ArgumentList.Add(($python -join "`n"))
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
    if ($levels.Count -ne 1 -or $levels[0].GetAttribute('level') -ne 'asInvoker') { throw ("refusing compiled Setup manifest: " + $out) }
    return [ordered]@{ level = $levels[0].GetAttribute('level'); uiAccess = $levels[0].GetAttribute('uiAccess'); manifestBytes = $out.Length }
}
function Read-SetupDirective {
    param([string]$Text, [string]$Name)
    $match = [regex]::Match($Text, ('(?m)^' + [regex]::Escape($Name) + '=(.*?)\s*$'))
    if (-not $match.Success) { return $null }
    return $match.Groups[1].Value
}

function Read-InnoSection {
    param([string]$Text, [string]$Name)
    $start = [regex]::Match($Text, ('(?m)^\[' + [regex]::Escape($Name) + '\]\s*$'))
    if (-not $start.Success) { return '' }
    $rest = $Text.Substring($start.Index + $start.Length)
    $next = [regex]::Match($rest, '(?m)^\[[^\]]+\]\s*$')
    if ($next.Success) { $rest = $rest.Substring(0, $next.Index) }
    return $rest
}

function Read-UpdateInvariant {
    param([string]$RepoRoot)
    $iss = [IO.File]::ReadAllText((Join-Path $RepoRoot 'installer\inno\PdxNext.iss'))
    $legacyIssPath = Join-Path (Split-Path -Parent $RepoRoot) 'paradox启动器\installer\PdxNext.iss'
    if (Test-Path -LiteralPath $legacyIssPath -PathType Leaf) {
        $legacyIss = [IO.File]::ReadAllText($legacyIssPath)
    } else {
        $legacyIss = "AppId={{A2E3D5E1-5133-46BA-A846-1388A878E1A7}`nDefaultDirName={autopf}\PdxNext`nPrivilegesRequired=lowest`n"
    }
    $legacyAppId = Read-SetupDirective $legacyIss 'AppId'
    $legacyDefaultDir = Read-SetupDirective $legacyIss 'DefaultDirName'
    Assert-True ($iss -match '#ifdef IsolatedVerify') 'IsolatedVerify test-only compile block missing'
    Assert-True ($iss -match 'CreateUninstallRegKey=no') 'Isolated test build must not write the real uninstall key'
    Assert-True ($iss -match 'UpdateUninstallLogAppName=no') 'Isolated test build must not update real uninstall metadata'
    Assert-True ($iss -match 'if IsolatedVerify then Exit;') 'Isolated test build must skip legacy uninstall cleanup'
    $iconsSection = Read-InnoSection $iss 'Icons'
    $filesSection = Read-InnoSection $iss 'Files'
    $uninstallSection = Read-InnoSection $iss 'UninstallDelete'
    Assert-True ((Read-SetupDirective $iss 'DisableDirPage') -eq 'no') 'Interactive upgrades must keep the directory page visible (DisableDirPage=no)'
    Assert-True ((Read-SetupDirective $iss 'UsePreviousAppDir') -eq 'yes') 'Upgrades must prefill the previous installation directory'
    Assert-True ((Read-SetupDirective $iss 'DisableDirPage') -ne 'auto') 'DisableDirPage=auto would hide the directory page on upgrade'
    Assert-True (-not [string]::IsNullOrWhiteSpace($legacyAppId)) 'Old WinUI AppId must be present'
    Assert-True ($iss -match 'AppId=\{\{8F3C2A54-7B1D-4C0E-9A5E-2D6F0B7C1A93\}') 'Inno AppId must stay stable across upgrades'
    $legacyGuid = ($legacyAppId -replace '[{}]', '')
    Assert-True (-not [string]::IsNullOrWhiteSpace($legacyGuid)) 'Old WinUI AppId GUID must be readable'
    Assert-True ($iss -notmatch [regex]::Escape($legacyGuid)) 'New installer must not reference the old WinUI AppId GUID'
    Assert-True ($iss -match 'DefaultDirName=\{autopf\}\\PdxNext-Rust') 'New default directory must stay {autopf}\PdxNext-Rust'
    Assert-True ($legacyDefaultDir -ne '{autopf}\PdxNext-Rust') 'Old WinUI default directory must differ from the new one'
    Assert-True ($iconsSection -match 'Name: "\{autoprograms\}\\?\{#AppName\}"') 'New Start-menu shortcut must be bound to {#AppName}'
    Assert-True ($iconsSection -notmatch 'Name: "\{(?:auto)?(?:programs|desktop)\}\\PdxNext"') 'New shortcut must not reuse the old PdxNext shortcut name'
    Assert-True ($filesSection -match 'DestDir: "\{app\}"') 'Payload must install into {app}'
    Assert-True ($filesSection -notmatch '(?im)data(?:\\|\*)|data-root\.txt') 'Payload install must not include user data'
    Assert-True ($uninstallSection -match 'Name: "\{app\}\\install-mode\.txt"') 'Uninstall must still remove its generated install-mode.txt'
    Assert-True ($uninstallSection -notmatch '(?im)Name: "\{app\}\\data(?:\\|\*|\")') 'Uninstall must never delete user data under {app}\data'
    Assert-True ($iss -notmatch "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PdxNext'") 'New installer must not address the old WinUI PdxNext uninstall key'
    Assert-True ($iss -notmatch "PdxNext\\unins000|PdxNext\\data") 'New installer must not target old WinUI uninstall/data paths'
    Assert-True ($iss -match 'if not IsOurInstall\(Picked\) then[\s\S]{0,700}RegQueryStringValue\(HKCU, LEGACY_UNINSTALL_KEY') 'Legacy self-made Rust migration must fall back only when no native Inno install is present'
    Assert-True ($iss -match 'if not ValidateInstallDir\(WizardDirValue, Message\) then[\s\S]{0,700}if not WizardSilent then[\s\S]{0,200}Result := Message') 'Directory validation failure must abort in both silent and interactive modes'
    Assert-True ($iss -match 'function PrepareToInstall[\s\S]{0,1200}Result := Message;') 'PrepareToInstall must return a non-empty error message on failure'
    Assert-True ($iss -match 'procedure InitializeWizard') 'Inno wizard hook missing'
    Assert-True ($iss -match 'function PrepareToInstall') 'Silent install validation hook missing'
    Assert-True ($iss -match 'if not ValidateInstallDir\(WizardDirValue, Message\) then') 'Silent installs must call directory validation before copying'
    Assert-True ($iss -match 'DirWritable\(Final\)') 'Writable-directory preflight missing'
    Assert-True ($iss -match "安装器不会静默提升权限") 'Unwritable-directory message must explicitly refuse silent elevation'
    Assert-True ($iss -match '(?m)^PrivilegesRequired=lowest\s*$') 'Inno source must set PrivilegesRequired=lowest'
    Assert-True ($iss -match '(?m)^PrivilegesRequiredOverridesAllowed=commandline\s*$') 'Inno source must only allow command-line override'
    Assert-True ($iss -notmatch '(?m)^PrivilegesRequiredOverridesAllowed=.*dialog') 'Inno source must not show a scope dialog'
    Assert-True ($iss -match 'DefaultDirName=\{autopf\}\\PdxNext-Rust') 'Inno default dir must be {autopf}\PdxNext-Rust'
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
    Assert-True ($updater -match '/DIR=') 'Updater must pass the existing install directory to Setup'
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
        legacyProductIsolated = $true
        appUserModelId = 'PdxNext.Launcher'
        disableDirPage = 'no'
        usePreviousAppDir = 'yes'
        upgradeDirectoryPreserved = $true
        uninstallPreservesData = $true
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
    Assert-True ($issText -match 'DefaultDirName=\{autopf\}\\PdxNext-Rust') 'Source must default to per-user folder'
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
            Assert-True ((Read-SetupDirective $preText 'AppId') -eq '{{8F3C2A54-7B1D-4C0E-9A5E-2D6F0B7C1A93}') 'Generated/preprocessed script lost stable AppId'
            Assert-True ((Read-SetupDirective $preText 'DefaultDirName') -eq '{autopf}\PdxNext-Rust') 'Generated/preprocessed script lost independent default directory'
            Assert-True ((Read-SetupDirective $preText 'DisableDirPage') -eq 'no') 'Generated/preprocessed script hides the upgrade directory page'
            Assert-True ((Read-SetupDirective $preText 'UsePreviousAppDir') -eq 'yes') 'Generated/preprocessed script lost upgrade directory prefill'
            Assert-True ((Read-SetupDirective $preText 'AppName') -eq 'PdxNext-Rust') 'Generated/preprocessed script lost the independent product name'
            Assert-True ((Read-SetupDirective $preText 'UninstallDisplayName') -eq 'PdxNext-Rust') 'Uninstall entry must stay PdxNext-Rust, not the old PdxNext'
            Assert-True ((Read-InnoSection $preText 'Icons') -match 'Name: "\{autoprograms\}\\PdxNext-Rust"') 'Generated/preprocessed script lost the independent shortcut name'
            Assert-True ((Read-InnoSection $preText 'UninstallDelete') -notmatch '(?im)Name: "\{app\}\\data(?:\\|\*|\")') 'Generated/preprocessed script could delete user data'
            $document.steps += [ordered]@{ name = 'inno-preprocessed-script'; status = 'PASS'; detail = @{ privileges = 'lowest'; override = 'commandline'; appId = (Read-SetupDirective $preText 'AppId'); defaultDir = (Read-SetupDirective $preText 'DefaultDirName'); disableDirPage = 'no'; usePreviousAppDir = 'yes'; upgradeDirectoryPreserved = $true; uninstallPreservesData = $true; generated = (Join-Path $isolated 'preprocessed.iss') } }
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
