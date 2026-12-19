param([Parameter(Mandatory = $true)][string]$UserDir)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$dir = [System.IO.Path]::GetFullPath($UserDir)
if (-not (Test-Path -LiteralPath $dir -PathType Container)) {
    throw "HOI4 user directory not found: $dir"
}

$modDir = Join-Path $dir 'mod'
$config = Join-Path $dir 'dlc_load.json'
$descriptors = @()
if (Test-Path -LiteralPath $modDir -PathType Container) {
    $descriptors = @(Get-ChildItem -LiteralPath $modDir -File -Filter '*.mod')
}

[pscustomobject]@{
    UserDir = $dir
    ModDirectoryPresent = (Test-Path -LiteralPath $modDir -PathType Container)
    DescriptorCount = $descriptors.Count
    ConfigPresent = (Test-Path -LiteralPath $config -PathType Leaf)
    ConfigHash = if (Test-Path -LiteralPath $config -PathType Leaf) {
        (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash
    } else {
        $null
    }
    EnabledMods = if (Test-Path -LiteralPath $config -PathType Leaf) {
        try {
            $json = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json
            @($json.enabled_mods)
        } catch {
            @("<unparseable: $($_.Exception.Message)>")
        }
    } else {
        @()
    }
} | Format-List
