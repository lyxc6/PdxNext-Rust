# Launch the Release GUI with an isolated data root, capture its window with
# PrintWindow, then stop only the process this script started.
param(
    [string]$Exe = "target\release\pdxnext-rust.exe",
    [string]$DataRoot = "local-artifacts\ui-smoke",
    [string]$Out = "evidence\screenshots\ui-spec",
    [switch]$Keep
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $DataRoot, $Out | Out-Null
$proc = Start-Process -FilePath $Exe -ArgumentList @("--data-root", $DataRoot) -PassThru
try {
    $deadline = (Get-Date).AddSeconds(30)
    $handle = [IntPtr]::Zero
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $proc.Refresh()
        if ($proc.HasExited) { throw "app exited early with $($proc.ExitCode)" }
        if ($proc.MainWindowHandle -ne 0) { $handle = $proc.MainWindowHandle; break }
    }
    if ($handle -eq [IntPtr]::Zero) { throw "no main window within 30s" }
    Start-Sleep -Seconds 3

    Add-Type -AssemblyName System.Drawing
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int Left, Top, Right, Bottom; }
public static class WinCap {
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
}
"@
    $rect = New-Object RECT
    [WinCap]::GetWindowRect($handle, [ref]$rect) | Out-Null
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    if ($width -le 0 -or $height -le 0) { throw "empty window rect $width x $height" }

    $bitmap = New-Object System.Drawing.Bitmap($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    # PW_RENDERFULLCONTENT renders GPUI's DirectX surface.
    [WinCap]::PrintWindow($handle, $hdc, 2) | Out-Null
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()

    $path = Join-Path $Out ("MAINLINE-HOME-{0:yyyyMMdd-HHmmss}.png" -f (Get-Date))
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Output "saved $path ($width x $height) pid=$($proc.Id)"
}
finally {
    if ($Keep) {
        Write-Output "kept pid=$($proc.Id)"
    }
    elseif (-not $proc.HasExited) {
        Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue
    }
}
