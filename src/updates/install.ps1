$ErrorActionPreference = 'Stop'
$job = $env:PDXNEXT_UPDATE_JOB
$exe = $env:PDXNEXT_UPDATE_EXE
$package = $env:PDXNEXT_UPDATE_PACKAGE
$data = $env:PDXNEXT_UPDATE_DATA
$updates = [IO.Path]::Combine($data, 'updates')
$result = [IO.Path]::Combine($updates, 'last-install.txt')
$backup = [IO.Path]::Combine($job, 'previous.exe')
$target = $exe
$startedSetup = $false
$originalHash = $null
$state = 'failed'
$detail = 'ok'
$stage = 'initialize'
$restartError = ''

function Get-Sha256([string]$path) {
    $stream = [IO.File]::OpenRead($path)
    try {
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try {
            return [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
        } finally {
            $algorithm.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

function Restore-PreviousExecutable {
    if (![IO.File]::Exists($backup)) { throw 'Original executable backup is missing.' }
    $backupHash = Get-Sha256 $backup
    if ($backupHash -ne $originalHash) { throw 'Backup hash does not match the pre-install executable.' }
    $currentHash = ''
    if ([IO.File]::Exists($target)) {
        $currentHash = Get-Sha256 $target
    } elseif ([IO.Directory]::Exists($target) -or [IO.File]::Exists($target)) {
        throw 'Restore target exists and is not a regular file.'
    }
    if ($currentHash -ne $originalHash) {
        $directory = [IO.Path]::GetDirectoryName($target)
        if (![IO.Directory]::Exists($directory)) {
            [IO.Directory]::CreateDirectory($directory) | Out-Null
        }
        # Stage beside the target, so the final replace/move stays atomic and
        # works even when the data root is on another volume.
        $restore = [IO.Path]::Combine($directory, "pdxnext-restore-$PID.exe")
        try {
            [IO.File]::Copy($backup, $restore, $true)
            if ([IO.File]::Exists($target)) {
                # Replace(sourceCopy, destination, null): PowerShell/.NET Framework
                # treats $null as String.Empty for the backup argument. The
                # [NullString] value reaches .NET as a real null.
                [IO.File]::Replace($restore, $target, [NullString]::Value, $true)
            } else {
                [IO.File]::Move($restore, $target)
            }
        } finally {
            if ([IO.File]::Exists($restore)) {
                try { [IO.File]::Delete($restore) } catch { }
            }
        }
        if (![IO.File]::Exists($target) -or (Get-Sha256 $target) -ne $originalHash) {
            throw 'Restored executable does not match the original backup.'
        }
    }
}

function Start-PdxNext([string]$path) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $path
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($path)
    $start.Arguments = '--data-root "' + $data.TrimEnd('\', '/') + '"'
    $start.UseShellExecute = $false
    $process = [Diagnostics.Process]::Start($start)
    if ($null -eq $process) { throw 'The process could not be started.' }
    $process.Dispose()
}

function Write-Outcome([string]$state, [string]$detail) {
    $stamp = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffffffZ', [Globalization.CultureInfo]::InvariantCulture)
    $temp = [IO.Path]::Combine($updates, "last-install.$PID.tmp")
    try {
        [IO.File]::WriteAllText($temp, "$state`n$detail`nfinished: $stamp", [Text.UTF8Encoding]::new($false))
        if ([IO.File]::Exists($result)) {
            [IO.File]::Replace($temp, $result, $null)
        } else {
            [IO.File]::Move($temp, $result)
        }
    } finally {
        if ([IO.File]::Exists($temp)) {
            try { [IO.File]::Delete($temp) } catch { }
        }
    }
}

# Hold an OS lock for the helper's whole lifetime. Crashes release it too.
$lock = $null
try {
    $lock = [IO.File]::Open([IO.Path]::Combine($updates, 'installer.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $parent = [Diagnostics.Process]::GetProcessById([int]$env:PDXNEXT_UPDATE_PID)
    $null = $parent.Handle
    [IO.File]::WriteAllText([IO.Path]::Combine($job, 'installer-ready'), '')
    if (!$parent.WaitForExit(30000)) {
        throw 'PdxNext did not exit within 30 seconds.'
    }
    $parent.Dispose()
    $stage = 'check package'
    if ((Get-Sha256 $package) -ne $env:PDXNEXT_UPDATE_SHA256.Trim().ToLowerInvariant()) {
        throw 'The downloaded installer changed after verification.'
    }
    $directory = [IO.Path]::GetDirectoryName($exe)
    $target = [IO.Path]::Combine($directory, 'pdxnext-rust.exe')
    $stage = 'back up executable'
    if ([IO.File]::Exists($target)) {
        $originalHash = Get-Sha256 $target
        [IO.File]::Copy($target, $backup, $true)
        if ((Get-Sha256 $backup) -ne $originalHash) {
            throw 'The executable backup could not be verified.'
        }
    } else {
        $originalHash = $null
    }
    $stage = 'run setup'
    # Native Inno setup runs as the invoking user (lowest privilege). Never
    # pass a machine-wide switch or request elevation from the updater. The
    # legacy self-contained per-user setup understands the --silent flags.
    $setup = New-Object Diagnostics.ProcessStartInfo
    $setup.FileName = $package
    $setup.WorkingDirectory = $directory
    $setup.Arguments = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="' + $directory + '" /CURRENTUSER --silent --no-launch --dir "' + $directory + '"'
    $setup.UseShellExecute = $true
    $setup.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
    $startedSetup = $true
    $setupProcess = [Diagnostics.Process]::Start($setup)
    if ($null -eq $setupProcess) { throw 'The installer process could not be started.' }
    $setupProcess.WaitForExit()
    $setupExit = $setupProcess.ExitCode
    $setupProcess.Dispose()
    if ($setupExit -ne 0) { throw "Installer exit code $setupExit." }
    $stage = 'check installed executable'
    if (![IO.File]::Exists($target)) { throw 'The installer did not produce an executable.' }
    $exe = $target
    $state = 'ok'
    $detail = 'ok'
} catch {
    $failure = $_.Exception.Message
    $state = 'failed'
    $detail = "$stage`: $failure"
    $mayRestart = $true
    if ($startedSetup -and $null -ne $originalHash) {
        try {
            Restore-PreviousExecutable
            $detail += "`nexecutable rollback succeeded; original executable restored and verified."
            $exe = $target
        } catch {
            $detail += "`nexecutable rollback failed; backup retained at $backup`n$($_.Exception.Message)"
            $mayRestart = $false
        }
    }
    if ($mayRestart) {
        try {
            $stage = 'restart previous executable'
            Start-PdxNext $exe
        } catch {
            $detail += "`nrestart failed: $($_.Exception.Message)"
        }
    } else {
        $detail += "`nrestart skipped because the original executable could not be restored."
    }
}
# A successful install still needs its restart reported. Keep the new build
# in place when the restart itself fails; rolling it back would hide the
# verified result and needlessly run the old binary.
if ($state -eq 'ok') {
    try {
        $stage = 'restart'
        Start-PdxNext $exe
    } catch {
        $state = 'failed'
        $detail = "restart failed: $($_.Exception.Message)"
    }
}
try {
    Write-Outcome $state $detail
} catch {
    $restartError = $_.Exception.Message
}
if ($restartError) {
    try {
        Write-Outcome 'failed' "result write failed: $restartError`n$detail"
    } catch { }
}
if ($null -ne $lock) { $lock.Dispose() }
