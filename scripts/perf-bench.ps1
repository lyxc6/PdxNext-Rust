param(
    [string]$RustExe = (Join-Path $PSScriptRoot '..\target\release\pdxnext-rust.exe'),
    [string]$WinUiExe = (Join-Path $PSScriptRoot '..\..\paradox启动器\dist\PdxNext\PdxLauncher.App.exe'),
    [string]$OutDir = (Join-Path $PSScriptRoot '..\evidence\perf'),
    [int]$Runs = 1,
    [int]$TimeoutSeconds = 45,
    [string]$RustSelectedGameId = 'ck3',
    [string]$WinUiLastGameId = 'ck3',
    [string]$WinUiLastGameInstallRoot = '',
    [int]$NavClicks = 0,
    [int]$NavY = 0,
    [switch]$IncludeWinUi,
    [switch]$SkipRustNav,
    [switch]$AllowRunningApps,
    [switch]$KeepTemp
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$RustExe = [System.IO.Path]::GetFullPath($RustExe)
$WinUiExe = [System.IO.Path]::GetFullPath($WinUiExe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
$rawDir = Join-Path $OutDir 'raw'
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-perf-' + [guid]::NewGuid().ToString('N'))
$windowClass = 'Zed::Window'
$winUiClass = 'WinUIDesktopWin32WindowClass'
$captureErrors = [System.Collections.Generic.List[string]]::new()

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    $directory = [System.IO.Path]::GetDirectoryName($Path)
    if (-not [string]::IsNullOrWhiteSpace($directory)) {
        [System.IO.Directory]::CreateDirectory($directory) | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Write-Log {
    param([string]$Message)
    $line = "[{0}] {1}" -f (Get-Date).ToUniversalTime().ToString('HH:mm:ss.fffZ'), $Message
    Write-Host $line
    $captureErrors.Add($line)
}

if (-not ('PdxNext.PerfWindows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace PdxNext {
    public static class PerfWindows {
        public sealed class WindowInfo {
            public IntPtr Handle;
            public string ClassName;
            public string Title;
            public int Left;
            public int Top;
            public int Width;
            public int Height;
            public bool Visible;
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

        [StructLayout(LayoutKind.Sequential)]
        private struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

        [DllImport("user32.dll")]
        private static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);

        [DllImport("user32.dll")]
        private static extern bool PostMessageW(IntPtr hWnd, uint message, IntPtr wParam, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);

        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool BringWindowToTop(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int command);

        public static void EnablePerMonitorDpiAwareness() {
            try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch {}
        }

        public static List<WindowInfo> ListVisible(uint processId) {
            List<WindowInfo> result = new List<WindowInfo>();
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
                    if (copied > 0) { title = titleBuffer.ToString(0, copied); }
                }
                RECT rect;
                GetWindowRect(hWnd, out rect);
                result.Add(new WindowInfo {
                    Handle = hWnd,
                    ClassName = classLength > 0 ? className.ToString(0, classLength) : "",
                    Title = title,
                    Left = rect.Left,
                    Top = rect.Top,
                    Width = rect.Right - rect.Left,
                    Height = rect.Bottom - rect.Top,
                    Visible = true
                });
                return true;
            }, IntPtr.Zero);
            return result;
        }

        public static WindowInfo FindVisibleClass(uint processId, string wantedClass) {
            foreach (WindowInfo window in ListVisible(processId)) {
                if (String.Equals(window.ClassName, wantedClass, StringComparison.Ordinal)) {
                    return window;
                }
            }
            return null;
        }

        public static WindowInfo FindVisibleTitleContains(uint processId, string text) {
            foreach (WindowInfo window in ListVisible(processId)) {
                if (window.Title.IndexOf(text, StringComparison.OrdinalIgnoreCase) >= 0) {
                    return window;
                }
            }
            return null;
        }

        public static void Focus(IntPtr handle) {
            ShowWindow(handle, 9);
            BringWindowToTop(handle);
            SetForegroundWindow(handle);
        }

        public static bool Close(IntPtr handle) {
            return PostMessageW(handle, 0x0010, IntPtr.Zero, IntPtr.Zero);
        }
    }
}
'@
}

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw "ASSERTION FAILED: $Message" }
}

function New-IsolatedEnvironment {
    param([string]$Name)
    $root = Join-Path $tempRoot $Name
    [System.IO.Directory]::CreateDirectory($root) | Out-Null
    return @{
        root = $root
        temp = (Join-Path $root 'temp')
        local = (Join-Path $root 'LocalAppData')
        roaming = (Join-Path $root 'AppData')
    }
}

function Get-ProcessEnvironment {
    param([hashtable]$Isolated)
    $environment = @{}
    foreach ($name in @('PATH', 'PATHEXT', 'SystemRoot', 'WINDIR', 'USERPROFILE', 'ComSpec', 'NUMBER_OF_PROCESSORS')) {
        $value = [System.Environment]::GetEnvironmentVariable($name)
        if (-not [string]::IsNullOrWhiteSpace($value)) { $environment[$name] = $value }
    }
    $environment['TEMP'] = $Isolated.temp
    $environment['TMP'] = $Isolated.temp
    $environment['LOCALAPPDATA'] = $Isolated.local
    $environment['APPDATA'] = $Isolated.roaming
    $environment['PDXNEXT_DATA_ROOT'] = (Join-Path $Isolated.root 'rust-data')
    foreach ($path in @($Isolated.temp, $Isolated.local, $Isolated.roaming, $environment['PDXNEXT_DATA_ROOT'])) {
        [System.IO.Directory]::CreateDirectory($path) | Out-Null
    }
    return $environment
}

function Seed-RustSettings {
    param([hashtable]$Isolated)
    $path = Join-Path (Get-EnvValue -Environment (Get-ProcessEnvironment -Isolated $Isolated) -Name 'PDXNEXT_DATA_ROOT') 'settings.json'
    $settings = [ordered]@{
        language = 'zh-CN'
        theme = 'midnight'
        selected_game_id = $RustSelectedGameId
        last_route = 'home'
        compact_lists = $true
        auto_check_updates = $false
        online_images_enabled = $false
        proxy_mode = 'direct'
        translation_engine = 'off'
        mcp_enabled = $false
        startup_logging = $true
    }
    Write-Utf8NoBom -Path $path -Content (($settings | ConvertTo-Json -Depth 8) + "`n")
}

function Get-EnvValue {
    param([hashtable]$Environment, [string]$Name)
    if ($Environment.Contains($Name)) { return [string]$Environment[$Name] }
    return ''
}

function Get-Monitors {
    Add-Type -AssemblyName System.Windows.Forms
    $screens = @([System.Windows.Forms.Screen]::AllScreens)
    $primary = $screens | Where-Object { $_.Primary } | Select-Object -First 1
    if ($null -eq $primary) { $primary = $screens[0] }
    $dpi = [int][System.Windows.Forms.Screen]::PrimaryScreen.GetDpi([System.Windows.Forms.DpiType]::Dpi)
    return @{
        virtualResolution = [string](($screens | ForEach-Object { "$($_.Bounds.Width)x$($_.Bounds.Height)@$($_.Bounds.X),$($_.Bounds.Y)" }) -join '; ')
        primaryResolution = "$($primary.Bounds.Width)x$($primary.Bounds.Height)"
        primaryDpi = $dpi
        primaryScalePercent = [math]::Round($dpi / 96.0 * 100)
        monitorCount = $screens.Count
        refreshRateHz = $null
        refreshRateNote = 'Get-CimInstance/Win32_VideoController refresh query unavailable in this session'
    }
    $deviceName = $primary.DeviceName
    if ($deviceName -match '\\Display1$') {
        $deviceName = $deviceName -replace '\\Display1$',''
    }
    try {
        $maxRefresh = Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop |
            ForEach-Object { $_.CurrentRefreshRate } |
            Where-Object { $_ -is [double] -and $_ -gt 0 } |
            Measure-Object -Maximum
        if ($null -ne $maxRefresh -and $null -ne $maxRefresh.Maximum) {
            return @{
                virtualResolution = [string](($screens | ForEach-Object { "$($_.Bounds.Width)x$($_.Bounds.Height)@$($_.Bounds.X),$($_.Bounds.Y)" }) -join '; ')
                primaryResolution = "$($primary.Bounds.Width)x$($primary.Bounds.Height)"
                primaryDpi = $dpi
                primaryScalePercent = [math]::Round($dpi / 96.0 * 100)
                monitorCount = $screens.Count
                refreshRateHz = $maxRefresh.Maximum
                refreshRateNote = 'Win32_VideoController.CurrentRefreshRate maximum'
            }
        }
    } catch {}
}

function Measure-ColdStart {
    param(
        [string]$Name,
        [string]$Exe,
        [string[]]$Arguments,
        [hashtable]$Environment,
        [string]$WindowClass,
        [string]$TitleContains,
        [int]$TimeoutSeconds,
        [string]$EvidencePrefix
    )
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Exe
    foreach ($argument in $Arguments) { [void]$startInfo.ArgumentList.Add($argument) }
    foreach ($entry in $Environment.GetEnumerator()) {
        $startInfo.Environment[$entry.Key] = [string]$entry.Value
    }
    $startInfo.UseShellExecute = $false
    $startInfo.WorkingDirectory = Split-Path -Parent $Exe
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$process.Start()
    $window = $null
    $readyMs = $null
    try {
        $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
        while ((Get-Date) -lt $deadline) {
            if ($process.HasExited) {
                throw "$Name exited before a visible window appeared (exit $($process.ExitCode)). Visible: $([string]([PdxNext.PerfWindows]::ListVisible([uint32]$process.Id) | ForEach-Object { "$($_.ClassName):$($_.Title)" }))"
            }
            if (-not [string]::IsNullOrWhiteSpace($TitleContains)) {
                $window = [PdxNext.PerfWindows]::FindVisibleTitleContains([uint32]$process.Id, $TitleContains)
            } else {
                $window = [PdxNext.PerfWindows]::FindVisibleClass([uint32]$process.Id, $WindowClass)
            }
            if ($null -ne $window -and -not [string]::IsNullOrWhiteSpace($window.Title)) { break }
            Start-Sleep -Milliseconds 25
        }
        if ($null -eq $window) {
            throw "$Name timed out waiting for a titled visible window. Visible: $([string]([PdxNext.PerfWindows]::ListVisible([uint32]$process.Id) | ForEach-Object { "$($_.ClassName):$($_.Title)" }))"
        }
        $readyMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 1)
        Start-Sleep -Milliseconds 500
        Assert-True (-not $process.HasExited) "$Name exited within 500 ms of window visibility (exit $($process.ExitCode))."
        $screenshot = Join-Path $rawDir "$EvidencePrefix-window.png"
        try {
            & winapp ui screenshot -a ([string]$process.Id) --output $screenshot --json | Out-Host
        } catch {
            Write-Log ("Screenshot failed for {0}: {1}" -f $Name, $_.Exception.Message)
        }
        return [ordered]@{
            ok = $true
            name = $Name
            executable = $Exe
            arguments = $Arguments
            pid = $process.Id
            coldStartVisibleMs = $readyMs
            windowClass = $window.ClassName
            windowTitle = $window.Title
            windowBounds = [ordered]@{
                left = $window.Left
                top = $window.Top
                width = $window.Width
                height = $window.Height
            }
            screenshot = if (Test-Path -LiteralPath $screenshot) { $screenshot } else { $null }
            process = $process
            environment = $Environment
        }
    } catch {
        $message = $_.Exception.Message
        Write-Log "$Name cold-start capture failed: $message"
        return [ordered]@{ ok = $false; name = $Name; error = $message; process = $process }
    }
}

function Close-MeasuredProcess {
    param($Measurement)
    if ($null -eq $Measurement -or $null -eq $Measurement.process) { return }
    $process = $Measurement.process
    try {
        if (-not $process.HasExited) {
            $windows = @([PdxNext.PerfWindows]::ListVisible([uint32]$process.Id))
            $closed = $false
            foreach ($window in $windows) {
                if ([PdxNext.PerfWindows]::Close($window.Handle)) { $closed = $true; break }
            }
            if (-not $closed) { $process.CloseMainWindow() | Out-Null }
            if (-not $process.WaitForExit(15000)) {
                $process.Kill()
                [void]$process.WaitForExit(5000)
                $Measurement['forcedKill'] = $true
            }
            $Measurement['exitCode'] = $process.ExitCode
        }
    } catch {
        Write-Log "Close failed for $($Measurement.name): $($_.Exception.Message)"
    } finally {
        try { $process.Dispose() } catch {}
        $Measurement['process'] = $null
    }
}

function Measure-RustNavigation {
    param($Measurement, [int]$Clicks, [int]$ClientY)
    if ($Clicks -le 0 -or $ClientY -le 0) {
        return [ordered]@{ status = 'NOT_RUN'; reason = 'NavClicks/NavY were not supplied; sidebar coordinates are not stable across UI redesigns.' }
    }
    if ($null -eq $Measurement -or $null -eq $Measurement.process -or $Measurement.process.HasExited) {
        return [ordered]@{ status = 'NOT_RUN'; reason = 'Rust process is not running.' }
    }
    $hwnd = $null
    foreach ($window in [PdxNext.PerfWindows]::ListVisible([uint32]$Measurement.process.Id)) {
        if ($window.ClassName -eq $windowClass) { $hwnd = $window.Handle; break }
    }
    if ($null -eq $hwnd) { return [ordered]@{ status = 'NOT_RUN'; reason = 'Rust Zed::Window handle not found.' } }
    [PdxNext.PerfWindows]::Focus($hwnd)
    Start-Sleep -Milliseconds 150
    $samples = [System.Collections.Generic.List[object]]::new()
    for ($index = 1; $index -le $Clicks; $index++) {
        try {
            & winapp ui click --at "175,$ClientY" -w ([string]($hwnd.ToInt64())) --json | Out-Host
        } catch {
            Write-Log "winapp click failed: $($_.Exception.Message)"
        }
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        $screenshot = Join-Path $rawDir ("rust-nav-{0}-{1}.png" -f $index, ([guid]::NewGuid().ToString('N').Substring(0,6)))
        & winapp ui screenshot -a ([string]$Measurement.process.Id) --output $screenshot --json | Out-Host
        $watch.Stop()
        $samples.Add([ordered]@{
            clickIndex = $index
            clickClient = "175,$ClientY"
            clickToScreenshotCompleteMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 1)
            screenshot = $screenshot
        })
    }
    return [ordered]@{
        status = 'OBSERVED_UNCALIBRATED'
        method = 'winapp ui click -> screenshot round-trip; includes screenshot/encode latency and is NOT frame time'
        samples = @($samples.ToArray())
        note = 'Calibrate sidebar client Y against the redesigned UI before treating these as navigation latencies.'
    }
}

function Get-PresentMonAvailability {
    $commands = @('PresentMon', 'PresentMon64', 'winapp')
    $found = @()
    foreach ($command in $commands) {
        $item = Get-Command $command -ErrorAction SilentlyContinue
        if ($null -ne $item) { $found += [string]$item.Source }
    }
    return [ordered]@{
        presentMonExecutable = @($found | Where-Object { $_ -match 'PresentMon' })
        winappPerfCli = @($found | Where-Object { $_ -match 'winapp' })
        frameMetricsMeasured = $false
        note = 'No PresentMon executable found; winapp perf captures WinUI ETW frames but not comparable GPUI presents. Frame metrics are UNKNOWN.'
    }
}

$overall = 'UNKNOWN'
$exitCode = 0
$result = $null
$rustMeasurement = $null
$winUiMeasurement = $null

try {
    [System.IO.Directory]::CreateDirectory($rawDir) | Out-Null
    [PdxNext.PerfWindows]::EnablePerMonitorDpiAwareness()
    Write-Log "Repository: $repoRoot"
    Write-Log "Evidence: $OutDir"
    Write-Log "Rust executable: $RustExe"
    Write-Log "WinUI executable: $WinUiExe"

    $running = @(Get-Process -Name 'pdxnext-rust','PdxLauncher.App' -ErrorAction SilentlyContinue)
    if ($running.Count -gt 0 -and -not $AllowRunningApps) {
        throw "Running app windows detected; close them or pass -AllowRunningApps only with lead coordination. PIDs: $(($running | ForEach-Object { "$($_.ProcessName):$($_.Id)" }) -join ', ')"
    }
    Assert-True (Test-Path -LiteralPath $RustExe -PathType Leaf) "Rust release executable missing: $RustExe"
    if ($IncludeWinUi) {
        Assert-True (Test-Path -LiteralPath $WinUiExe -PathType Leaf) "WinUI executable missing: $WinUiExe"
    }

    $rustIsolated = New-IsolatedEnvironment -Name 'rust'
    $rustEnv = Get-ProcessEnvironment -Isolated $rustIsolated
    Seed-RustSettings -Isolated $rustIsolated
    $rustRuns = [System.Collections.Generic.List[object]]::new()
    for ($index = 1; $index -le $Runs; $index++) {
        $measurement = Measure-ColdStart -Name "rust-run-$index" -Exe $RustExe -Arguments @() -Environment $rustEnv -WindowClass $windowClass -TitleContains '' -TimeoutSeconds $TimeoutSeconds -EvidencePrefix ("rust-{0}" -f $index)
        $nav = [ordered]@{ status = 'NOT_RUN'; reason = 'Skipped by -SkipRustNav.' }
        if ($SkipRustNav) {
            # keep explicit marker
        } elseif ($measurement.ok) {
            $nav = Measure-RustNavigation -Measurement $measurement -Clicks $NavClicks -ClientY $NavY
        }
        $measurement['navigation'] = $nav
        Close-MeasuredProcess -Measurement $measurement
        $rustRuns.Add($measurement)
    }

    $winUiRuns = [System.Collections.Generic.List[object]]::new()
    if ($IncludeWinUi) {
        $winUiRoot = Join-Path $tempRoot 'winui-portable'
        [System.IO.Directory]::CreateDirectory($winUiRoot) | Out-Null
        try {
            Copy-Item -LiteralPath $WinUiExe -Destination (Join-Path $winUiRoot 'PdxLauncher.App.exe') -Force
        } catch {
            Write-Log "WinUI copy failed: $($_.Exception.Message)"
        }
        $winUiData = Join-Path $tempRoot 'winui-data'
        [System.IO.Directory]::CreateDirectory($winUiData) | Out-Null
        $overridePath = Join-Path $winUiRoot 'data-root.txt'
        Write-Utf8NoBom -Path $overridePath -Content ($winUiData + "`n")
        if (-not [string]::IsNullOrWhiteSpace($WinUiLastGameId)) {
            try {
                $dbPath = Join-Path $winUiData 'pdxnext.sqlite'
                $sqlite = Get-Command sqlite3 -ErrorAction Stop
                $escapedId = $WinUiLastGameId -replace "'", "''"
                $escapedRoot = $WinUiLastGameInstallRoot -replace "'", "''"
                & $sqlite.Source $dbPath "CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY, json TEXT NOT NULL, updatedAt INTEGER NOT NULL); DELETE FROM settings; INSERT INTO settings (id,json,updatedAt) VALUES (1, '{\"lastGameId\":\"$escapedId\",\"lastGameInstallRoot\":\"$escapedRoot\",\"autoCheckUpdates\":false,\"translateEnabled\":false,\"newsFeedEnabled\":false}', strftime('%s','now'));" | Out-Null
            } catch {
                Write-Log "Could not seed WinUI SQLite settings: $($_.Exception.Message)"
            }
        }
        $winUiIsolated = New-IsolatedEnvironment -Name 'winui'
        $winUiEnv = Get-ProcessEnvironment -Isolated $winUiIsolated
        $winUiPortableExe = Join-Path $winUiRoot 'PdxLauncher.App.exe'
        for ($index = 1; $index -le $Runs; $index++) {
            $measurement = Measure-ColdStart -Name "winui-run-$index" -Exe $winUiPortableExe -Arguments @() -Environment $winUiEnv -WindowClass $winUiClass -TitleContains 'PdxNext' -TimeoutSeconds $TimeoutSeconds -EvidencePrefix ("winui-{0}" -f $index)
            $measurement['navigation'] = [ordered]@{ status = 'NOT_RUN'; reason = 'WinUI navigation automation intentionally deferred until the Rust UI freeze is announced.' }
            Close-MeasuredProcess -Measurement $measurement
            $winUiRuns.Add($measurement)
        }
    }

    $presentMon = Get-PresentMonAvailability
    $result = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        status = 'DEFERRED_GUI_RUN'
        method = 'cold start to first titled visible top-level window; no GPU frame capture'
        environment = [ordered]@{
            repoRoot = $repoRoot
            windowsBuild = [System.Environment]::OSVersion.VersionString
            display = Get-Monitors
            presentMon = $presentMon
            baselineBudgets = if ($env:PDXNEXT_LEGACY_REPO) { Join-Path $env:PDXNEXT_LEGACY_REPO 'scripts\perf-budgets.json' } else { $null }
        }
        configuration = [ordered]@{
            runsPerApp = $Runs
            rustSelectedGameId = $RustSelectedGameId
            winUiLastGameId = $WinUiLastGameId
            navClicks = $NavClicks
            navClientY = $NavY
            winUiIncluded = [bool]$IncludeWinUi
            isolatedTempRoot = $tempRoot
        }
        rust = @($rustRuns.ToArray())
        winui = @($winUiRuns.ToArray())
        budgets = [ordered]@{
            navMaxFrameMs = 500
            navCoreTargetMs = 200
            scrollP95FrameMs = 33.3
            generateItemsMaxMs = 150
            gcSuspensionMaxMs = 20
            note = 'Historical WinUI baseline from perf-budgets.json; not a Rust runtime gate until comparable frame capture exists.'
        }
        gates = [ordered]@{
            coldStart = [ordered]@{ status = [string](if (@($rustRuns | Where-Object ok).Count -gt 0) { 'OBSERVED' } else { 'UNKNOWN' }) }
            firstLevelNav = [ordered]@{ status = [string](if ($SkipRustNav) { 'NOT_RUN' } elseif ($NavClicks -le 0 -or $NavY -le 0) { 'UNKNOWN' } else { 'OBSERVED_UNCALIBRATED' }) }
            scrollP95FrameMs = [ordered]@{ status = 'UNKNOWN'; reason = 'PresentMon/XAML ETW frame parity unavailable for GPUI.' }
            searchLatency = [ordered]@{ status = 'UNKNOWN'; reason = 'No stable automated keyboard/search harness in this run.' }
        }
        PERF_RESULT = 'UNKNOWN'
        notes = @($captureErrors.ToArray())
    }
    Write-Utf8NoBom -Path (Join-Path $OutDir 'raw-cold-start.json') -Content (($result | ConvertTo-Json -Depth 20) + "`n")
    Write-Log "PERF_RESULT=UNKNOWN (raw evidence collected; frame metrics not comparable)"
    $exitCode = 0
} catch {
    $message = $_.Exception.Message
    Write-Log "PERF_RESULT=UNKNOWN: $message"
    $result = [ordered]@{ schemaVersion = 1; capturedUtc = (Get-Date).ToUniversalTime().ToString('o'); PERF_RESULT = 'UNKNOWN'; error = $message }
    $exitCode = 1
} finally {
    if ($null -ne $rustMeasurement) { Close-MeasuredProcess -Measurement $rustMeasurement }
    if ($null -ne $winUiMeasurement) { Close-MeasuredProcess -Measurement $winUiMeasurement }
    if (-not $KeepTemp -and (Test-Path -LiteralPath $tempRoot)) {
        $fullTemp = [System.IO.Path]::GetFullPath($tempRoot)
        $systemTemp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
        if ($fullTemp.StartsWith($systemTemp, [System.StringComparison]::OrdinalIgnoreCase) -and (Split-Path -Leaf $fullTemp).StartsWith('pdxnext-perf-')) {
            try { Remove-Item -LiteralPath $fullTemp -Recurse -Force } catch {}
        }
    }
    if ($null -ne $result) {
        try {
            Write-Utf8NoBom -Path (Join-Path $OutDir 'raw-cold-start.json') -Content (($result | ConvertTo-Json -Depth 20) + "`n")
        } catch {}
    }
}

exit $exitCode
