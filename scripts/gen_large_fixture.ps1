param(
    [int]$Count = 1000,
    [string]$OutputDir = (Join-Path $PSScriptRoot '..\fixtures\large'),
    [switch]$Force
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = [System.IO.Path]::GetFullPath($OutputDir)
if (Test-Path -LiteralPath $root) {
    if (-not $Force) {
        $entries = @(Get-ChildItem -LiteralPath $root -Force)
        if ($entries.Count -gt 1 -or ($entries.Count -eq 1 -and $entries[0].Name -ne '.gitignore')) {
            throw "Fixture directory '$root' is not empty; pass -Force to regenerate."
        }
    }
}

$modDir = Join-Path $root 'mod'
New-Item -ItemType Directory -Path $modDir -Force | Out-Null

$enabled = [System.Collections.Generic.List[string]]::new()
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)

for ($index = 1; $index -le $Count; $index++) {
    $id = 'ugc_{0}.mod' -f (9000000000 + $index)
    $title = if ($index % 97 -eq 0) { "模组 $index - Performance Sample" } else { "Benchmark Mod $index" }
    $steamId = 9000000000 + $index
    $lines = @(
        'version="1"',
        'tags={',
        '	"Gameplay"',
        '	"Quality of Life"',
        '}',
        "name=`"$title`"",
        'supported_version="1.15.*"',
        "path=`"mod/ugc_$steamId`"",
        "remote_file_id=`"$steamId`""
    )
    $content = ($lines -join "`r`n") + "`r`n"
    [System.IO.File]::WriteAllText((Join-Path $modDir $id), $content, $utf8NoBom)

    if ($index % 10 -eq 0) {
        $enabled.Add("mod/$id")
    }
}

$config = [ordered]@{
    disabled_dlc = @('dlc_benchmark')
    enabled_mods = $enabled
    benchmark = [ordered]@{
        generated_by = 'scripts/gen_large_fixture.ps1'
        count = $Count
        order = @(3, 2, 1)
    }
}
$json = $config | ConvertTo-Json -Depth 8
[System.IO.File]::WriteAllText((Join-Path $root 'dlc_load.json'), ($json + "`r`n"), $utf8NoBom)

Write-Host ("Generated {0} descriptors and {1} enabled entries at {2}" -f $Count, $enabled.Count, $root)
