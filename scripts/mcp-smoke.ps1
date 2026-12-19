param(
    [string]$McpExe = (Join-Path $PSScriptRoot '..\target\release\pdxnext-mcp.exe'),
    [string]$OutJson = (Join-Path $PSScriptRoot '..\evidence\qa\mcp-smoke.json'),
    [string]$LogPath = (Join-Path $PSScriptRoot '..\evidence\qa\mcp-smoke.log'),
    [switch]$KeepTemp
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$McpExe = [System.IO.Path]::GetFullPath($McpExe)
$OutJson = [System.IO.Path]::GetFullPath($OutJson)
$LogPath = [System.IO.Path]::GetFullPath($LogPath)
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('pdxnext-mcp-smoke-' + [guid]::NewGuid().ToString('N'))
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

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw "ASSERTION FAILED: $Message" }
}

function Get-Sha256Lower {
    param([string]$Text)
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($Text)
    $digest = [System.Security.Cryptography.SHA256]::HashData($bytes)
    return ([System.Convert]::ToHexString($digest)).ToLowerInvariant()
}

function Invoke-McpSession {
    param(
        [string]$Executable,
        [string]$DataRoot,
        [bool]$Enabled,
        [string]$AccessKey,
        [object[]]$Calls
    )
    $arguments = [System.Collections.Generic.List[string]]::new()
    foreach ($argument in @('--data-root', $DataRoot, '--enabled', $Enabled.ToString().ToLowerInvariant(), '--legacy-read-only', 'true')) {
        $arguments.Add($argument)
    }
    if (-not [string]::IsNullOrWhiteSpace($AccessKey)) {
        $arguments.Add('--access-key')
        $arguments.Add($AccessKey)
    }
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Executable
    foreach ($argument in $arguments) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardInput = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.WorkingDirectory = $repoRoot
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    [System.IO.Directory]::CreateDirectory($DataRoot) | Out-Null
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$process.Start()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $responses = [System.Collections.Generic.List[object]]::new()
    try {
        $id = 0
        $requests = [System.Collections.Generic.List[object]]::new()
        $requests.Add([ordered]@{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = [ordered]@{} })
        foreach ($call in $Calls) {
            $id++
            $requests.Add([ordered]@{
                jsonrpc = '2.0'
                id = 2 + $id
                method = $call.method
                params = $call.params
            })
        }
        foreach ($request in $requests) {
            $line = $request | ConvertTo-Json -Compress -Depth 20
            $process.StandardInput.WriteLine($line)
            $process.StandardInput.Flush()
            $responseLine = $process.StandardOutput.ReadLine()
            if ([string]::IsNullOrWhiteSpace($responseLine)) {
                throw "MCP closed stdout before responding to id $($request.id)."
            }
            $responses.Add(($responseLine | ConvertFrom-Json))
        }
    } finally {
        try { $process.StandardInput.Close() } catch {}
        if (-not $process.WaitForExit(5000)) {
            try { $process.Kill() } catch {}
            [void]$process.WaitForExit(5000)
        }
    }
    $stderr = $stderrTask.GetAwaiter().GetResult()
    return [ordered]@{
        exitCode = $process.ExitCode
        elapsedMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 1)
        stderr = $stderr.Trim()
        responses = @($responses.ToArray())
    }
}

function Get-ToolCallResult {
    param($Response)
    if ($null -ne $Response.PSObject.Properties['error']) {
        throw "JSON-RPC error: $($Response.error.message)"
    }
    $result = $Response.result
    $text = if ($null -ne $result.content -and $result.content.Count -gt 0) {
        [string]$result.content[0].text
    } else {
        ''
    }
    return [ordered]@{
        isError = [bool]$result.isError
        text = $text
    }
}

$resultDocument = $null
$overall = 'FAIL'
$exitCode = 1

try {
    Write-Log "Repository: $repoRoot"
    Write-Log "MCP executable: $McpExe"
    Assert-True (Test-Path -LiteralPath $McpExe -PathType Leaf) "MCP executable missing: $McpExe"
    [System.IO.Directory]::CreateDirectory($tempRoot) | Out-Null

    # 1. Enabled, no key: read-only tools visible, write denied.
    $readOnlyRoot = Join-Path $tempRoot 'read-only'
    $readOnly = Invoke-McpSession -Executable $McpExe -DataRoot $readOnlyRoot -Enabled $true -AccessKey '' -Calls @(
        @{ method = 'tools/list'; params = [ordered]@{} },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'get_mcp_status'; arguments = [ordered]@{} } },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'list_games'; arguments = [ordered]@{} } },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'set_setting'; arguments = [ordered]@{ key = 'compact_lists'; value = $true } } }
    )
    Assert-True ($readOnly.exitCode -eq 0) "Read-only MCP session exited $($readOnly.exitCode)."
    $readOnlyTools = @($readOnly.responses[1].result.tools | ForEach-Object { [string]$_.name })
    Assert-True ($readOnlyTools.Count -gt 0) 'Enabled read-only tools/list returned no tools.'
    Assert-True (($readOnlyTools -contains 'list_games') -and ($readOnlyTools -contains 'list_mods')) 'Core read tools are missing.'
    Assert-True (-not ($readOnlyTools -contains 'set_setting')) 'Write tool set_setting must not be exposed without write key/mode.'
    $statusValue = Get-ToolCallResult $readOnly.responses[2]
    Assert-True (-not $statusValue.isError) "get_mcp_status failed: $($statusValue.text)"
    $gamesValue = Get-ToolCallResult $readOnly.responses[3]
    Assert-True (-not $gamesValue.isError) "list_games failed: $($gamesValue.text)"
    $games = @($gamesValue.text | ConvertFrom-Json)
    Assert-True ($games.Count -ge 1) "list_games returned $($games.Count) games."
    $deniedWrite = Get-ToolCallResult $readOnly.responses[4]
    Assert-True $deniedWrite.isError 'set_setting without a valid key must be denied.'
    Assert-True ($deniedWrite.text -match '密钥|读写|access') "Unexpected write-denial message: $($deniedWrite.text)"
    Write-Log "Read-only session PASS: tools=$($readOnlyTools.Count), games=$($games.Count), writeDenied=true"

    # 2. Enabled, valid key + write mode: tools expand and write persists.
    $accessKey = 'pdxmcp_' + [guid]::NewGuid().ToString('N')
    $writeRoot = Join-Path $tempRoot 'authorized-write'
    [System.IO.Directory]::CreateDirectory($writeRoot) | Out-Null
    $settings = [ordered]@{
        language = 'zh-CN'
        theme = 'midnight'
        compact_lists = $false
        auto_check_updates = $false
        online_images_enabled = $false
        mcp_enabled = $true
        mcp_read_write_enabled = $true
        mcp_access_key_sha256 = (Get-Sha256Lower $accessKey)
        mcp_key_label = 'qa-smoke'
        mcp_legacy_read_only = $true
    }
    Write-Utf8NoBom -Path (Join-Path $writeRoot 'settings.json') -Content (($settings | ConvertTo-Json -Depth 10) + "`n")
    $authorized = Invoke-McpSession -Executable $McpExe -DataRoot $writeRoot -Enabled $true -AccessKey $accessKey -Calls @(
        @{ method = 'tools/list'; params = [ordered]@{} },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'set_setting'; arguments = [ordered]@{ key = 'compact_lists'; value = $true } } },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'set_setting'; arguments = [ordered]@{ key = 'not_allowed'; value = 'x' } } },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'list_mods'; arguments = [ordered]@{ game_id = 'ck3'; search = 'zzz-no-such-mod-qa' } } },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'get_mcp_status'; arguments = [ordered]@{} } }
    )
    Assert-True ($authorized.exitCode -eq 0) "Authorized MCP session exited $($authorized.exitCode)."
    $authorizedTools = @($authorized.responses[1].result.tools | ForEach-Object { [string]$_.name })
    Assert-True ($authorizedTools -contains 'set_setting') 'Write key + write mode must expose set_setting.'
    $writeAllowed = Get-ToolCallResult $authorized.responses[2]
    Assert-True (-not $writeAllowed.isError) "Authorized set_setting failed: $($writeAllowed.text)"
    $disallowed = Get-ToolCallResult $authorized.responses[3]
    Assert-True $disallowed.isError 'Non-whitelisted setting key must be rejected.'
    $searchValue = Get-ToolCallResult $authorized.responses[4]
    Assert-True (-not $searchValue.isError) "list_mods search failed: $($searchValue.text)"
    $searchRows = @($searchValue.text | ConvertFrom-Json)
    Assert-True ($searchRows.Count -eq 0) "Impossible search returned $($searchRows.Count) rows."
    $savedSettings = Get-Content -LiteralPath (Join-Path $writeRoot 'settings.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ([bool]$savedSettings.compact_lists) 'Authorized set_setting did not persist to settings.json.'
    $statusValue = Get-ToolCallResult $authorized.responses[5]
    Assert-True (-not $statusValue.isError) "Authorized get_mcp_status failed: $($statusValue.text)"
    $mcpStatus = $statusValue.text | ConvertFrom-Json
    Assert-True ([bool]$mcpStatus.running) 'get_mcp_status should report running=true.'
    Assert-True ([bool]$mcpStatus.key_configured) 'get_mcp_status should report key_configured=true.'
    Assert-True ([bool]$mcpStatus.read_write_enabled) 'get_mcp_status should report read_write_enabled=true.'
    $statusCalls = @($mcpStatus.recent_calls)
    Assert-True ($statusCalls.Count -eq 3) "get_mcp_status expected 3 prior calls, got $($statusCalls.Count)."
    Write-Log "Authorized write session PASS: tools=$($authorizedTools.Count), persisted=true, disallowedKeyRejected=true, searchMiss=true, statusCalls=$($statusCalls.Count)"

    # 3. Wrong key: write tools stay hidden/denied even when read/write mode is enabled.
    $wrongKey = 'pdxmcp_' + [guid]::NewGuid().ToString('N')
    $wrongKeySession = Invoke-McpSession -Executable $McpExe -DataRoot $writeRoot -Enabled $true -AccessKey $wrongKey -Calls @(
        @{ method = 'tools/list'; params = [ordered]@{} },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'set_setting'; arguments = [ordered]@{ key = 'compact_lists'; value = $false } } }
    )
    Assert-True ($wrongKeySession.exitCode -eq 0) "Wrong-key MCP session exited $($wrongKeySession.exitCode)."
    $wrongKeyTools = @($wrongKeySession.responses[1].result.tools | ForEach-Object { [string]$_.name })
    Assert-True (-not ($wrongKeyTools -contains 'set_setting')) 'Wrong key must not expose set_setting.'
    $wrongKeyWrite = Get-ToolCallResult $wrongKeySession.responses[2]
    Assert-True $wrongKeyWrite.isError 'Wrong key must not authorize set_setting.'
    $settingsAfterWrongKey = Get-Content -LiteralPath (Join-Path $writeRoot 'settings.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ([bool]$settingsAfterWrongKey.compact_lists) 'Wrong-key write attempt must not alter settings.json.'
    Write-Log "Wrong-key session PASS: readOnlyTools=$($wrongKeyTools.Count), writeDenied=true, settingsUnchanged=true"

    # 4. Audit trail and secret-at-rest checks.
    $settingsText = Get-Content -LiteralPath (Join-Path $writeRoot 'settings.json') -Raw -Encoding UTF8
    Assert-True ($settingsText -notmatch [regex]::Escape($accessKey)) 'Plaintext access key must not be stored in settings.json.'
    Assert-True ($settingsText -match [regex]::Escape((Get-Sha256Lower $accessKey))) 'settings.json must store the SHA-256 key digest.'
    $auditPath = Join-Path $writeRoot 'mcp-calls.jsonl'
    Assert-True (Test-Path -LiteralPath $auditPath -PathType Leaf) 'MCP audit log mcp-calls.jsonl was not created.'
    $auditText = Get-Content -LiteralPath $auditPath -Raw -Encoding UTF8
    Assert-True ($auditText -notmatch [regex]::Escape($accessKey)) 'Plaintext access key leaked into mcp-calls.jsonl.'
    Assert-True ($auditText -notmatch [regex]::Escape($wrongKey)) 'Wrong access key leaked into mcp-calls.jsonl.'
    $auditRecords = @($auditText -split "`r?`n" | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | ForEach-Object { $_ | ConvertFrom-Json })
    Assert-True ($auditRecords.Count -eq 5) "MCP audit log expected 5 records, got $($auditRecords.Count)."
    Assert-True ($auditRecords[0].tool -eq 'set_setting' -and $auditRecords[0].ok) 'Audit record 0 should be the successful set_setting.'
    Assert-True ($auditRecords[1].tool -eq 'set_setting' -and -not $auditRecords[1].ok) 'Audit record 1 should be the rejected non-whitelisted setting.'
    Assert-True ($auditRecords[2].tool -eq 'list_mods' -and $auditRecords[2].ok) 'Audit record 2 should be the successful list_mods.'
    Assert-True ($auditRecords[3].tool -eq 'get_mcp_status' -and $auditRecords[3].ok) 'Audit record 3 should be the successful get_mcp_status.'
    Assert-True ($auditRecords[4].tool -eq 'set_setting' -and -not $auditRecords[4].ok) 'Audit record 4 should be the wrong-key write denial.'
    $auditOkCount = @($auditRecords | Where-Object { [bool]$_.ok }).Count
    $auditErrorCount = @($auditRecords | Where-Object { -not [bool]$_.ok }).Count
    Write-Log "Audit/secret checks PASS: records=$($auditRecords.Count), ok=$auditOkCount, errors=$auditErrorCount, plaintextKeyAbsent=true"

    # 5. Disabled: no tools and calls return an explicit error.
    $disabledRoot = Join-Path $tempRoot 'disabled'
    $disabled = Invoke-McpSession -Executable $McpExe -DataRoot $disabledRoot -Enabled $false -AccessKey '' -Calls @(
        @{ method = 'tools/list'; params = [ordered]@{} },
        @{ method = 'tools/call'; params = [ordered]@{ name = 'list_games'; arguments = [ordered]@{} } }
    )
    $disabledTools = @($disabled.responses[1].result.tools)
    Assert-True ($disabledTools.Count -eq 0) 'Disabled MCP must return an empty tools list.'
    $disabledCall = Get-ToolCallResult $disabled.responses[2]
    Assert-True $disabledCall.isError 'Disabled MCP call must fail.'
    $disabledAuditPath = Join-Path $disabledRoot 'mcp-calls.jsonl'
    Assert-True (Test-Path -LiteralPath $disabledAuditPath -PathType Leaf) 'Disabled call should still append an audit record.'
    $disabledAudit = @(Get-Content -LiteralPath $disabledAuditPath -Raw -Encoding UTF8 | ConvertFrom-Json)
    Assert-True ($disabledAudit.Count -eq 1 -and $disabledAudit[0].tool -eq 'list_games' -and -not $disabledAudit[0].ok) 'Disabled call audit record is unexpected.'
    Write-Log 'Disabled session PASS: tools=0, callsRejected=true, auditRejected=true'

    $overall = 'PASS'
    $exitCode = 0
    $resultDocument = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        result = $overall
        executable = $McpExe
        isolatedRoot = $tempRoot
        readOnly = [ordered]@{
            toolCount = $readOnlyTools.Count
            tools = $readOnlyTools
            gameCount = $games.Count
            gameIds = @($games | ForEach-Object { [string]$_.id })
            writeDenied = $deniedWrite.isError
            denialMessage = $deniedWrite.text
            elapsedMs = $readOnly.elapsedMs
        }
        authorizedWrite = [ordered]@{
            toolCount = $authorizedTools.Count
            containsSetSetting = ($authorizedTools -contains 'set_setting')
            persistedCompactLists = [bool]$savedSettings.compact_lists
            nonWhitelistedKeyRejected = $disallowed.isError
            impossibleSearchCount = $searchRows.Count
            statusRunning = [bool]$mcpStatus.running
            statusKeyConfigured = [bool]$mcpStatus.key_configured
            statusReadWriteEnabled = [bool]$mcpStatus.read_write_enabled
            statusPriorCalls = $statusCalls.Count
            elapsedMs = $authorized.elapsedMs
        }
        wrongKey = [ordered]@{
            toolCount = $wrongKeyTools.Count
            containsSetSetting = ($wrongKeyTools -contains 'set_setting')
            writeDenied = $wrongKeyWrite.isError
            settingsUnchanged = [bool]$settingsAfterWrongKey.compact_lists
            elapsedMs = $wrongKeySession.elapsedMs
        }
        audit = [ordered]@{
            file = 'authorized-write\mcp-calls.jsonl'
            recordCount = $auditRecords.Count
            okCount = $auditOkCount
            errorCount = $auditErrorCount
            tools = @($auditRecords | ForEach-Object { [string]$_.tool })
            plaintextAccessKeyAbsent = ($auditText -notmatch [regex]::Escape($accessKey))
            plaintextAccessKeyAbsentFromSettings = ($settingsText -notmatch [regex]::Escape($accessKey))
        }
        disabled = [ordered]@{
            toolCount = $disabledTools.Count
            callRejected = $disabledCall.isError
            auditRejected = ($disabledAudit.Count -eq 1 -and -not $disabledAudit[0].ok)
            elapsedMs = $disabled.elapsedMs
        }
        cleanup = [ordered]@{
            tempRootRetained = [bool]$KeepTemp
        }
    }
    Write-Log "MCP_SMOKE_RESULT=PASS"
} catch {
    $message = $_.Exception.Message
    Write-Log "MCP_SMOKE_RESULT=FAIL: $message"
    $resultDocument = [ordered]@{
        schemaVersion = 1
        capturedUtc = (Get-Date).ToUniversalTime().ToString('o')
        result = 'FAIL'
        error = $message
        executable = $McpExe
        isolatedRoot = $tempRoot
    }
    $exitCode = 1
} finally {
    if (-not $KeepTemp -and (Test-Path -LiteralPath $tempRoot)) {
        $fullTemp = [System.IO.Path]::GetFullPath($tempRoot)
        $systemTemp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
        if ($fullTemp.StartsWith($systemTemp, [System.StringComparison]::OrdinalIgnoreCase) -and
            (Split-Path -Leaf $fullTemp).StartsWith('pdxnext-mcp-smoke-')) {
            try { Remove-Item -LiteralPath $fullTemp -Recurse -Force } catch {}
        }
    }
    try {
        $resultDocument | Add-Member -NotePropertyName cleanup -NotePropertyValue ([ordered]@{
            tempRootRemoved = (-not (Test-Path -LiteralPath $tempRoot))
            tempRootRetained = [bool]$KeepTemp
        }) -Force
        Write-Utf8NoBom -Path $OutJson -Content (($resultDocument | ConvertTo-Json -Depth 20) + "`n")
    } catch {}
    Write-Log "Evidence JSON: $OutJson"
    Write-Log "Transcript: $LogPath"
    Write-Utf8NoBom -Path $LogPath -Content (($transcript -join "`r`n") + "`r`n")
}

exit $exitCode
