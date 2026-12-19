param(
    [string]$OutFile = (Join-Path $PSScriptRoot '..\target\evidence\build-evidence.txt'),
    [string]$Cargo = 'cargo'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Continue'

$outDir = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($OutFile))
New-Item -ItemType Directory -Path $outDir -Force | Out-Null

$commands = @(
    @('fmt', '--all', '--', '--check'),
    @('test', '--locked', '--offline'),
    @('build', '--release', '--locked', '--offline')
)

$lines = [System.Collections.Generic.List[string]]::new()
$lines.Add("Captured (UTC): $((Get-Date).ToUniversalTime().ToString('o'))")
$lines.Add("OS: $([System.Environment]::OSVersion.VersionString)")
$lines.Add("Rust: $((& $Cargo --version) 2>&1)")

$failed = $false
foreach ($arguments in $commands) {
    $label = "cargo $($arguments -join ' ')"
    $lines.Add('')
    $lines.Add("=== $label ===")
    $start = Get-Date
    $output = & $Cargo @arguments 2>&1 | Out-String
    $exit = $LASTEXITCODE
    $elapsed = (Get-Date) - $start
    $lines.Add($output.TrimEnd())
    $lines.Add("EXIT_CODE=$exit")
    $lines.Add("ELAPSED=$elapsed")
    if ($exit -ne 0) { $failed = $true }
}

[System.IO.File]::WriteAllLines([System.IO.Path]::GetFullPath($OutFile), $lines)
Write-Host "Wrote $OutFile"
if ($failed) { exit 1 }
