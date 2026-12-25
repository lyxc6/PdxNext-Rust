$ErrorActionPreference = 'Stop'
$job = $env:PDXNEXT_UPDATE_JOB
$exe = $env:PDXNEXT_UPDATE_EXE
$package = $env:PDXNEXT_UPDATE_PACKAGE
$data = $env:PDXNEXT_UPDATE_DATA
$mode = $env:PDXNEXT_UPDATE_MODE
$updates = [IO.Path]::Combine($data, 'updates')
$result = [IO.Path]::Combine($updates, 'last-install.txt')
$directory = [IO.Path]::GetDirectoryName($exe)
$target = [IO.Path]::Combine($directory, 'pdxnext-rust.exe')
$staging = [IO.Path]::Combine($job, 'stage-' + [Guid]::NewGuid().ToString('N'))
$backup = [IO.Path]::Combine($job, 'previous')
$journal = [IO.Path]::Combine($job, 'journal.json')
$state = 'failed'
$detail = 'ok'
$stage = 'initialize'
$restartError = ''

function Get-Sha256([string]$path) {
    $stream = [IO.File]::OpenRead($path)
    try {
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try { return [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $algorithm.Dispose() }
    } finally { $stream.Dispose() }
}
function Write-Utf8([string]$path, [string]$text) {
    $temp = "$path.$PID.tmp"
    try {
        [IO.File]::WriteAllText($temp, $text, [Text.UTF8Encoding]::new($false))
        if ([IO.File]::Exists($path)) {
            [IO.File]::Replace($temp, $path, [NullString]::Value, $true)
        } else { [IO.File]::Move($temp, $path) }
    } finally { if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) } }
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
function Write-Outcome([string]$outcome, [string]$text) {
    $stamp = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffffffZ', [Globalization.CultureInfo]::InvariantCulture)
    $temp = [IO.Path]::Combine($updates, "last-install.$PID.tmp")
    try {
        Write-Utf8 $temp "$outcome`n$text`nfinished: $stamp"
        if ([IO.File]::Exists($result)) { [IO.File]::Replace($temp, $result, [NullString]::Value) } else { [IO.File]::Move($temp, $result) }
    } finally { if ([IO.File]::Exists($temp)) { try { [IO.File]::Delete($temp) } catch { } } }
}
function Safe-Path([string]$root, [string]$relative) {
    if ([string]::IsNullOrWhiteSpace($relative) -or [IO.Path]::IsPathRooted($relative)) { throw "Invalid release path: $relative" }
    $relative = $relative.Replace('/', '\').TrimStart('\')
    $rootFull = [IO.Path]::GetFullPath($root).TrimEnd('\')
    $parts = $relative.Split('\')
    if ($relative.Contains(':') -or $parts -contains '..' -or $parts -contains '.' -or $parts -contains '') { throw "Invalid relative release path: $relative" }
    $full = [IO.Path]::GetFullPath([IO.Path]::Combine($rootFull, $relative))
    if (!$full.StartsWith($rootFull + '\', [StringComparison]::OrdinalIgnoreCase)) { throw "Release path escapes application: $relative" }
    if ($relative -eq 'pdxnext-rust.exe' -or $relative -eq 'pdxnext-mcp.exe' -or $relative -eq 'install-mode.txt') { return $full }
    if ($relative.StartsWith('runtime\', [StringComparison]::OrdinalIgnoreCase) -and $relative -ne 'runtime' -and !$relative.EndsWith('\')) { return $full }
    throw "Release path is not a managed application file: $relative"
}
function Assert-NoReparse([string]$path, [string]$boundary) {
    $root = [IO.Path]::GetFullPath($boundary).TrimEnd('\')
    $current = [IO.Path]::GetFullPath($path)
    while ($current -and $current.Length -gt $root.Length -and $current.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
        if (([IO.Directory]::Exists($current) -or [IO.File]::Exists($current)) -and ([IO.File]::GetAttributes($current) -band [IO.FileAttributes]::ReparsePoint)) { throw "Reparse point in managed release tree: $current" }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}
function Read-Release([string]$root) {
    $file = [IO.Path]::Combine($root, 'release-files.json')
    Assert-NoReparse $file $root
    if (![IO.File]::Exists($file)) { throw 'The release-file manifest is missing.' }
    $manifest = [IO.File]::ReadAllText($file, [Text.Encoding]::UTF8) | ConvertFrom-Json
    $entries = @($manifest.files)
    if ($manifest.schemaVersion -ne 1 -or $entries.Count -eq 0) { throw 'The release-file manifest is empty.' }
    $seen = @{}
    foreach ($entry in $entries) {
        $path = [string]$entry.path
        if ([string]::IsNullOrWhiteSpace($path) -or [IO.Path]::IsPathRooted($path)) { throw "Invalid release path: $path" }
        $full = Safe-Path $root $path
        Assert-NoReparse $full $root
        if ($seen.ContainsKey($full)) { throw "Duplicate release path: $path" }
        $seen[$full] = $true
        if (![IO.File]::Exists($full) -or (Get-Sha256 $full) -ne ([string]$entry.sha256).Trim().ToLowerInvariant()) { throw "Release file does not match its checksum: $path" }
    }
    if (!$seen.ContainsKey((Safe-Path $root 'pdxnext-rust.exe'))) { throw 'The release-file manifest omits the main executable.' }
    foreach ($required in @('pdxnext-mcp.exe', 'runtime\sdk-versions.json', 'runtime\steam\steam_api64.dll', 'runtime\paradox\ParadoxModsHost.exe', 'runtime\paradox\coreclr.dll', 'runtime\paradox\PDX.SDK.dll', 'runtime\paradox\PDX.SDK.Contracts.dll', 'runtime\paradox\PDX.SDK.Network.dll', 'runtime\paradox\External.dll')) {
        if (!$seen.ContainsKey((Safe-Path $root $required))) { throw "The release-file manifest omits $required" }
    }
    return ,$entries
}
function Copy-Verified([string]$sourceRoot, [string]$destRoot, $entries) {
    foreach ($entry in ($entries | Sort-Object { $_.path -eq 'pdxnext-rust.exe' })) {
        $source = Safe-Path $sourceRoot ([string]$entry.path)
        $dest = Safe-Path $destRoot ([string]$entry.path)
        Assert-NoReparse $source $sourceRoot
        Assert-NoReparse $dest $destRoot
        $wanted = ([string]$entry.sha256).Trim().ToLowerInvariant()
        if ([IO.File]::Exists($dest) -and (Get-Sha256 $dest) -eq $wanted) { continue }
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest)) | Out-Null
        $pending = "$dest.pdxnext-$PID.tmp"
        try {
            [IO.File]::Copy($source, $pending, $false)
            if ((Get-Sha256 $pending) -ne $wanted) { throw "Copied file did not match: $($entry.path)" }
            if ([IO.File]::Exists($dest)) {
                [IO.File]::Replace($pending, $dest, [NullString]::Value, $true)
            } else { [IO.File]::Move($pending, $dest) }
        } finally { if ([IO.File]::Exists($pending)) { [IO.File]::Delete($pending) } }
    }
}
function Get-RuntimeFiles([string]$directory, [string]$root) {
    Assert-NoReparse $directory $root
    if (![IO.Directory]::Exists($directory)) { return }
    foreach ($file in [IO.Directory]::EnumerateFiles($directory)) {
        Assert-NoReparse $file $root
        $file
    }
    foreach ($child in [IO.Directory]::EnumerateDirectories($directory)) { Get-RuntimeFiles $child $root }
}
function Remove-StaleRuntime([string]$root, $entries) {
    $allowed = @{}
    foreach ($entry in $entries) { $allowed[(Safe-Path $root ([string]$entry.path))] = $true }
    foreach ($file in @(Get-RuntimeFiles ([IO.Path]::Combine($root, 'runtime')) $root)) {
        if (!$allowed.ContainsKey($file)) { [IO.File]::Delete($file) }
    }
}
function Restore-Previous {
    $saved = [IO.File]::ReadAllText($journal, [Text.Encoding]::UTF8) | ConvertFrom-Json
    if ($saved.directory -ne $directory) { throw 'Update journal belongs to another installation directory.' }
    $entries = @($saved.files)
    Copy-Verified $backup $directory $entries
    Remove-StaleRuntime $directory $entries
    $present = @{}
    foreach ($entry in $entries) {
        $path = Safe-Path $directory ([string]$entry.path)
        if ((Get-Sha256 $path) -ne $entry.sha256) { throw "Restore checksum differs: $($entry.path)" }
        $present[[string]$entry.path] = $true
    }
    foreach ($name in @('pdxnext-mcp.exe', 'install-mode.txt')) {
        if (!$present.ContainsKey($name)) { [IO.File]::Delete((Safe-Path $directory $name)) }
    }
    $manifestPath = [IO.Path]::Combine($directory, 'release-files.json')
    Assert-NoReparse $manifestPath $directory
    if (!$saved.hadManifest) { [IO.File]::Delete($manifestPath) }
    else { Write-Utf8 $manifestPath ([string]$saved.manifest) }
    [IO.File]::Delete($journal)
}
function Snapshot-Installed {
    $manifestPath = [IO.Path]::Combine($directory, 'release-files.json')
    Assert-NoReparse $manifestPath $directory
    $hadManifest = [IO.File]::Exists($manifestPath)
    $manifest = if ($hadManifest) { [IO.File]::ReadAllText($manifestPath, [Text.Encoding]::UTF8) }
    $paths = @(Get-RuntimeFiles ([IO.Path]::Combine($directory, 'runtime')) $directory)
    foreach ($name in @('pdxnext-rust.exe', 'pdxnext-mcp.exe', 'install-mode.txt')) {
        $path = Safe-Path $directory $name
        Assert-NoReparse $path $directory
        if ([IO.File]::Exists($path)) { $paths += $path }
    }
    if ($paths -notcontains $target) { throw 'The current executable is missing.' }
    $entries = foreach ($path in $paths) {
        @{path = $path.Substring($directory.Length).TrimStart('\'); sha256 = (Get-Sha256 $path)}
    }
    return @{directory = $directory; files = @($entries); hadManifest = $hadManifest; manifest = $manifest}
}
function Wait-Parent {
    $parent = [Diagnostics.Process]::GetProcessById([int]$env:PDXNEXT_UPDATE_PID)
    $null = $parent.Handle
    [IO.File]::WriteAllText([IO.Path]::Combine($job, 'installer-ready'), '')
    if (!$parent.WaitForExit(30000)) { throw 'PdxNext did not exit within 30 seconds.' }
    $parent.Dispose()
}
$lock = $null
$started = $false
$parentExited = $false
try {
    $lock = [IO.File]::Open([IO.Path]::Combine($updates, 'installer.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $managedRuntime = [IO.Path]::Combine($directory, 'runtime')
    $dataDirectory = [IO.Path]::GetFullPath($data).TrimEnd('\')
    if ($dataDirectory -eq $managedRuntime -or $dataDirectory.StartsWith($managedRuntime + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'The data directory is inside the managed runtime directory.'
    }
    $stage = 'wait for application exit'
    Wait-Parent
    $parentExited = $true
    if ([IO.File]::Exists($journal)) {
        $stage = 'recover interrupted update'
        Restore-Previous
        $exe = $target
        $state = 'failed'
        $detail = "$stage`: full rollback succeeded. Previous complete release restored and verified."
        $started = $true
    } else {
        $stage = 'check package'
        if ((Get-Sha256 $package) -ne $env:PDXNEXT_UPDATE_SHA256.Trim().ToLowerInvariant()) { throw 'The downloaded package changed after verification.' }
        $candidate = $null
        if ($mode -eq 'portable') {
            $stage = 'extract verified portable package'
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory($package, $staging)
            if ([IO.File]::Exists([IO.Path]::Combine($staging, 'install-mode.txt'))) { throw 'Portable package unexpectedly contains install-mode.txt.' }
            $candidate = Read-Release $staging
            if (@($candidate | Where-Object { $_.path -eq 'install-mode.txt' }).Count) { throw 'Portable manifest contains an installation marker.' }
        } elseif ($mode -ne 'perUser') { throw 'Unsupported update installation mode.' }
        $stage = 'back up the installed release'
        $installed = Snapshot-Installed
        Copy-Verified $directory $backup $installed.files
        Write-Utf8 $journal ($installed | ConvertTo-Json -Depth 6 -Compress)
        $started = $true
        if ($mode -eq 'portable') {
            $stage = 'replace portable release files'
            Copy-Verified $staging $directory $candidate
            Write-Utf8 ([IO.Path]::Combine($directory, 'release-files.json')) ([IO.File]::ReadAllText([IO.Path]::Combine($staging, 'release-files.json'), [Text.Encoding]::UTF8))
        } elseif ($mode -eq 'perUser') {
            $stage = 'run setup'
            $setup = New-Object Diagnostics.ProcessStartInfo
            $setup.FileName = $package
            $setup.WorkingDirectory = $directory
            $setup.Arguments = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="' + $directory + '" /CURRENTUSER --silent --no-launch --dir "' + $directory + '"'
            $setup.UseShellExecute = $true
            $setup.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
            $setupProcess = [Diagnostics.Process]::Start($setup)
            if ($null -eq $setupProcess) { throw 'The installer process could not be started.' }
            $setupProcess.WaitForExit()
            $exitCode = $setupProcess.ExitCode
            $setupProcess.Dispose()
            if ($exitCode -ne 0) { throw "Installer exit code $exitCode." }
        }
        $stage = 'verify installed release'
        $final = Read-Release $directory
        Remove-StaleRuntime $directory $final
        [IO.File]::Delete($journal)
        $state = 'ok'
        $exe = $target
    }
} catch {
    $detail = "$stage`: $($_.Exception.Message)"
    if ($parentExited -and [IO.File]::Exists($journal)) {
        try {
            Restore-Previous
            $detail += "`nfull rollback succeeded; previous release restored and verified."
            $exe = $target
            $started = $true
        } catch {
            $detail += "`nfull rollback failed; backups retained at $backup`n$($_.Exception.Message)"
            $started = $false
        }
    } elseif (-not $started) {
        $started = $parentExited -and [IO.File]::Exists($target)
    }
}
if ($started -and [IO.File]::Exists($exe)) {
    try {
        $stage = 'restart'
        Start-PdxNext $exe
    } catch {
        $state = 'failed'
        $detail += "`nrestart failed: $($_.Exception.Message)"
    }
}
if ($null -eq $lock) { exit 1 }
try { Write-Outcome $state $detail } catch {
    $restartError = $_.Exception.Message
}
if ($restartError) {
    try { Write-Outcome 'failed' "result write failed: $restartError`n$detail" } catch { }
}
if ($null -ne $lock) { $lock.Dispose() }
