param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\pdxnext-rust.exe'),
    [Alias('Args')]
    [string]$Arguments = '--demo',
    [int]$TimeoutSeconds = 30,
    [switch]$Json
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not ('PdxNext.NativeWindows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace PdxNext {
    public static class NativeWindows {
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

$exePath = [System.IO.Path]::GetFullPath($Exe)
if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
    throw "Executable not found: $exePath"
}

$argText = $Arguments.Trim()
$userDirMatch = [regex]::Match(
    $argText,
    '--user-dir\s+(?:"([^"]+)"|''([^'']+)''|(\S+))'
)

$tempRoot = $null
$configPath = $null
if ($userDirMatch.Success) {
    $mode = 'user-dir'
    $modeDir = if ($userDirMatch.Groups[1].Success) {
        $userDirMatch.Groups[1].Value
    } elseif ($userDirMatch.Groups[2].Success) {
        $userDirMatch.Groups[2].Value
    } else {
        $userDirMatch.Groups[3].Value
    }
    $userDir = [System.IO.Path]::GetFullPath($modeDir)
    if (-not (Test-Path -LiteralPath $userDir -PathType Container)) {
        throw "User directory not found: $userDir"
    }
} else {
    $mode = 'demo'
    $tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-demo-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tempRoot -Force | Out-Null
    $userDir = Join-Path $tempRoot 'pdxnext-rust-demo'
}
$configPath = Join-Path $userDir 'dlc_load.json'

$startInfo = [System.Diagnostics.ProcessStartInfo]::new($exePath, $Arguments)
$startInfo.UseShellExecute = $false
$startInfo.WorkingDirectory = [System.IO.Path]::GetDirectoryName($exePath)
if ($mode -eq 'demo') {
    $startInfo.Environment['TEMP'] = $tempRoot
    $startInfo.Environment['TMP'] = $tempRoot
}

$process = [System.Diagnostics.Process]::new()
$process.StartInfo = $startInfo
$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
$null = $process.Start()
$windowHandle = [IntPtr]::Zero
$windowTitle = ''
$windowOpenedMs = $null
$closeSent = $false
$exitCode = $null
$result = 'FAIL'

try {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $window = $null
    while ((Get-Date) -lt $deadline) {
        if ($process.HasExited) {
            $earlyCode = $process.ExitCode
            throw "Process exited before a visible Zed::Window appeared (exit code $earlyCode). Visible windows: $([PdxNext.NativeWindows]::DescribeVisible([uint32]$process.Id))"
        }
        $window = [PdxNext.NativeWindows]::FindVisibleClass([uint32]$process.Id, 'Zed::Window')
        if ($null -ne $window -and -not [string]::IsNullOrWhiteSpace($window.Title)) {
            break
        }
        Start-Sleep -Milliseconds 100
    }

    if ($null -eq $window -or [string]::IsNullOrWhiteSpace($window.Title)) {
        throw "Timed out waiting for visible Zed::Window with a non-empty title. Visible windows: $([PdxNext.NativeWindows]::DescribeVisible([uint32]$process.Id))"
    }

    $windowOpenedMs = [math]::Round($stopwatch.Elapsed.TotalMilliseconds, 1)
    $windowHandle = $window.Handle
    $windowTitle = $window.Title

    # Confirm the process stays alive after the titled window becomes visible.
    Start-Sleep -Milliseconds 500
    if ($process.HasExited) {
        throw "Process exited after window appeared (exit code $($process.ExitCode))."
    }

    $closeSent = [PdxNext.NativeWindows]::PostMessageW(
        $windowHandle,
        0x0010,
        [IntPtr]::Zero,
        [IntPtr]::Zero
    )
    if (-not $closeSent) {
        throw 'PostMessageW(WM_CLOSE) failed for the detected Zed::Window.'
    }

    if (-not $process.WaitForExit(15000)) {
        throw 'Process did not exit within 15 seconds after WM_CLOSE.'
    }
    $exitCode = $process.ExitCode
    if ($exitCode -ne 0) {
        throw "Process exited with non-zero code $exitCode after WM_CLOSE."
    }

    $result = 'PASS'
    $summary = [ordered]@{
        timestamp_utc = (Get-Date).ToUniversalTime().ToString('o')
        executable = $exePath
        arguments = $Arguments
        mode = $mode
        user_dir = $userDir
        temp_root = $tempRoot
        config_path = $configPath
        config_present_after_exit = (Test-Path -LiteralPath $configPath -PathType Leaf)
        pid = $process.Id
        window_class = 'Zed::Window'
        window_handle = ('0x{0:X}' -f $windowHandle.ToInt64())
        window_title = $windowTitle
        window_opened_ms = $windowOpenedMs
        stayed_alive_500ms = $true
        wm_close_sent = $closeSent
        process_exited = $true
        exit_code = $exitCode
        result = $result
    }

    if ($Json) {
        $summary | ConvertTo-Json -Depth 5
    } else {
        [pscustomobject]$summary | Format-List
    }
} finally {
    if ($null -ne $process) {
        if (-not $process.HasExited) {
            Write-Warning "Process $($process.Id) is still running; terminating for cleanup."
            try {
                $process.Kill()
                $null = $process.WaitForExit(5000)
            } catch {
                Write-Warning "Cleanup kill failed: $($_.Exception.Message)"
            }
        }
        $process.Dispose()
    }
}
