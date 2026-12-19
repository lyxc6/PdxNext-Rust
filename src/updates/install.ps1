$ErrorActionPreference = 'Stop'
$job = $env:PDXNEXT_UPDATE_JOB
$exe = $env:PDXNEXT_UPDATE_EXE
$package = $env:PDXNEXT_UPDATE_PACKAGE
$data = $env:PDXNEXT_UPDATE_DATA
$updates = Join-Path $data 'updates'
$result = Join-Path $updates 'last-install.txt'
$machine = $env:PDXNEXT_UPDATE_MACHINE -eq '1'
$backup = Join-Path $job 'previous.exe'
$restart = $false
$startedSetup = $false
$message = 'ok'
# Windows releases this lock even when the helper is terminated.
$lock = [IO.File]::Open((Join-Path $updates 'installer.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
try {
    $parent = Get-Process -Id ([int]$env:PDXNEXT_UPDATE_PID)
    $null = $parent.Handle
    [IO.File]::WriteAllText((Join-Path $job 'installer-ready'), '')
    if (!$parent.WaitForExit(30000)) {
        throw 'PdxNext did not exit within 30 seconds.'
    }
    $restart = $true
    if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ne $env:PDXNEXT_UPDATE_SHA256) {
        throw 'The downloaded installer changed after verification.'
    }
    $directory = Split-Path -LiteralPath $exe
    $target = Join-Path $directory 'pdxnext-rust.exe'
    if (Test-Path -LiteralPath $target -PathType Leaf) {
        Copy-Item -LiteralPath $target -Destination $backup
    }
    $setupArgs = @('--silent', '--no-launch', '--dir', ('"' + $directory + '"'))
    $options = @{ FilePath = $package; Wait = $true; PassThru = $true }
    if ($machine) {
        $setupArgs += '--machine'
        $options.Verb = 'RunAs'
    } else {
        $options.WindowStyle = 'Hidden'
    }
    $startedSetup = $true
    $setup = Start-Process @options -ArgumentList $setupArgs
    if ($setup.ExitCode -ne 0) { throw "Installer exit code $($setup.ExitCode)." }
    if (!(Test-Path -LiteralPath $target -PathType Leaf)) { throw 'The installer did not produce an executable.' }
    $exe = $target
} catch {
    $message = "failed`n$($_.Exception.Message)"
    if ($startedSetup -and (Test-Path -LiteralPath $backup -PathType Leaf)) {
        try {
            if (!(Test-Path -LiteralPath $target -PathType Leaf) -or
                (Get-FileHash -LiteralPath $target).Hash -ne (Get-FileHash -LiteralPath $backup).Hash) {
                if ($machine) {
                    $backupPath = $backup.Replace("'", "''")
                    $targetPath = $target.Replace("'", "''")
                    $restore = Start-Process powershell.exe -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList @(
                        '-NoProfile',
                        '-Command',
                        "Copy-Item -LiteralPath '$backupPath' -Destination '$targetPath' -Force"
                    )
                    if ($restore.ExitCode -ne 0) { throw 'Elevated executable recovery failed.' }
                } else {
                    $restore = Join-Path $directory ("pdxnext-restore-$PID.exe")
                    Copy-Item -LiteralPath $backup -Destination $restore
                    if (Test-Path -LiteralPath $target -PathType Leaf) {
                        [IO.File]::Replace($restore, $target, $null)
                    } else {
                        [IO.File]::Move($restore, $target)
                    }
                }
            }
        } catch {
            $message += "`nExecutable recovery failed. Backup: $backup`n$($_.Exception.Message)"
        }
    }
}
[IO.File]::WriteAllText($result, $message, [Text.UTF8Encoding]::new($false))
if ($restart) {
    try {
        Start-Process -FilePath $exe -WorkingDirectory (Split-Path -LiteralPath $exe) -ArgumentList @('--data-root', ('"' + $data.TrimEnd('\', '/') + '\."'))
    } catch {
        [IO.File]::AppendAllText($result, "`nCould not restart PdxNext: $($_.Exception.Message)")
    }
}
$lock.Dispose()
