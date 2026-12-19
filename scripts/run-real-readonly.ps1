param(
    [string]$UserDir = (Join-Path $env:USERPROFILE 'Documents\Paradox Interactive\Hearts of Iron IV'),
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\pdxnext-rust.exe')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Write-Host 'Read-only preflight for the real HOI4 user directory.'
pwsh -NoProfile -File (Join-Path $PSScriptRoot 'check-hoi4-user-dir.ps1') -UserDir $UserDir

if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw "Executable not found: $Exe"
}

$hashBefore = (Get-FileHash -LiteralPath (Join-Path $UserDir 'dlc_load.json') -Algorithm SHA256).Hash
Write-Host "dlc_load.json SHA256 before read: $hashBefore"
Write-Host 'Launching the app with --user-dir. Do not toggle any row; close the window after inspection.'
& $Exe --user-dir $UserDir
$hashAfter = (Get-FileHash -LiteralPath (Join-Path $UserDir 'dlc_load.json') -Algorithm SHA256).Hash
Write-Host "dlc_load.json SHA256 after read:  $hashAfter"
if ($hashBefore -ne $hashAfter) {
    throw 'Read-only inspection unexpectedly changed dlc_load.json!'
}
Write-Host 'READ_ONLY_PASS: config hash unchanged.'
