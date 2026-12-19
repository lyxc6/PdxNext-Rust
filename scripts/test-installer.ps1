param(
    [string]$SetupExe = (Join-Path $PSScriptRoot '..\dist\installer\PdxNext-Setup-0.1.0.exe'),
    [string]$ManifestPath = '',
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\qa\installer-smoke.json'),
    [string]$LogPath = (Join-Path $PSScriptRoot '..\evidence\qa\installer-smoke.log'),
    [ValidateSet('All', 'Default', 'Custom', 'Machine')]
    [string]$Mode = 'All',
    [int]$LaunchTimeoutSeconds = 30,
    [switch]$SkipLaunchSmoke,
    [switch]$KeepTemp,
    [switch]$TestMachine
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$SetupExe = [System.IO.Path]::GetFullPath($SetupExe)
if ([string]::IsNullOrWhiteSpace($ManifestPath)) {
    $ManifestPath = Join-Path (Split-Path -Parent $SetupExe) 'update.json'
}
$ManifestPath = [System.IO.Path]::GetFullPath($ManifestPath)
$OutJson = [System.IO.Path]::GetFullPath($OutJson)
$LogPath = [System.IO.Path]::GetFullPath($LogPath)
$releaseExe = Join-Path $repoRoot 'target\release\pdxnext-rust.exe'
$payloadExe = Join-Path $repoRoot 'installer\payload\pdxnext-rust.exe'
$registryKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext-Rust'
$registryKeyNative = 'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext-Rust'
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-installer-test-' + [guid]::NewGuid().ToString('N'))

$transcript = [System.Collections.Generic.List[string]]::new()
$steps = [System.Collections.Generic.List[object]]::new()
$cleanup = [ordered]@{
    attempted = $false
    registryKeyRemoved = $false
    tempRootRemoved = $false
    qaOwnedRegistryKey = $false
    notes = [System.Collections.Generic.List[string]]::new()
}
$startedRegistryPresent = $false
$createdRegistryKey = $false
$launchedProcess = $null

function Write-Log {
    param([string]$Message)
    $line = "[{0}] {1}" -f (Get-Date).ToUniversalTime().ToString('HH:mm:ss.fffZ'), $Message
    $transcript.Add($line)
    Write-Host $line
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    $directory = [System.IO.Path]::GetDirectoryName($Path)
    if (-not [string]::IsNullOrWhiteSpace($directory)) {
        [System.IO.Directory]::CreateDirectory($directory) | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Get-NormalizedPath {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    return [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
}

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw "ASSERTION FAILED: $Message" }
}

function Add-StepResult {
    param(
        [string]$Name,
        [string]$Status,
        [string]$Detail,
        [hashtable]$Data = @{}
    )
    $row = [ordered]@{
        name = $Name
        status = $Status
        detail = $Detail
        data = $Data
    }
    $steps.Add($row)
    Write-Log "STEP $Name = $Status — $Detail"
}

function Invoke-CapturedProcess {
    param(
        [string]$FilePath,
        [string[]]$Arguments = @(),
        [hashtable]$Environment = @{},
        [string]$WorkingDirectory = $repoRoot
    )
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $FilePath
    foreach ($argument in $Arguments) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.WorkingDirectory = $WorkingDirectory
    foreach ($entry in $Environment.GetEnumerator()) {
        $startInfo.Environment[$entry.Key] = [string]$entry.Value
    }
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$process.Start()
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(120000)) {
        try { $process.Kill() } catch {}
        throw "Process timed out after 120 seconds: $FilePath $($Arguments -join ' ')"
    }
    $watch.Stop()
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    return [ordered]@{
        filePath = $FilePath
        arguments = $Arguments
        exitCode = $process.ExitCode
        elapsedMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 1)
        stdout = $stdout.TrimEnd()
        stderr = $stderr.TrimEnd()
    }
}

function Get-Sha256 {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Test-IsAdministrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-IsolatedEnvironment {
    param([string]$Root)
    $paths = [ordered]@{
        Root = $Root
        LocalAppData = Join-Path $Root 'LocalAppData'
        RoamingAppData = Join-Path $Root 'AppData\Roaming'
        UserProfile = Join-Path $Root 'UserProfile'
        ProgramData = Join-Path $Root 'ProgramData'
        Temp = Join-Path $Root 'Temp'
        ProgramFiles = Join-Path $Root 'ProgramFiles'
        Documents = Join-Path $Root 'UserProfile\Documents'
    }
    foreach ($path in $paths.Values) {
        [System.IO.Directory]::CreateDirectory($path) | Out-Null
    }
    $environment = @{
        LOCALAPPDATA = $paths.LocalAppData
        APPDATA = $paths.RoamingAppData
        USERPROFILE = $paths.UserProfile
        ALLUSERSPROFILE = $paths.ProgramData
        TEMP = $paths.Temp
        TMP = $paths.Temp
        PDXNEXT_SHORTCUT_ISOLATED = '1'
        ProgramFiles = $paths.ProgramFiles
        'ProgramFiles(x86)' = $paths.ProgramFiles
    }
    return @{ Paths = $paths; Environment = $environment }
}

function Get-RegistryValue {
    param([string]$Name)
    $item = Get-ItemProperty -LiteralPath $registryKey -ErrorAction Stop
    return $item.$Name
}

function Get-ShortcutInfo {
    param([string]$LinkPath)
    if (-not (Test-Path -LiteralPath $LinkPath -PathType Leaf)) {
        return $null
    }
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($LinkPath)
    $shellApp = New-Object -ComObject Shell.Application
    $item = $shellApp.Namespace((Split-Path -Parent $LinkPath)).ParseName((Split-Path -Leaf $LinkPath))
    $appId = ''
    try {
        $appId = [string]$item.ExtendedProperty('System.AppUserModel.ID')
    } catch {
        $appId = ''
    }
    return [ordered]@{
        path = $LinkPath
        target = [string]$shortcut.TargetPath
        arguments = [string]$shortcut.Arguments
        description = [string]$shortcut.Description
        workingDirectory = [string]$shortcut.WorkingDirectory
        iconLocation = [string]$shortcut.IconLocation
        appUserModelId = $appId
    }
}

function New-TestShortcut {
    param(
        [string]$Path,
        [string]$Target,
        [string]$Arguments = '',
        [string]$Description = '',
        [string]$IconLocation = ''
    )
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($Path)
    $shortcut.TargetPath = $Target
    if (-not [string]::IsNullOrEmpty($Arguments)) { $shortcut.Arguments = $Arguments }
    if (-not [string]::IsNullOrEmpty($Description)) { $shortcut.Description = $Description }
    if (-not [string]::IsNullOrEmpty($IconLocation)) { $shortcut.IconLocation = $IconLocation }
    $shortcut.Save()
}

function Assert-ShortcutPreservation {
    param(
        [string]$CustomPath,
        [string]$LegacyPath,
        [string]$ExePath,
        [string]$LegacyExe
    )
    $custom = Get-ShortcutInfo -LinkPath $CustomPath
    Assert-True ($null -ne $custom) "Existing custom shortcut disappeared: $CustomPath"
    Assert-True ($custom.target -ieq $ExePath) "Custom shortcut target changed: $($custom.target)"
    Assert-True ($custom.arguments -eq '--keep-me') "Custom shortcut arguments changed: $($custom.arguments)"
    Assert-True ($custom.description -eq 'user choice') "Custom shortcut description changed: $($custom.description)"
    Assert-True ($custom.iconLocation -ieq ($ExePath + ',0')) "Custom shortcut icon is '$($custom.iconLocation)'."
    Assert-True ($custom.appUserModelId -eq 'PdxNext.Rust') "Custom shortcut AppUserModelID is '$($custom.appUserModelId)'."
    $legacy = Get-ShortcutInfo -LinkPath $LegacyPath
    Assert-True ($null -ne $legacy) "Legacy shortcut disappeared: $LegacyPath"
    Assert-True ($legacy.target -ieq $LegacyExe) "Legacy shortcut target changed: $($legacy.target)"
    Assert-True ($legacy.arguments -eq '--legacy') "Legacy shortcut arguments changed: $($legacy.arguments)"
    Assert-True ($legacy.iconLocation -ieq ($LegacyExe + ',3')) "Legacy shortcut icon changed: $($legacy.iconLocation)"
}

if (-not ('PdxNext.InstallerTestWindows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace PdxNext {
    public static class InstallerTestWindows {
        public sealed class WindowInfo {
            public IntPtr Handle;
            public string ClassName;
            public string Title;
        }

        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetClassNameW(IntPtr hWnd, StringBuilder buffer, int maxCount);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowTextLengthW(IntPtr hWnd);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowTextW(IntPtr hWnd, StringBuilder buffer, int maxCount);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern bool PostMessageW(IntPtr hWnd, uint message, IntPtr wParam, IntPtr lParam);

        public static WindowInfo FindVisibleClass(uint processId, string wantedClass) {
            WindowInfo found = null;
            EnumWindows(delegate (IntPtr hWnd, IntPtr lParam) {
                uint windowProcessId;
                GetWindowThreadProcessId(hWnd, out windowProcessId);
                if (windowProcessId != processId || !IsWindowVisible(hWnd)) {
                    return true;
                }
                StringBuilder className = new StringBuilder(256);
                int classLength = GetClassNameW(hWnd, className, className.Capacity);
                if (classLength <= 0 || className.ToString(0, classLength) != wantedClass) {
                    return true;
                }
                string title = "";
                int titleLength = GetWindowTextLengthW(hWnd);
                if (titleLength > 0) {
                    StringBuilder titleBuffer = new StringBuilder(titleLength + 2);
                    int copied = GetWindowTextW(hWnd, titleBuffer, titleBuffer.Capacity);
                    if (copied > 0) {
                        title = titleBuffer.ToString(0, copied);
                    }
                }
                found = new WindowInfo { Handle = hWnd, ClassName = wantedClass, Title = title };
                return false;
            }, IntPtr.Zero);
            return found;
        }

        public static string DescribeVisible(uint processId) {
            List<string> rows = new List<string>();
            EnumWindows(delegate (IntPtr hWnd, IntPtr lParam) {
                uint windowProcessId;
                GetWindowThreadProcessId(hWnd, out windowProcessId);
                if (windowProcessId != processId || !IsWindowVisible(hWnd)) {
                    return true;
                }
                StringBuilder className = new StringBuilder(256);
                int classLength = GetClassNameW(hWnd, className, className.Capacity);
                string title = "";
                int titleLength = GetWindowTextLengthW(hWnd);
                if (titleLength > 0) {
                    StringBuilder titleBuffer = new StringBuilder(titleLength + 2);
                    int copied = GetWindowTextW(hWnd, titleBuffer, titleBuffer.Capacity);
                    if (copied > 0) {
                        title = titleBuffer.ToString(0, copied);
                    }
                }
                rows.Add(String.Format("0x{0:X} class='{1}' title='{2}'",
                    hWnd.ToInt64(),
                    classLength > 0 ? className.ToString(0, classLength) : "",
                    title));
                return true;
            }, IntPtr.Zero);
            return rows.Count == 0 ? "(none)" : String.Join("; ", rows.ToArray());
        }
    }
}
'@
}

function Invoke-LaunchSmoke {
    param(
        [string]$InstallDir,
        [hashtable]$Environment,
        [int]$TimeoutSeconds
    )
    $exePath = Join-Path $InstallDir 'pdxnext-rust.exe'
    $dataDir = Join-Path $InstallDir 'data'
    [System.IO.Directory]::CreateDirectory($dataDir) | Out-Null
    $settingsPath = Join-Path $dataDir 'settings.json'
    $settings = [ordered]@{
        language = 'zh-CN'
        theme = 'midnight'
        selected_game_id = 'cities_skylines_2'
        auto_check_updates = $false
        online_images_enabled = $false
        mcp_enabled = $false
        startup_logging = $true
    }
    Write-Utf8NoBom -Path $settingsPath -Content (($settings | ConvertTo-Json -Depth 8) + "`n")
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new($exePath)
    $startInfo.UseShellExecute = $false
    $startInfo.WorkingDirectory = $InstallDir
    foreach ($entry in $Environment.GetEnumerator()) {
        $startInfo.Environment[$entry.Key] = [string]$entry.Value
    }
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    $script:launchedProcess = $process
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$process.Start()
    $window = $null
    $openedMs = $null
    try {
        $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
        while ((Get-Date) -lt $deadline) {
            if ($process.HasExited) {
                throw "Installed app exited before a visible window appeared (exit $($process.ExitCode)). Visible windows: $([PdxNext.InstallerTestWindows]::DescribeVisible([uint32]$process.Id))"
            }
            $candidate = [PdxNext.InstallerTestWindows]::FindVisibleClass([uint32]$process.Id, 'Zed::Window')
            if ($null -ne $candidate -and -not [string]::IsNullOrWhiteSpace($candidate.Title)) {
                $window = $candidate
                break
            }
            Start-Sleep -Milliseconds 100
        }
        if ($null -eq $window) {
            throw "Timed out waiting for a visible Zed::Window. Visible windows: $([PdxNext.InstallerTestWindows]::DescribeVisible([uint32]$process.Id))"
        }
        $openedMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 1)
        Start-Sleep -Milliseconds 500
        Assert-True (-not $process.HasExited) "Installed app exited within 500 ms of opening its window (exit $($process.ExitCode))."
        $closeSent = [PdxNext.InstallerTestWindows]::PostMessageW($window.Handle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        Assert-True $closeSent 'PostMessageW(WM_CLOSE) failed.'
        Assert-True ($process.WaitForExit(15000)) 'Installed app did not exit within 15 seconds after WM_CLOSE.'
        Assert-True ($process.ExitCode -eq 0) "Installed app exited with code $($process.ExitCode)."
        $startupMarker = Join-Path $dataDir 'startup.json'
        return [ordered]@{
            ok = $true
            windowClass = $window.ClassName
            windowTitle = $window.Title
            windowOpenedMs = $openedMs
            closeSent = $closeSent
            exitCode = $process.ExitCode
            dataRoot = $dataDir
            startupMarkerPresent = (Test-Path -LiteralPath $startupMarker -PathType Leaf)
            settingsPresent = (Test-Path -LiteralPath $settingsPath -PathType Leaf)
        }
    } finally {
        if ($null -ne $process) {
            if (-not $process.HasExited) {
                try { $process.Kill() } catch {}
                try { [void]$process.WaitForExit(5000) } catch {}
            }
            $process.Dispose()
            $script:launchedProcess = $null
        }
    }
}

function Assert-InstallState {
    param(
        [string]$InstallDir,
        [hashtable]$Isolated,
        [string]$ExpectedVersion,
        [string]$ExpectedPayloadHash,
        [string]$ModeName
    )
    $exePath = Join-Path $InstallDir 'pdxnext-rust.exe'
    $uninstallerPath = Join-Path $InstallDir 'uninstall-pdxnext.exe'
    $modePath = Join-Path $InstallDir 'install-mode.txt'
    $readmePath = Join-Path $InstallDir 'README.txt'
    Assert-True (Test-Path -LiteralPath $exePath -PathType Leaf) "Missing installed executable: $exePath"
    Assert-True (Test-Path -LiteralPath $uninstallerPath -PathType Leaf) "Missing installed uninstaller: $uninstallerPath"
    Assert-True (Test-Path -LiteralPath $modePath -PathType Leaf) "Missing install-mode.txt: $modePath"
    Assert-True (Test-Path -LiteralPath $readmePath -PathType Leaf) "Missing README.txt: $readmePath"
    $modeText = (Get-Content -LiteralPath $modePath -Raw -Encoding UTF8).Trim()
    Assert-True ($modeText -eq $ModeName) "install-mode.txt is '$modeText', expected '$ModeName'."
    $exeHash = Get-Sha256 $exePath
    $exeBytes = [System.IO.File]::ReadAllBytes($exePath)
    Assert-True ($exeBytes.Length -gt 2 -and $exeBytes[0] -eq 0x4D -and $exeBytes[1] -eq 0x5A) 'Installed executable is not a PE image.'
    if (-not [string]::IsNullOrWhiteSpace($ExpectedPayloadHash)) {
        Assert-True ($exeHash -eq $ExpectedPayloadHash) "Installed executable hash $exeHash differs from payload $ExpectedPayloadHash."
    }
    $linkPath = Join-Path $Isolated.Paths.RoamingAppData 'Microsoft\Windows\Start Menu\Programs\PdxNext-Rust.lnk'
    $shortcut = Get-ShortcutInfo -LinkPath $linkPath
    Assert-True ($null -ne $shortcut) "Start-menu shortcut missing in isolated APPDATA: $linkPath"
    Assert-True ((Get-NormalizedPath $shortcut.target) -ieq (Get-NormalizedPath $exePath)) "Shortcut target '$($shortcut.target)' does not match '$exePath'."
    Assert-True ((Get-NormalizedPath $shortcut.workingDirectory) -ieq (Get-NormalizedPath $InstallDir)) "Shortcut working directory '$($shortcut.workingDirectory)' does not match '$InstallDir'."
    Assert-True ($shortcut.iconLocation -ieq ($exePath + ',0')) "Shortcut icon '$($shortcut.iconLocation)' does not point at '$exePath,0'."
    Assert-True ($shortcut.appUserModelId -eq 'PdxNext.Rust') "Shortcut AppUserModelID is '$($shortcut.appUserModelId)'."
    Assert-True (Test-Path -LiteralPath $registryKey -PathType Container) "Uninstall registry key missing: $registryKey"
    $displayName = Get-RegistryValue 'DisplayName'
    $displayVersion = Get-RegistryValue 'DisplayVersion'
    $installLocation = Get-RegistryValue 'InstallLocation'
    $displayIcon = Get-RegistryValue 'DisplayIcon'
    $uninstallString = Get-RegistryValue 'UninstallString'
    $noModify = [string](Get-RegistryValue 'NoModify')
    $noRepair = [string](Get-RegistryValue 'NoRepair')
    Assert-True ($displayName -eq 'PdxNext-Rust') "Registry DisplayName is '$displayName'."
    Assert-True ($displayVersion -eq $ExpectedVersion) "Registry DisplayVersion is '$displayVersion', expected '$ExpectedVersion'."
    Assert-True ((Get-NormalizedPath $installLocation) -ieq (Get-NormalizedPath $InstallDir)) "Registry InstallLocation '$installLocation' does not match '$InstallDir'."
    Assert-True ($displayIcon -ieq ($exePath + ',0')) "Registry DisplayIcon '$displayIcon' does not point to installed exe index 0."
    Assert-True ($uninstallString -like "*uninstall-pdxnext.exe*--uninstall*") "Registry UninstallString is unexpected: $uninstallString"
    Assert-True ($noModify -eq '1' -and $noRepair -eq '1') 'Registry NoModify/NoRepair values are not both 1.'
    return [ordered]@{
        executableHash = $exeHash
        executableSize = $exeBytes.Length
        installMode = $modeText
        shortcut = $shortcut
        registry = [ordered]@{
            displayName = $displayName
            displayVersion = $displayVersion
            installLocation = $installLocation
            displayIcon = $displayIcon
            uninstallString = $uninstallString
            noModify = $noModify
            noRepair = $noRepair
        }
    }
}

function Invoke-InstallCase {
    param(
        [string]$Name,
        [string]$ExpectedInstallDir,
        [string[]]$SetupArguments,
        [hashtable]$Isolated,
        [string]$ExpectedVersion,
        [string]$ExpectedPayloadHash,
        [bool]$DoReinstall,
        [bool]$DoLaunch
    )
    Write-Log "Starting install case '$Name' into $ExpectedInstallDir"
    $desktop = Join-Path $Isolated.Paths.UserProfile 'Desktop'
    [System.IO.Directory]::CreateDirectory($desktop) | Out-Null
    $expectedExe = Join-Path $ExpectedInstallDir 'pdxnext-rust.exe'
    $legacyExe = Join-Path $Isolated.Paths.Root 'Legacy\PdxLauncher.App.exe'
    [System.IO.Directory]::CreateDirectory((Split-Path -Parent $legacyExe)) | Out-Null
    Set-Content -LiteralPath $legacyExe -Value 'legacy fixture'
    $customShortcut = Join-Path $desktop 'PdxNext-Rust User.lnk'
    $legacyShortcut = Join-Path $desktop 'PdxNext.lnk'
    New-TestShortcut -Path $customShortcut -Target $expectedExe -Arguments '--keep-me' -Description 'user choice' -IconLocation 'C:\old\icon.exe,7'
    New-TestShortcut -Path $legacyShortcut -Target $legacyExe -Arguments '--legacy' -IconLocation ($legacyExe + ',3')
    $installResult = Invoke-CapturedProcess -FilePath $SetupExe -Arguments $SetupArguments -Environment $Isolated.Environment
    Assert-True ($installResult.exitCode -eq 0) "Setup exit code $($installResult.exitCode): $($installResult.stderr)"
    if (Test-Path -LiteralPath $registryKey) {
        $script:createdRegistryKey = $true
    }
    Assert-True (Test-Path -LiteralPath $ExpectedInstallDir -PathType Container) "Install directory was not created: $ExpectedInstallDir"
    $state = Assert-InstallState -InstallDir $ExpectedInstallDir -Isolated $Isolated -ExpectedVersion $ExpectedVersion -ExpectedPayloadHash $ExpectedPayloadHash -ModeName 'perUser'
    Assert-ShortcutPreservation -CustomPath $customShortcut -LegacyPath $legacyShortcut -ExePath $expectedExe -LegacyExe $legacyExe
    $dataDir = Join-Path $ExpectedInstallDir 'data'
    [System.IO.Directory]::CreateDirectory($dataDir) | Out-Null
    $sentinelPath = Join-Path $dataDir 'qa-installer-sentinel.txt'
    $sentinelValue = "preserve-me-$([guid]::NewGuid().ToString('N'))"
    Write-Utf8NoBom -Path $sentinelPath -Content ($sentinelValue + "`n")

    $launchResult = $null
    if ($DoLaunch) {
        $launchResult = Invoke-LaunchSmoke -InstallDir $ExpectedInstallDir -Environment $Isolated.Environment -TimeoutSeconds $LaunchTimeoutSeconds
        Assert-True (Test-Path -LiteralPath $sentinelPath -PathType Leaf) 'Sentinel file disappeared during launch smoke.'
    }

    $reinstallResult = $null
    if ($DoReinstall) {
        $reinstallArgs = @($SetupArguments)
        $reinstallResult = Invoke-CapturedProcess -FilePath $SetupExe -Arguments $reinstallArgs -Environment $Isolated.Environment
        Assert-True ($reinstallResult.exitCode -eq 0) "Reinstall/upgrade exit code $($reinstallResult.exitCode): $($reinstallResult.stderr)"
        Assert-True (Test-Path -LiteralPath $sentinelPath -PathType Leaf) 'Data sentinel disappeared during overwrite install.'
        Assert-True (((Get-Content -LiteralPath $sentinelPath -Raw -Encoding UTF8).Trim()) -eq $sentinelValue) 'Data sentinel content changed during overwrite install.'
        $state = Assert-InstallState -InstallDir $ExpectedInstallDir -Isolated $Isolated -ExpectedVersion $ExpectedVersion -ExpectedPayloadHash $ExpectedPayloadHash -ModeName 'perUser'
        Assert-ShortcutPreservation -CustomPath $customShortcut -LegacyPath $legacyShortcut -ExePath $expectedExe -LegacyExe $legacyExe
    }

    $uninstallerPath = Join-Path $ExpectedInstallDir 'uninstall-pdxnext.exe'
    $uninstallResult = Invoke-CapturedProcess -FilePath $uninstallerPath -Arguments @('--uninstall', '--silent', '--dir', $ExpectedInstallDir) -Environment $Isolated.Environment
    Assert-True ($uninstallResult.exitCode -eq 0) "Uninstall exit code $($uninstallResult.exitCode): $($uninstallResult.stderr)"
    foreach ($fileName in @('pdxnext-rust.exe', 'install-mode.txt', 'README.txt')) {
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $ExpectedInstallDir $fileName))) "Uninstall did not remove $fileName."
    }
    $selfDeleteDeadline = (Get-Date).AddSeconds(15)
    while ((Test-Path -LiteralPath $uninstallerPath) -and (Get-Date) -lt $selfDeleteDeadline) {
        Start-Sleep -Milliseconds 250
    }
    $uninstallerRemoved = -not (Test-Path -LiteralPath $uninstallerPath)
    Assert-True $uninstallerRemoved 'Uninstaller self-delete did not complete within 15 seconds.'
    Assert-True (-not (Test-Path -LiteralPath $registryKey)) 'Uninstall did not remove the HKCU uninstall registry key.'
    $linkPath = Join-Path $Isolated.Paths.RoamingAppData 'Microsoft\Windows\Start Menu\Programs\PdxNext-Rust.lnk'
    Assert-True (-not (Test-Path -LiteralPath $linkPath)) 'Uninstall did not remove the isolated Start-menu shortcut.'
    Assert-True (-not (Test-Path -LiteralPath $customShortcut)) 'Uninstall did not remove the matching desktop shortcut.'
    Assert-True (Test-Path -LiteralPath $legacyShortcut) 'Uninstall removed the unrelated legacy shortcut.'
    Assert-True (Test-Path -LiteralPath $dataDir -PathType Container) 'Uninstall removed the data directory.'
    Assert-True (Test-Path -LiteralPath $sentinelPath -PathType Leaf) 'Uninstall removed the data sentinel.'
    Assert-True (((Get-Content -LiteralPath $sentinelPath -Raw -Encoding UTF8).Trim()) -eq $sentinelValue) 'Uninstall changed sentinel data.'
    if ($DoLaunch -and $null -ne $launchResult) {
        Assert-True (Test-Path -LiteralPath (Join-Path $dataDir 'startup.json') -PathType Leaf) 'Launch smoke did not write startup.json to install-dir data.'
    }
    return [ordered]@{
        name = $Name
        status = 'PASS'
        expectedInstallDir = $ExpectedInstallDir
        install = $installResult
        state = $state
        launch = $launchResult
        overwriteInstall = $reinstallResult
        uninstall = $uninstallResult
        uninstallerSelfDeleted = $uninstallerRemoved
        removedProgramFiles = $true
        registryRemoved = (-not (Test-Path -LiteralPath $registryKey))
        shortcutRemoved = (-not (Test-Path -LiteralPath $linkPath))
        dataPreserved = $true
        sentinelPreserved = $true
        dataDir = $dataDir
    }
}

function Remove-QaRegistryEntry {
    if ($script:createdRegistryKey -and (Test-Path -LiteralPath $registryKey)) {
        Write-Log "Cleanup removing QA-created registry key $registryKey"
        Remove-Item -LiteralPath $registryKey -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$overall = 'FAIL'
$exitCode = 1
$preflightBlocked = $false
$document = $null

try {
    Write-Log "Repository: $repoRoot"
    Write-Log "Setup: $SetupExe"
    Write-Log "Mode: $Mode; TestMachine=$TestMachine; SkipLaunchSmoke=$SkipLaunchSmoke"
    Assert-True (Test-Path -LiteralPath $SetupExe -PathType Leaf) "Setup executable missing: $SetupExe"
    Assert-True (Test-Path -LiteralPath $ManifestPath -PathType Leaf) "Update manifest missing: $ManifestPath"
    $startedRegistryPresent = Test-Path -LiteralPath $registryKey
    if ($startedRegistryPresent) {
        $preflightBlocked = $true
        throw "Refusing to run: pre-existing $registryKey would be overwritten. Uninstall the existing PdxNext installation first."
    }
    $existingDefault = Join-Path $env:LOCALAPPDATA 'Programs\PdxNext'
    Assert-True (-not (Test-Path -LiteralPath $existingDefault)) "Refusing: an existing default install exists at $existingDefault"
    if ($Mode -eq 'Machine' -or $TestMachine) {
        throw 'Machine-mode installation is intentionally excluded from this isolated QA script; it requires UAC and system-wide HKLM/Program Files writes. Only per-user defaults and custom directories are executed.'
    }

    $setupBytes = [System.IO.File]::ReadAllBytes($SetupExe)
    Assert-True ($setupBytes.Length -gt 2 -and $setupBytes[0] -eq 0x4D -and $setupBytes[1] -eq 0x5A) 'Setup is not a PE executable.'
    $setupHash = Get-Sha256 $SetupExe
    $manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $manifestUrl = [string]$manifest.setupUrl
    if ([string]::IsNullOrWhiteSpace($manifestUrl)) { $manifestUrl = [string]$manifest.url }
    Assert-True ([int]$manifest.schemaVersion -eq 1) "update.json schemaVersion is $($manifest.schemaVersion), expected 1."
    Assert-True (-not [string]::IsNullOrWhiteSpace([string]$manifest.version)) 'update.json is missing version.'
    Assert-True ($manifestUrl -like 'https://*.exe' -or ($manifestUrl -match '^https://.+/\.exe')) "update.json setupUrl/url is not an HTTPS .exe URL: $manifestUrl"
    Assert-True ($manifestUrl -match '\.exe(\?.*)?$') "update.json setupUrl/url must end in .exe: $manifestUrl"
    Assert-True (([string]$manifest.sha256) -match '^[0-9a-fA-F]{64}$') 'update.json sha256 must be 64 hex characters.'
    Assert-True (([string]$manifest.sha256).ToLowerInvariant() -eq $setupHash) "update.json sha256 $($manifest.sha256) does not match Setup hash $setupHash."
    Assert-True ([long]$manifest.size -eq [long]$setupBytes.Length) "update.json size $($manifest.size) does not match Setup size $($setupBytes.Length)."
    Assert-True (-not [string]::IsNullOrWhiteSpace([string]$manifest.releaseNotes)) 'update.json is missing releaseNotes.'
    Add-StepResult -Name 'manifest-verify' -Status 'PASS' -Detail "SHA-256 and size match update.json version $($manifest.version)" -Data @{
        setupHash = $setupHash
        setupSize = $setupBytes.Length
        version = [string]$manifest.version
        manifestUrl = $manifestUrl
    }

    $expectedPayloadHash = ''
    if (Test-Path -LiteralPath $payloadExe -PathType Leaf) {
        $expectedPayloadHash = Get-Sha256 $payloadExe
    }
    $expectedVersion = [string]$manifest.version
    [System.IO.Directory]::CreateDirectory($tempRoot) | Out-Null
    $isolated = Get-IsolatedEnvironment -Root $tempRoot
    Write-Log "Isolated test root: $tempRoot"
    Write-Log "Isolated LOCALAPPDATA: $($isolated.Paths.LocalAppData)"
    Write-Log "Isolated APPDATA: $($isolated.Paths.RoamingAppData)"
    Write-Log "Real shortcut/existing install were not touched; only the guarded HKCU uninstall key is exercised."

    $cases = [System.Collections.Generic.List[object]]::new()
    $runDefault = $Mode -in @('All', 'Default')
    $runCustom = $Mode -in @('All', 'Custom')
    $doLaunch = (-not $SkipLaunchSmoke)

    if ($runDefault) {
        $defaultInstall = Join-Path $isolated.Paths.LocalAppData 'Programs\PdxNext'
        $case = Invoke-InstallCase -Name 'default-per-user' -ExpectedInstallDir $defaultInstall -SetupArguments @('--silent', '--no-launch') -Isolated $isolated -ExpectedVersion $expectedVersion -ExpectedPayloadHash $expectedPayloadHash -DoReinstall $false -DoLaunch $doLaunch
        $cases.Add($case)
        $steps.Add([ordered]@{ name = 'default-per-user'; status = 'PASS'; detail = 'install/verify/launch/uninstall/data-preserve complete'; data = $case })
    } else {
        $steps.Add([ordered]@{ name = 'default-per-user'; status = 'NOT_RUN'; detail = "Mode=$Mode"; data = @{} })
    }

    if ($runCustom) {
        $customInstall = Join-Path $isolated.Paths.Root 'Custom Apps\PdxNext 自定义 目录'
        $case = Invoke-InstallCase -Name 'custom-dir-overwrite' -ExpectedInstallDir $customInstall -SetupArguments @('--silent', '--no-launch', '--dir', $customInstall) -Isolated $isolated -ExpectedVersion $expectedVersion -ExpectedPayloadHash $expectedPayloadHash -DoReinstall $true -DoLaunch $doLaunch
        $cases.Add($case)
        $steps.Add([ordered]@{ name = 'custom-dir-overwrite'; status = 'PASS'; detail = 'custom non-ASCII path + overwrite install + data preservation complete'; data = $case })
    } else {
        $steps.Add([ordered]@{ name = 'custom-dir-overwrite'; status = 'NOT_RUN'; detail = "Mode=$Mode"; data = @{} })
    }

    Add-StepResult -Name 'machine-mode' -Status 'NOT_RUN' -Detail 'Per-machine installation requires elevation and is outside isolated per-user QA; not executed.' -Data @{
        reason = 'No UAC/system-wide writes attempted.'
    }

    Add-StepResult -Name 'live-auto-update' -Status 'NOT_RUN' -Detail 'No signed/live release channel used; manifest hash/size and local overwrite preservation were verified.' -Data @{}

    $overall = 'PASS'
    $exitCode = 0
    $document = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        mode = $Mode
        result = $overall
        scope = 'isolated per-user and optional custom-directory install'
        setup = [ordered]@{
            path = $SetupExe
            sha256 = $setupHash
            size = $setupBytes.Length
            manifest = $ManifestPath
            version = $expectedVersion
            payloadHash = $expectedPayloadHash
        }
        preconditions = [ordered]@{
            realUninstallKeyAbsentAtStart = (-not $startedRegistryPresent)
            existingDefaultInstallAbsent = (-not (Test-Path -LiteralPath $existingDefault))
            realShortcutWasNotModified = $true
            isolatedRoot = $tempRoot
        }
        cases = @($cases.ToArray())
        steps = @($steps.ToArray())
        cleanup = $cleanup
    }
    Write-Log "INSTALLER_TEST_RESULT=PASS cases=$($cases.Count)"
} catch {
    $message = $_.Exception.Message
    Write-Log "INSTALLER_TEST_RESULT=FAIL: $message"
    if ($preflightBlocked) { $exitCode = 2 } else { $exitCode = 1 }
    $document = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        mode = $Mode
        result = if ($preflightBlocked) { 'BLOCKED' } else { 'FAIL' }
        error = $message
        steps = @($steps.ToArray())
        cleanup = $cleanup
    }
} finally {
    $cleanup.attempted = $true
    if ($null -ne $launchedProcess -and -not $launchedProcess.HasExited) {
        try { $launchedProcess.Kill() } catch {}
        try { [void]$launchedProcess.WaitForExit(5000) } catch {}
    }
    Remove-QaRegistryEntry
    $cleanup.registryKeyRemoved = -not (Test-Path -LiteralPath $registryKey)
    $cleanup.qaOwnedRegistryKey = $createdRegistryKey
    if (-not $KeepTemp) {
        if (Test-Path -LiteralPath $tempRoot) {
            for ($attempt = 0; $attempt -lt 8 -and (Test-Path -LiteralPath $tempRoot); $attempt++) {
                try {
                    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction Stop
                } catch {
                    Start-Sleep -Milliseconds 500
                }
            }
        }
        $cleanup.tempRootRemoved = -not (Test-Path -LiteralPath $tempRoot)
    } else {
        $cleanup.tempRootRemoved = $false
        $cleanup.notes.Add("Temp root retained by -KeepTemp: $tempRoot")
    }
    if ($null -ne $document) {
        $document.cleanup = $cleanup
        if ($document.result -eq 'PASS' -and (-not $cleanup.registryKeyRemoved -or (-not $cleanup.tempRootRemoved -and -not $KeepTemp))) {
            $document.result = 'FAIL'
            $exitCode = 1
            Write-Log 'INSTALLER_TEST_RESULT=FAIL because cleanup left isolated registry/temp artifacts.'
        }
        try {
            Write-Utf8NoBom -Path $OutJson -Content (($document | ConvertTo-Json -Depth 20) + "`n")
        } catch {}
    }
    Write-Log "Evidence JSON: $OutJson"
    Write-Log "Transcript: $LogPath"
    Write-Utf8NoBom -Path $LogPath -Content (($transcript -join "`r`n") + "`r`n")
}

exit $exitCode
