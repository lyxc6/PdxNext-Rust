param(
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\qa\real-data-probe.json'),
    [string]$OutMarkdown = (Join-Path $PSScriptRoot '..\evidence\qa\real-data-probe.md'),
    [ValidateSet('Auto', 'RustTest', 'Mcp')]
    [string]$Backend = 'Auto',
    [string]$RustJsonPath = '',
    [string]$Cargo = 'cargo',
    [string]$McpExe = (Join-Path $PSScriptRoot '..\target\release\pdxnext-mcp.exe'),
    [switch]$KeepTemp
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$OutJson = [System.IO.Path]::GetFullPath($OutJson)
$OutMarkdown = [System.IO.Path]::GetFullPath($OutMarkdown)
$OutLog = [System.IO.Path]::ChangeExtension($OutJson, '.log')
if ([string]::IsNullOrWhiteSpace($RustJsonPath)) {
    $RustJsonPath = Join-Path (Split-Path -Parent $OutJson) (
        [System.IO.Path]::GetFileNameWithoutExtension($OutJson) + '-rust.json'
    )
}
$RustJsonPath = [System.IO.Path]::GetFullPath($RustJsonPath)
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-real-data-probe-' + [guid]::NewGuid().ToString('N'))
$mcpDataRoot = Join-Path $tempRoot 'mcp-data'
$rustDataRoot = Join-Path $tempRoot 'rust-data'

$transcript = [System.Collections.Generic.List[string]]::new()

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

function Convert-JsonDocument {
    param($Value)
    if ($null -eq $Value) { return $null }
    if ($Value -is [string]) {
        return $Value | ConvertFrom-Json
    }
    return ($Value | ConvertTo-Json -Depth 30 -Compress) | ConvertFrom-Json
}

function ConvertTo-PlainObject {
    param($Value)
    if ($null -eq $Value) { return $null }
    if ($Value -is [string]) { return $Value }
    if ($Value -is [System.Management.Automation.PSCustomObject]) { return $Value }
    if ($Value -is [System.Collections.IDictionary]) { return $Value }
    if ($Value -is [System.Collections.IEnumerable] -and -not ($Value -is [string])) {
        $items = @()
        foreach ($item in $Value) {
            $items += , (ConvertTo-PlainObject $item)
        }
        return , $items
    }
    return $Value
}

function Get-CollectionCount {
    param($Value)
    if ($null -eq $Value) { return 0 }
    if ($Value -is [string]) { return 0 }
    return @($Value).Count
}

function Format-KeyValueObject {
    param($Value)
    if ($null -eq $Value) { return '' }
    if ($Value -is [System.Collections.IDictionary]) {
        return ((@($Value.Keys) | Sort-Object | ForEach-Object { "$($_)=$($Value[$_])" }) -join ', ')
    }
    return ((@($Value.PSObject.Properties) | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ', ')
}

function Get-NormalizedPathKey {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    return [System.IO.Path]::GetFullPath($Path).TrimEnd('\').ToLowerInvariant()
}

function Get-ErrorInfo {
    param($ErrorObject)
    if ($null -eq $ErrorObject) { return @{ ok = $true } }
    return @{
        ok = $false
        errorKind = [string]$ErrorObject.errorKind
        error = [string]$ErrorObject.error
    }
}

function Get-OptionalValue {
    param($Object, [string]$Name, $Default = $null)
    if ($null -eq $Object) { return $Default }
    if ($Object -is [string]) { return $Default }
    if ($Object -is [System.Collections.IDictionary]) {
        if (-not $Object.Contains($Name)) { return $Default }
        return $Object[$Name]
    }
    $Property = $Object.PSObject.Properties[$Name]
    if ($null -eq $Property) { return $Default }
    return $Property.Value
}

function Invoke-NativeCapture {
    param(
        [string]$FilePath,
        [string[]]$Arguments,
        [hashtable]$Environment = @{}
    )
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $FilePath
    foreach ($argument in $Arguments) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.WorkingDirectory = $repoRoot
    foreach ($entry in $Environment.GetEnumerator()) {
        $startInfo.Environment[$entry.Key] = [string]$entry.Value
    }
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    $start = Get-Date
    [void]$process.Start()
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $process.WaitForExit()
    $elapsed = (Get-Date) - $start
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    return @{
        exitCode = $process.ExitCode
        stdout = $stdout
        stderr = $stderr
        elapsedMs = [math]::Round($elapsed.TotalMilliseconds, 1)
    }
}

function Invoke-RustProbe {
    if (Test-Path -LiteralPath $OutJson) {
        Remove-Item -LiteralPath $OutJson -Force
    }
    $envMap = @{
        PDXNEXT_PROBE_OUT = $OutJson
        PDXNEXT_PROBE_DATA_ROOT = $rustDataRoot
    }
    Write-Log "Running Rust read-only probe: $Cargo test --locked --offline --test real_data_probe -- --ignored --nocapture"
    $result = Invoke-NativeCapture -FilePath $Cargo -Arguments @(
        'test', '--locked', '--offline', '--test', 'real_data_probe', '--', '--ignored', '--nocapture'
    ) -Environment $envMap
    if (-not [string]::IsNullOrWhiteSpace($result.stdout)) {
        $transcript.Add($result.stdout.TrimEnd())
        Write-Host $result.stdout.TrimEnd()
    }
    if (-not [string]::IsNullOrWhiteSpace($result.stderr)) {
        $transcript.Add($result.stderr.TrimEnd())
        Write-Host $result.stderr.TrimEnd()
    }
    Write-Log "Rust probe exit code: $($result.exitCode), elapsed=$($result.elapsedMs) ms"
    if ($result.exitCode -ne 0 -or -not (Test-Path -LiteralPath $OutJson -PathType Leaf)) {
        if (Test-Path -LiteralPath $RustJsonPath -PathType Leaf) {
            Copy-Item -LiteralPath $RustJsonPath -Destination $OutJson -Force
            Write-Log "Copied pre-existing Rust probe JSON from $RustJsonPath after cargo exit $($result.exitCode)."
        }
        return @{ ok = $false; result = $result }
    }
    try {
        $document = ConvertTo-PlainObject (Get-Content -LiteralPath $OutJson -Raw -Encoding UTF8 | ConvertFrom-Json)
        Copy-Item -LiteralPath $OutJson -Destination $RustJsonPath -Force
        Write-Log "Saved Rust probe JSON: $RustJsonPath"
        return @{ ok = $true; document = $document; result = $result }
    } catch {
        Write-Log "Rust probe JSON parse failed: $($_.Exception.Message)"
        return @{ ok = $false; result = $result; error = $_.Exception.Message }
    }
}

function Get-McpTools {
    param([string]$Executable, [string]$DataRoot)
    [System.IO.Directory]::CreateDirectory($DataRoot) | Out-Null
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Executable
    foreach ($argument in @('--data-root', $DataRoot, '--enabled', 'true', '--legacy-read-only', 'true')) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardInput = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.WorkingDirectory = $repoRoot
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    [void]$process.Start()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $responses = @{}
    try {
        $requests = @(
            @{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{} },
            @{ jsonrpc = '2.0'; id = 2; method = 'tools/list'; params = @{} },
            @{ jsonrpc = '2.0'; id = 3; method = 'tools/call'; params = @{ name = 'list_games'; arguments = @{} } }
        )
        foreach ($request in $requests) {
            $line = $request | ConvertTo-Json -Compress -Depth 12
            $process.StandardInput.WriteLine($line)
            $process.StandardInput.Flush()
            $responseLine = $process.StandardOutput.ReadLine()
            if ([string]::IsNullOrWhiteSpace($responseLine)) {
                throw "MCP returned no response for request id $($request.id)"
            }
            $response = $responseLine | ConvertFrom-Json
            $responses[[string]$request.id] = $response
        }
    } finally {
        try { $process.StandardInput.Close() } catch {}
        if (-not $process.WaitForExit(3000)) {
            try { $process.Kill() } catch {}
        }
    }
    $stderr = $stderrTask.GetAwaiter().GetResult()
    if (-not [string]::IsNullOrWhiteSpace($stderr)) {
        Write-Log "MCP stderr: $($stderr.Trim())"
    }
    return $responses
}

function Convert-McpToolPayload {
    param($Response)
    if ($null -ne (Get-OptionalValue $Response 'error')) {
        throw "MCP error: $($Response.error.message)"
    }
    $result = $Response.result
    if ($result.isError) {
        $message = if ($result.content.Count -gt 0) { [string]$result.content[0].text } else { 'unknown MCP tool error' }
        throw $message
    }
    $text = [string]$result.content[0].text
    return $text | ConvertFrom-Json
}

function Invoke-McpProbe {
    if (-not (Test-Path -LiteralPath $McpExe -PathType Leaf)) {
        throw "MCP executable missing: $McpExe"
    }
    [System.IO.Directory]::CreateDirectory($mcpDataRoot) | Out-Null
    Write-Log "Rust test path unavailable; collecting supported inventory via read-only MCP helper."
    $responses = Get-McpTools -Executable $McpExe -DataRoot $mcpDataRoot
    if ($null -ne (Get-OptionalValue $responses['2'] 'error')) {
        throw "MCP tools/list error: $($responses['2'].error.message)"
    }
    $toolList = $responses['2'].result
    $toolNames = @($toolList.tools | ForEach-Object { [string]$_.name })
    $games = @(Convert-McpToolPayload $responses['3'])
    $gameResults = @()
    foreach ($game in $games) {
        $modsResult = $null
        $modsError = $null
        if ($toolNames -contains 'list_mods') {
            try {
                $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
                $startInfo.FileName = $McpExe
                foreach ($argument in @('--data-root', $mcpDataRoot, '--enabled', 'true', '--legacy-read-only', 'true')) {
                    [void]$startInfo.ArgumentList.Add($argument)
                }
                $startInfo.UseShellExecute = $false
                $startInfo.RedirectStandardInput = $true
                $startInfo.RedirectStandardOutput = $true
                $startInfo.RedirectStandardError = $true
                $process = [System.Diagnostics.Process]::new()
                $process.StartInfo = $startInfo
                [void]$process.Start()
                $stderrTask = $process.StandardError.ReadToEndAsync()
                $requests = @(
                    @{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{} },
                    @{ jsonrpc = '2.0'; id = 2; method = 'tools/call'; params = @{ name = 'list_mods'; arguments = @{ game_id = [string]$game.id } } }
                )
                foreach ($request in $requests) {
                    $process.StandardInput.WriteLine(($request | ConvertTo-Json -Compress -Depth 12))
                    $process.StandardInput.Flush()
                    $line = $process.StandardOutput.ReadLine()
                    if ($request.id -eq 2) {
                        $modsResult = $line | ConvertFrom-Json
                    }
                }
                $process.StandardInput.Close()
                if (-not $process.WaitForExit(3000)) {
                    try { $process.Kill() } catch {}
                }
                [void]$stderrTask.GetAwaiter().GetResult()
                $rows = @(Convert-McpToolPayload $modsResult)
                $bySource = [ordered]@{}
                foreach ($row in $rows) {
                    $source = [string]$row.source
                    if (-not $bySource.Contains($source)) { $bySource[$source] = 0 }
                    $bySource[$source] = [int]$bySource[$source] + 1
                }
                $modsResult = [ordered]@{
                    ok = $true
                    total = $rows.Count
                    bySource = $bySource
                    enabled = @($rows | Where-Object { $_.enabled }).Count
                    withWarning = @($rows | Where-Object { $null -ne $_.warning }).Count
                    unregistered = @($rows | Where-Object { $_.unregistered }).Count
                }
            } catch {
                $modsError = $_.Exception.Message
            }
        }
        if ($null -eq $modsResult) {
            $modsResult = [ordered]@{
                ok = $false
                errorKind = 'Unavailable'
                error = if ($modsError) { $modsError } else { 'list_mods is not exposed by MCP' }
            }
        }
        $notExposed = [ordered]@{
            ok = $null
            status = 'NOT_EXPOSED'
            note = 'Current pdxnext-mcp tools/list does not expose this domain.'
        }
        $gameResults += [ordered]@{
            id = [string]$game.id
            rawGameId = [string]$game.raw_game_id
            displayName = [string]$game.display_name
            version = [string]$game.version
            rawVersion = [string]$game.raw_version
            formatVersion = [string]$game.format_version
            support = [string]$game.support
            capabilities = $game.capabilities
            appId = $game.app_id
            installRoot = [string]$game.install_root
            launcherSettingsPath = [string]$game.launcher_settings_path
            userDataDir = [string]$game.user_data_dir
            modPath = [string]$game.mod_path
            dlcPath = [string]$game.dlc_path
            exePath = [string]$game.exe_path
            missing = [bool]$game.missing
            discoverySource = [string]$game.discovery_source
            app = [ordered]@{
                mods = $modsResult
                workshop = $notExposed
                dlc = $notExposed
                saves = $notExposed
                achievements = $notExposed
                crash = $notExposed
            }
        }
    }
    return [ordered]@{
        schemaVersion = 1
        mode = 'mcp-fallback-read-only'
        readOnly = $true
        capturedUnixSeconds = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        dataRoot = $mcpDataRoot
        mcpTools = $toolNames
        modeNote = 'Rust test probe failed; MCP fallback exposes games/mods only. Missing domains are marked NOT_EXPOSED.'
        gameCount = $gameResults.Count
        games = $gameResults
    }
}

function Read-JsonSafe {
    param([string]$Path)
    try {
        if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
        return Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        return $null
    }
}

function Get-SteamLibrariesFallback {
    param([object[]]$Games)
    $set = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $libraries = [System.Collections.Generic.List[string]]::new()
    $add = {
        param([string]$Candidate)
        if ([string]::IsNullOrWhiteSpace($Candidate)) { return }
        try {
            $full = [System.IO.Path]::GetFullPath($Candidate).TrimEnd('\')
            if ((Test-Path -LiteralPath (Join-Path $full 'steamapps') -PathType Container) -and $set.Add($full)) {
                $libraries.Add($full)
            }
        } catch {}
    }
    foreach ($game in $Games) {
        $root = [string]$game.installRoot
        if ([string]::IsNullOrWhiteSpace($root)) { continue }
        $full = [System.IO.Path]::GetFullPath($root).TrimEnd('\')
        $parent = Split-Path -Parent $full
        if ((Split-Path -Leaf $parent).Equals('common', [System.StringComparison]::OrdinalIgnoreCase)) {
            $steamapps = Split-Path -Parent $parent
            if ((Split-Path -Leaf $steamapps).Equals('steamapps', [System.StringComparison]::OrdinalIgnoreCase)) {
                & $add (Split-Path -Parent $steamapps)
            }
        }
    }
    try {
        $registryPath = (Get-ItemProperty -LiteralPath 'HKCU:\Software\Valve\Steam' -Name SteamPath -ErrorAction Stop).SteamPath
        & $add ([string]$registryPath)
    } catch {}
    return @($libraries)
}

function Get-DirectModsCounts {
    param($Game, [string[]]$SteamLibraries)
    $modPath = [string]$Game.modPath
    $descriptorFiles = 0
    $descriptorDirs = 0
    $localDescriptorFiles = 0
    $ids = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    if (Test-Path -LiteralPath $modPath -PathType Container) {
        foreach ($item in Get-ChildItem -LiteralPath $modPath -Force -ErrorAction SilentlyContinue) {
            if ($item.PSIsContainer) {
                $metadata = Join-Path $item.FullName '.metadata\metadata.json'
                $descriptor = Join-Path $item.FullName 'descriptor.mod'
                if ((Test-Path -LiteralPath $metadata -PathType Leaf) -or (Test-Path -LiteralPath $descriptor -PathType Leaf)) {
                    $descriptorDirs++
                    $metadataId = $null
                    if (Test-Path -LiteralPath $metadata -PathType Leaf) {
                        $json = Read-JsonSafe $metadata
                        if ($null -ne $json -and $null -ne (Get-OptionalValue $json 'id')) {
                            $metadataId = [string]$json.id
                        }
                    }
                    if (-not $metadataId -and $item.Name -match '^\d+$') { $metadataId = $item.Name }
                    if (-not $metadataId -and (Test-Path -LiteralPath $descriptor -PathType Leaf)) {
                        $text = Get-Content -LiteralPath $descriptor -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
                        $match = [regex]::Match([string]$text, 'remote_file_id\s*=\s*"?(\d+)')
                        if ($match.Success) { $metadataId = $match.Groups[1].Value }
                    }
                    if ($metadataId) {
                        [void]$ids.Add("mod/ugc_$metadataId.mod")
                    } elseif (Test-Path -LiteralPath $metadata -PathType Leaf) {
                        [void]$ids.Add("local:$($Game.id):$($item.Name)")
                    } else {
                        [void]$ids.Add("mod/$($item.Name).mod")
                    }
                }
                continue
            }
            if ($item.Extension -ieq '.mod') {
                $descriptorFiles++
                $text = Get-Content -LiteralPath $item.FullName -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
                $match = [regex]::Match([string]$text, 'remote_file_id\s*=\s*"?(\d+)')
                if ($match.Success) {
                    [void]$ids.Add("mod/ugc_$($match.Groups[1].Value).mod")
                } elseif ($item.BaseName -match '^ugc_(\d+)') {
                    [void]$ids.Add("mod/ugc_$($Matches[1]).mod")
                } else {
                    $localDescriptorFiles++
                    [void]$ids.Add("mod/$($item.Name)")
                }
            }
        }
    }
    if ($Game.id -ieq 'cities_skylines_2') {
        $pdxRoot = Join-Path $modPath 'pdx_mods'
        if (Test-Path -LiteralPath $pdxRoot -PathType Container) {
            foreach ($dir in Get-ChildItem -LiteralPath $pdxRoot -Directory -ErrorAction SilentlyContinue) {
                $sourceId = ($dir.Name -split '_')[0]
                if ($sourceId -match '^\d+$') {
                    [void]$ids.Add("pdx:$sourceId")
                } else {
                    [void]$ids.Add("local:cs2:$($dir.Name)")
                }
            }
        }
    }
    if ($null -ne (Get-OptionalValue $Game 'appId')) {
        $appId = [string]$Game.appId
        foreach ($library in $SteamLibraries) {
            $content = Join-Path $library "steamapps\workshop\content\$appId"
            if (Test-Path -LiteralPath $content -PathType Container) {
                foreach ($dir in Get-ChildItem -LiteralPath $content -Directory -ErrorAction SilentlyContinue) {
                    [void]$ids.Add("mod/ugc_$($dir.Name).mod")
                }
            }
        }
    }
    return [ordered]@{
        descriptorFiles = $descriptorFiles
        descriptorDirs = $descriptorDirs
        localDescriptorFiles = $localDescriptorFiles
        candidateUniqueIds = $ids.Count
        candidateIdsSample = @($ids | Sort-Object | Select-Object -First 12)
    }
}

function Get-DirectWorkshopCounts {
    param($Game, [string[]]$SteamLibraries)
    $ids = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $contentPaths = [System.Collections.Generic.List[string]]::new()
    if ($null -eq (Get-OptionalValue $Game 'appId')) {
        return @{
            json = [ordered]@{ contentDirs = 0; numericContentDirs = 0; expectedUniqueItems = 0; contentPathsSample = @() }
            ids = @()
        }
    }
    $appId = [string]$Game.appId
    foreach ($library in $SteamLibraries) {
        $content = Join-Path $library "steamapps\workshop\content\$appId"
        if (-not (Test-Path -LiteralPath $content -PathType Container)) { continue }
        foreach ($dir in Get-ChildItem -LiteralPath $content -Directory -ErrorAction SilentlyContinue) {
            $contentPaths.Add($dir.FullName)
            [void]$ids.Add($dir.Name)
        }
    }
    $modPath = [string]$Game.modPath
    if (Test-Path -LiteralPath $modPath -PathType Container) {
        foreach ($item in Get-ChildItem -LiteralPath $modPath -Force -ErrorAction SilentlyContinue) {
            if ($item.PSIsContainer) {
                if ($item.Name -match '^\d+$' -and (Test-Path -LiteralPath (Join-Path $item.FullName '.metadata\metadata.json') -PathType Leaf)) {
                    [void]$ids.Add($item.Name)
                }
                continue
            }
            if ($item.Extension -ine '.mod') { continue }
            $text = Get-Content -LiteralPath $item.FullName -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
            $match = [regex]::Match([string]$text, 'remote_file_id\s*=\s*"?(\d+)')
            $id = if ($match.Success) { $match.Groups[1].Value } elseif ($item.BaseName -match '^ugc_(\d+)') { $Matches[1] } else { $null }
            if (-not $id) { continue }
            $resolved = $false
            foreach ($library in $SteamLibraries) {
                if (Test-Path -LiteralPath (Join-Path $library "steamapps\workshop\content\$appId\$id") -PathType Container) {
                    $resolved = $true
                    break
                }
            }
            if ($resolved -or (Test-Path -LiteralPath (Join-Path $modPath $id) -PathType Container)) {
                [void]$ids.Add($id)
            }
        }
    }
    return @{
        json = [ordered]@{
            contentDirs = $contentPaths.Count
            numericContentDirs = $contentPaths.Count
            expectedUniqueItems = $ids.Count
            contentPathsSample = @($contentPaths | Sort-Object | Select-Object -First 8)
        }
        ids = @($ids | Sort-Object)
    }
}

function Get-DirectDlcCounts {
    param($Game)
    $path = [string]$Game.dlcPath
    if ([string]::IsNullOrWhiteSpace($path) -or -not (Test-Path -LiteralPath $path -PathType Container)) {
        return [ordered]@{ dlcFiles = 0; dlcJsonFiles = 0; expectedRawCount = 0; allDescriptorFiles = 0 }
    }
    $textFiles = @()
    $jsonFiles = @()
    try {
        $textFiles = @([System.IO.Directory]::EnumerateFiles($path, '*.dlc', [System.IO.SearchOption]::AllDirectories))
    } catch {}
    try {
        $jsonFiles = @([System.IO.Directory]::EnumerateFiles($path, '*.dlc.json', [System.IO.SearchOption]::AllDirectories))
    } catch {}
    $expected = if ($jsonFiles.Count -gt 0) { $jsonFiles.Count } else { $textFiles.Count }
    return [ordered]@{
        dlcFiles = $textFiles.Count
        dlcJsonFiles = $jsonFiles.Count
        expectedRawCount = $expected
        allDescriptorFiles = $textFiles.Count + $jsonFiles.Count
    }
}

function Get-DirectSaveCounts {
    param($Game)
    $id = ([string]$Game.id).ToLowerInvariant()
    $relative = switch ($id) {
        'ck3' { 'save games' }
        'victoria3' { 'save games' }
        'eu5' { 'save games' }
        'stellaris' { 'save games' }
        'cities_skylines_2' { 'Saves' }
        default { $null }
    }
    if (-not $relative) { return [ordered]@{ matchingFiles = 0; directories = @() } }
    $userDir = [string]$Game.userDataDir
    $candidates = @()
    if ((Split-Path -Leaf $userDir) -ieq 'save games' -or (Split-Path -Leaf $userDir) -ieq 'Saves') {
        $candidates += $userDir
    } else {
        $candidates += (Join-Path $userDir $relative)
    }
    $extension = switch ($id) {
        'ck3' { '.ck3' }
        'victoria3' { '.v3' }
        'eu5' { '.eu5' }
        'stellaris' { '.sav' }
        'cities_skylines_2' { '.cok' }
        default { '' }
    }
    $directories = @($candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Container })
    $files = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($directory in $directories) {
        $depth = if ($id -in @('stellaris', 'cities_skylines_2')) { 2 } else { 0 }
        $stack = [System.Collections.Generic.Queue[object]]::new()
        $stack.Enqueue(@($directory, 0))
        while ($stack.Count -gt 0) {
            $entry = $stack.Dequeue()
            $current = [string]$entry[0]
            $currentDepth = [int]$entry[1]
            foreach ($file in [System.IO.Directory]::EnumerateFiles($current)) {
                if ([System.IO.Path]::GetExtension($file) -ieq $extension) {
                    [void]$files.Add($file)
                }
            }
            if ($currentDepth -lt $depth) {
                foreach ($child in [System.IO.Directory]::EnumerateDirectories($current)) {
                    $stack.Enqueue(@($child, $currentDepth + 1))
                }
            }
        }
    }
    return [ordered]@{
        matchingFiles = $files.Count
        directories = @($directories)
    }
}

function Get-DirectAchievementCounts {
    param($Game)
    $root = [string]$Game.installRoot
    $id = ([string]$Game.id).ToLowerInvariant()
    $directFiles = @()
    $directories = @()
    switch ($id) {
        'ck3' { $directories += (Join-Path $root 'game\common\achievements') }
        'victoria3' { $directories += (Join-Path $root 'game\common\achievements') }
        'eu5' {
            $directories += (Join-Path $root 'game\main_menu\common\achievements')
            $directories += (Join-Path $root 'game\common\achievements')
        }
        default {
            $directFiles += (Join-Path $root 'common\achievements.txt')
            $directories += (Join-Path $root 'common\achievements')
            $directFiles += (Join-Path $root 'game\common\achievements.txt')
        }
    }
    $files = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($file in $directFiles) {
        if (Test-Path -LiteralPath $file -PathType Leaf) { [void]$files.Add([System.IO.Path]::GetFullPath($file)) }
    }
    foreach ($directory in $directories) {
        if (-not (Test-Path -LiteralPath $directory -PathType Container)) { continue }
        $entries = @(Get-ChildItem -LiteralPath $directory -Recurse -File -Filter '*.txt' -ErrorAction SilentlyContinue)
        foreach ($entry in $entries) {
            if (-not $entry.Name.StartsWith('_')) { [void]$files.Add([System.IO.Path]::GetFullPath($entry.FullName)) }
        }
    }
    $blocks = 0
    foreach ($file in $files) {
        $text = Get-Content -LiteralPath $file -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
        if ($null -eq $text) { continue }
        $depth = 0
        $inQuote = $false
        $escaped = $false
        $inComment = $false
        foreach ($character in $text.ToCharArray()) {
            if ($inComment) {
                if ($character -eq "`n") { $inComment = $false }
                continue
            }
            if ($inQuote) {
                if ($escaped) { $escaped = $false }
                elseif ($character -eq '\') { $escaped = $true }
                elseif ($character -eq '"') { $inQuote = $false }
                continue
            }
            if ($character -eq '#') { $inComment = $true; continue }
            if ($character -eq '"') { $inQuote = $true; continue }
            if ($character -eq '{') {
                if ($depth -eq 0) { $blocks++ }
                $depth++
            } elseif ($character -eq '}') {
                if ($depth -gt 0) { $depth-- }
            }
        }
    }
    return [ordered]@{
        scriptFiles = $files.Count
        definitionBlocks = $blocks
    }
}

function Get-DirectCrashCounts {
    param($Game)
    $userDir = [string]$Game.userDataDir
    $installRoot = [string]$Game.installRoot
    $crashRoot = Join-Path $userDir 'crashes'
    $bundles = @()
    if (Test-Path -LiteralPath $crashRoot -PathType Container) {
        $bundles = @(Get-ChildItem -LiteralPath $crashRoot -Directory -ErrorAction SilentlyContinue)
    }
    $logs = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $scan = {
        param([string]$Directory)
        if (-not (Test-Path -LiteralPath $Directory -PathType Container)) { return }
        $entries = @(Get-ChildItem -LiteralPath $Directory -Recurse -File -ErrorAction SilentlyContinue | Select-Object -First 4000)
        foreach ($entry in $entries) {
            $name = $entry.Name.ToLowerInvariant()
            if ($name.EndsWith('.log') -or $name -in @('exception.txt', 'meta.yml', 'minidump.dmp', 'crash.dmp')) {
                [void]$logs.Add([System.IO.Path]::GetFullPath($entry.FullName))
            }
        }
    }
    & $scan (Join-Path $userDir 'logs')
    & $scan (Join-Path $installRoot 'logs')
    & $scan (Join-Path $installRoot 'crash_reporter')
    foreach ($bundle in $bundles) {
        foreach ($name in @('exception.txt', 'meta.yml', 'minidump.dmp', 'crash.dmp')) {
            $candidate = Join-Path $bundle.FullName $name
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { [void]$logs.Add([System.IO.Path]::GetFullPath($candidate)) }
        }
        & $scan (Join-Path $bundle.FullName 'logs')
    }
    return [ordered]@{
        bundleDirs = $bundles.Count
        artifactFiles = $bundles.Count
        logArtifacts = $logs.Count
        logFilesSample = @($logs | Sort-Object | Select-Object -First 8)
    }
}

function Add-DirectCountsToMcpDocument {
    param($Document)
    $steamLibraries = Get-SteamLibrariesFallback -Games @($Document.games)
    $detail = [ordered]@{}
    foreach ($game in $Document.games) {
        $mods = Get-DirectModsCounts -Game $game -SteamLibraries $steamLibraries
        $workshop = Get-DirectWorkshopCounts -Game $game -SteamLibraries $steamLibraries
        $dlc = Get-DirectDlcCounts -Game $game
        $saves = Get-DirectSaveCounts -Game $game
        $achievements = Get-DirectAchievementCounts -Game $game
        $crash = Get-DirectCrashCounts -Game $game
        $game | Add-Member -NotePropertyName direct -NotePropertyValue ([ordered]@{
            mods = $mods
            workshop = $workshop.json
            dlc = $dlc
            saves = $saves
            achievements = $achievements
            crash = $crash
        }) -Force
        $detail[[string]$game.id] = [ordered]@{
            modIds = @()
            contentPaths = @($workshop.ids)
        }
    }
    $Document | Add-Member -NotePropertyName directDetail -NotePropertyValue $detail -Force
    $Document | Add-Member -NotePropertyName steam -NotePropertyValue ([ordered]@{
        running = $null
        gameLibraries = $steamLibraries
        discoverLibraries = $steamLibraries
    }) -Force
    return $Document
}

function Get-SafeCount {
    param($Object, [string]$Path, $Default = $null)
    $current = $Object
    foreach ($part in ($Path -split '\.')) {
        if ($null -eq $current) { return $Default }
        if ($current -is [string]) { return $Default }
        if ($current -is [System.Collections.IDictionary]) {
            if (-not $current.Contains($part)) { return $Default }
            $current = $current[$part]
            continue
        }
        $property = $current.PSObject.Properties[$part]
        if ($null -eq $property) { return $Default }
        $current = $property.Value
    }
    if ($null -eq $current) { return $Default }
    return $current
}

function Test-NumberEqual {
    param($Left, $Right)
    if ($null -eq $Left -or $null -eq $Right) { return $null }
    return ([long]$Left -eq [long]$Right)
}

function Format-ComparisonCell {
    param($AppValue, $DirectValue, [string]$Unavailable = '—')
    if ($null -eq $DirectValue -and $null -eq $AppValue) { return $Unavailable }
    $appText = if ($null -eq $AppValue) { $Unavailable } else { [string]$AppValue }
    $directText = if ($null -eq $DirectValue) { $Unavailable } else { [string]$DirectValue }
    $equal = Test-NumberEqual $AppValue $DirectValue
    $mark = if ($null -eq $equal) { '' } elseif ($equal) { ' =' } else { ' Δ' }
    return "$appText / $directText$mark"
}

function Build-MarkdownReport {
    param($Document, [string]$BackendLabel, [string]$RustFailure)
    $lines = [System.Collections.Generic.List[string]]::new()
    $lines.Add('# Real Data Inventory Probe')
    $lines.Add('')
    $lines.Add("- Captured (UTC): $((Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'))")
    $lines.Add("- Backend: ``$BackendLabel``")
    $lines.Add('- Access mode: **read-only**; app backend received an isolated temporary data root; no game/user config files were written.')
    $lines.Add("- App data root used by probe: ``$([string](Get-OptionalValue $Document 'dataRoot' ''))``")
    if (-not [string]::IsNullOrWhiteSpace($RustFailure)) {
        $lines.Add("- Rust probe failure (fallback reason): ``$($RustFailure.Replace('`', '''').Replace("`r", ' ').Replace("`n", ' '))``")
    }
    $system = Get-OptionalValue $Document 'system'
    if ($null -ne $system) {
        $appVersion = Get-OptionalValue $system 'appVersion' (Get-OptionalValue $system 'app_version' 'unknown')
        $lines.Add("- System: $([string](Get-OptionalValue $system 'os' 'unknown')) / $([string](Get-OptionalValue $system 'arch' 'unknown')), $([string]$appVersion)")
    }
    $steam = Get-OptionalValue $Document 'steam'
    $running = Get-OptionalValue $steam 'running' $null
    $runningText = if ($null -eq $running) { 'NOT_EXPOSED' } elseif ([bool]$running) { 'true' } else { 'false' }
    $lines.Add("- Steam running: **$runningText**")
    $libs = Get-CollectionCount (Get-OptionalValue $steam 'gameLibraries' @())
    $lines.Add("- Steam libraries discovered: $libs")
    $gameCount = [int](Get-OptionalValue $Document 'gameCount' 0)
    $lines.Add("- Games discovered: **$gameCount** (expected local inventory: 7)")
    $lines.Add('')
    $lines.Add('## Inventory Comparison')
    $lines.Add('')
    $lines.Add('Cell format: `app / direct`, `=` means equal, `Δ` means a raw-vs-parsed or merge delta that is explained below. DLC/Patch/ownership detail lives in the JSON evidence.')
    $lines.Add('')
    $lines.Add('| Game | Version / Format | Mods app / direct | Workshop app / direct | DLC app / direct raw | Saves app / direct | Achievements app / direct blocks | Crash logs+bundles+findings / direct log artifacts+bundles |')
    $lines.Add('| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |')
    $gamesRaw = Get-OptionalValue $Document 'games' @()
    $games = @($gamesRaw)
    foreach ($game in $games) {
        $modsApp = if ($null -ne (Get-OptionalValue (Get-SafeCount $game 'app.mods') 'ok' $null)) {
            Get-SafeCount $game 'app.mods.total'
        } else { $null }
        $modsDirect = Get-SafeCount $game 'direct.mods.candidateUniqueIds'
        $workshopApp = Get-SafeCount $game 'app.workshop.total'
        $workshopDirect = Get-SafeCount $game 'direct.workshop.expectedUniqueItems'
        $dlcApp = Get-SafeCount $game 'app.dlc.total'
        $dlcDirect = Get-SafeCount $game 'direct.dlc.expectedRawCount'
        $savesApp = Get-SafeCount $game 'app.saves.total'
        $savesDirect = Get-SafeCount $game 'direct.saves.matchingFiles'
        $achApp = Get-SafeCount $game 'app.achievements.total'
        $achDirect = Get-SafeCount $game 'direct.achievements.definitionBlocks'
        $crashApp = $null
        $crashDirect = $null
        $crashNode = Get-SafeCount $game 'app.crash'
        if ($null -ne $crashNode -and $null -ne (Get-OptionalValue $crashNode 'logs')) {
            $crashApp = [long](Get-OptionalValue $crashNode 'logs') + [long](Get-OptionalValue $crashNode 'bundles') + [long](Get-OptionalValue $crashNode 'findings')
        }
        $crashDirectNode = Get-SafeCount $game 'direct.crash'
        if ($null -ne $crashDirectNode -and $null -ne (Get-OptionalValue $crashDirectNode 'logArtifacts')) {
            $crashDirect = [long](Get-OptionalValue $crashDirectNode 'logArtifacts') + [long](Get-OptionalValue $crashDirectNode 'bundleDirs')
        }
        $version = [string](Get-OptionalValue $game 'version' '')
        if ([string]::IsNullOrWhiteSpace($version)) { $version = 'unknown' }
        $format = [string](Get-OptionalValue $game 'formatVersion' '?')
        $lines.Add(("| {0} (`{1}`) | {2} / {3} | {4} | {5} | {6} | {7} | {8} | {9} |" -f `
            [string](Get-OptionalValue $game 'displayName' ''), `
            [string](Get-OptionalValue $game 'id' ''), `
            $version, $format, `
            (Format-ComparisonCell $modsApp $modsDirect), `
            (Format-ComparisonCell $workshopApp $workshopDirect), `
            (Format-ComparisonCell $dlcApp $dlcDirect), `
            (Format-ComparisonCell $savesApp $savesDirect), `
            (Format-ComparisonCell $achApp $achDirect), `
            (Format-ComparisonCell $crashApp $crashDirect)))
    }
    $lines.Add('')
    $lines.Add('## Per-Game Evidence Details')
    $lines.Add('')
    foreach ($game in $games) {
        $id = [string](Get-OptionalValue $game 'id' '')
        $lines.Add("### $id — $([string](Get-OptionalValue $game 'displayName' ''))")
        $lines.Add('')
        $support = Get-OptionalValue $game 'support' 'unknown'
        $capabilities = Get-OptionalValue $game 'capabilities'
        $lines.Add("- Release: ``$([string](Get-OptionalValue $game 'version' ''))``; format ``$([string](Get-OptionalValue $game 'formatVersion' ''))``; support ``$support``; appId ``$([string](Get-OptionalValue $game 'appId' $null))``")
        $lines.Add("- Install: ``$([string](Get-OptionalValue $game 'installRoot' ''))``")
        $lines.Add("- User data: ``$([string](Get-OptionalValue $game 'userDataDir' ''))``")
        $modsNode = Get-SafeCount $game 'app.mods'
        if ($null -ne $modsNode -and $null -ne (Get-OptionalValue $modsNode 'total')) {
        $sourceText = Format-KeyValueObject (Get-OptionalValue $modsNode 'bySource')
            $lines.Add("- Mods: app total $([int]$modsNode.total) ($sourceText); direct $([int](Get-SafeCount $game 'direct.mods.descriptorFiles')) descriptor file(s) + $([int](Get-SafeCount $game 'direct.mods.descriptorDirs')) descriptor/metadata dir(s), unique candidates $([int](Get-SafeCount $game 'direct.mods.candidateUniqueIds')).")
        } else {
            $lines.Add("- Mods: $((Get-SafeCount $game 'app.mods.error' 'NOT_EXPOSED'))")
        }
        $workshopNode = Get-SafeCount $game 'app.workshop'
        if ($null -ne $workshopNode -and $null -ne (Get-OptionalValue $workshopNode 'total')) {
            $lines.Add("- Workshop: app installed $([int]$workshopNode.total) (preview $([int](Get-OptionalValue $workshopNode 'withPreview' 0)), dependencies $([int](Get-OptionalValue $workshopNode 'withDependencies' 0)), update flagged $([int](Get-OptionalValue $workshopNode 'updateAvailable' 0))); direct unique portable folders $([int](Get-SafeCount $game 'direct.workshop.expectedUniqueItems')).")
        } else {
            $lines.Add("- Workshop: $((Get-SafeCount $game 'app.workshop.error' 'NOT_EXPOSED'))")
        }
        $dlcNode = Get-SafeCount $game 'app.dlc'
        if ($null -ne $dlcNode -and $null -ne (Get-OptionalValue $dlcNode 'total')) {
            $states = Format-KeyValueObject (Get-OptionalValue $dlcNode 'contentStates')
            $patchNote = [string](Get-SafeCount $game 'app.dlc.patch.note' '')
            $lines.Add("- DLC: app $([int]$dlcNode.total) (enabled $([int](Get-OptionalValue $dlcNode 'enabled' 0)), manageable $([int](Get-OptionalValue $dlcNode 'manageable' 0)), ownership unknown $([int](Get-OptionalValue $dlcNode 'ownedUnknown' 0)); states: $states); raw descriptor files $([int](Get-SafeCount $game 'direct.dlc.allDescriptorFiles')) (dlc $([int](Get-SafeCount $game 'direct.dlc.dlcFiles')), dlc.json $([int](Get-SafeCount $game 'direct.dlc.dlcJsonFiles'))). Patch: $patchNote")
        } else {
            $lines.Add("- DLC: $((Get-SafeCount $game 'app.dlc.error' 'NOT_EXPOSED'))")
        }
        $savesNode = Get-SafeCount $game 'app.saves'
        if ($null -ne $savesNode -and $null -ne (Get-OptionalValue $savesNode 'total')) {
            $saveDirCount = @(Get-SafeCount $game 'direct.saves.directories' @()).Count
            $lines.Add("- Saves: app $([int]$savesNode.total) parsed; direct $([int](Get-SafeCount $game 'direct.saves.matchingFiles')) matching file(s) in $saveDirCount existing save director(ies).")
        } else {
            $lines.Add("- Saves: $((Get-SafeCount $game 'app.saves.error' 'NOT_EXPOSED'))")
        }
        $achNode = Get-SafeCount $game 'app.achievements'
        if ($null -ne $achNode -and $null -ne (Get-OptionalValue $achNode 'total')) {
            $availability = [string](Get-OptionalValue $achNode 'availability' 'unknown')
            $warning = [string](Get-OptionalValue $achNode 'warning' '')
            $lines.Add("- Achievements: app $([int]$achNode.total) entries (unlocked $([int](Get-OptionalValue $achNode 'unlocked' 0)), hidden $([int](Get-OptionalValue $achNode 'hidden' 0)), availability ``$availability``, language ``$([string](Get-OptionalValue $achNode 'language' ''))``); direct $([int](Get-SafeCount $game 'direct.achievements.scriptFiles')) script file(s), $([int](Get-SafeCount $game 'direct.achievements.definitionBlocks')) top-level block(s).$warning")
        } else {
            $lines.Add("- Achievements: $((Get-SafeCount $game 'app.achievements.error' 'NOT_EXPOSED'))")
        }
        $crashNode = Get-SafeCount $game 'app.crash'
        if ($null -ne $crashNode -and $null -ne (Get-OptionalValue $crashNode 'findings')) {
            $lines.Add("- Crash analysis: app $([int](Get-OptionalValue $crashNode 'logs' 0)) log(s), $([int](Get-OptionalValue $crashNode 'bundles' 0)) bundle(s), $([int]$crashNode.findings) finding(s); direct $([int](Get-SafeCount $game 'direct.crash.bundleDirs')) bundle dir(s), $([int](Get-SafeCount $game 'direct.crash.logArtifacts')) log-like artifact(s).")
        } else {
            $lines.Add("- Crash analysis: $((Get-SafeCount $game 'app.crash.error' 'NOT_EXPOSED'))")
        }
        $lines.Add('')
    }
    $lines.Add('## Interpretation')
    $lines.Add('')
    $lines.Add('- A `Δ` for DLC is expected when raw descriptor files include malformed/unparseable entries that the parser deliberately skips.')
    $lines.Add('- A `Δ` for mods is expected when a registry `.mod` descriptor and an installed directory/content row resolve to one merged catalog item (the app count is deduplicated).')
    $lines.Add('- A `Δ` for saves is expected when a file cannot be opened/parsed by the summary layer; direct count is the raw extension count.')
    $lines.Add('- Achievement direct blocks are an independent top-level brace count before localization/icon enrichment; the app adds any cache-only entries when an app cache is supplied.')
    $lines.Add('- Crash log counts are bounded and deduplicated by the app; crash finding counts are heuristic and have no standalone direct-file equivalent, so the direct column reports observable artifacts only.')
    $lines.Add('- The probe never launches a game and never validates in-game loading; it establishes real local inventory alignment only.')
    $lines.Add('')
    return ($lines -join "`n")
}

$document = $null
$backendLabel = ''
$rustFailure = $null
$overall = 'FAIL'
$exitCode = 2

try {
    [System.IO.Directory]::CreateDirectory($tempRoot) | Out-Null
    Write-Log "Repository: $repoRoot"
    Write-Log "Isolated probe temp root: $tempRoot"
    Write-Log "Output JSON: $OutJson"

    $usedFallback = $false
    if ($Backend -in @('Auto', 'RustTest')) {
        $rust = Invoke-RustProbe
        if ($rust.ok) {
            $document = $rust.document
            $backendLabel = 'rust-test'
        } else {
            $rustFailure = if ($rust.error) { [string]$rust.error } else { "cargo test exited with $($rust.result.exitCode)" }
            if ($Backend -eq 'RustTest') {
                throw "Rust real-data probe failed: $rustFailure"
            }
            Write-Log "Falling back to MCP inventory path because Rust probe failed: $rustFailure"
            $usedFallback = $true
        }
    } else {
        $usedFallback = $true
    }

    if ($usedFallback) {
        $document = Invoke-McpProbe
        $document = ConvertTo-PlainObject $document
        $document = Add-DirectCountsToMcpDocument -Document $document
        $backendLabel = 'mcp-fallback'
    }

    if ($null -eq $document) {
        throw 'Probe produced no document.'
    }
    $document | Add-Member -NotePropertyName capturedUtc -NotePropertyValue ((Get-Date).ToUniversalTime().ToString('o')) -Force
    $document | Add-Member -NotePropertyName backend -NotePropertyValue $backendLabel -Force
    if ($rustFailure) {
        $document | Add-Member -NotePropertyName rustProbeFailure -NotePropertyValue $rustFailure -Force
    }

    $gamesRaw = Get-OptionalValue $document 'games' @()
    $games = @($gamesRaw)
    $gameCount = [int](Get-OptionalValue $document 'gameCount' $games.Count)
    $partial = $false
    foreach ($game in $games) {
        foreach ($domain in @('mods', 'workshop', 'dlc', 'saves', 'achievements', 'crash')) {
            $node = Get-SafeCount $game "app.$domain"
            $ok = Get-OptionalValue $node 'ok' $null
            if ($null -eq $ok) { $partial = $true }
            elseif ($ok -eq $false) { $partial = $true }
        }
    }
    if ($gameCount -eq 0) {
        $overall = 'EMPTY'
        $exitCode = 3
    } elseif ($partial) {
        $overall = 'PARTIAL'
        $exitCode = 0
    } else {
        $overall = 'COMPLETE'
        $exitCode = 0
    }
    $document | Add-Member -NotePropertyName probeResult -NotePropertyValue $overall -Force

    $jsonText = $document | ConvertTo-Json -Depth 20
    Write-Utf8NoBom -Path $OutJson -Content ($jsonText + "`n")
    $markdown = Build-MarkdownReport -Document $document -BackendLabel $backendLabel -RustFailure $rustFailure
    Write-Utf8NoBom -Path $OutMarkdown -Content ($markdown + "`n")
    Write-Log "Wrote JSON: $OutJson"
    Write-Log "Wrote Markdown: $OutMarkdown"
    Write-Log "PROBE_RESULT=$overall GAMES=$gameCount BACKEND=$backendLabel"
    Write-Host "PROBE_RESULT=$overall"
} catch {
    $message = $_.Exception.Message
    Write-Log "PROBE_RESULT=FAIL: $message"
    $errorDoc = [ordered]@{
        schemaVersion = 1
        mode = 'failed'
        readOnly = $true
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        probeResult = 'FAIL'
        error = $message
        gameCount = 0
        games = @()
    }
    try {
        Write-Utf8NoBom -Path $OutJson -Content (($errorDoc | ConvertTo-Json -Depth 10) + "`n")
        Write-Utf8NoBom -Path $OutMarkdown -Content ("# Real Data Inventory Probe`n`nPROBE_RESULT=FAIL`n`n- Error: $message`n")
    } catch {}
    Write-Host 'PROBE_RESULT=FAIL'
    $exitCode = 2
} finally {
    Write-Utf8NoBom -Path $OutLog -Content (($transcript -join "`r`n") + "`r`n")
    if (-not $KeepTemp -and (Test-Path -LiteralPath $tempRoot)) {
        $fullTemp = [System.IO.Path]::GetFullPath($tempRoot)
        $systemTemp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
        if ($fullTemp.StartsWith($systemTemp, [System.StringComparison]::OrdinalIgnoreCase) -and
            (Split-Path -Leaf $fullTemp).StartsWith('pdxnext-real-data-probe-')) {
            try { Remove-Item -LiteralPath $fullTemp -Recurse -Force } catch {}
        }
    }
}

exit $exitCode
