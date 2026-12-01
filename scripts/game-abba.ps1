#Requires -Version 7.0
# An ABBA comparison of the D3D12 runtime in game (docs/measuring_fps.md, section 3): gate runs
# (scripts\game-gate.ps1) in a balanced order, then tools\d3d12_ab_compare.py over the measured ones.
#
#   One exe, two settings (this checkout's exe, one data folder):
#     pwsh -NoProfile -File scripts\game-abba.ps1 -Game <dir> -DataTemplate <dir> -Out <dir> -Data <dir> -MoreA 'LEONIDA_X=0' -MoreB 'LEONIDA_X=1'
#   Two builds (each arm runs its own checkout's gate and exe, with a data folder of its own: their caches differ):
#     pwsh -NoProfile -File scripts\game-abba.ps1 -Game <dir> -DataTemplate <dir> -Out <dir> -CheckoutA <dir> -DataA <dir> -CheckoutB <dir> -DataB <dir>
#
# The order comes from `d3d12_ab_compare.py plan`: warm-up runs of each arm, discarded runs, then -Pairs pairs in
# ABBA order. Each measured run is checked with `d3d12_ab_compare.py check`: its gate passed, the pipeline cache was
# warm before the measured window, its exe is the one its arm started with, and its arm's own -MoreA/-MoreB settings
# show in the runtime's settings line when the runtime writes one. A run that fails a check gets an ab-excluded.txt
# (the comparison leaves it out) and its slot runs again, -Retry times (1). Runs go to <Out>\runs; <Out> gets
# abba.json (what ran, what was left out and why), comparison.txt and comparison.json.
# Options: -Pairs (4), -WorldSeconds (300), -MaxMinutes (45), -More (both arms), -PlayArgs, -Python, -DryRun (prints
# the plan and every gate command, starts nothing). Two arms at 4 pairs and 300 s are 11 or 12 runs: about an hour.
param(
    [string]$Game = '',
    [string]$DataTemplate = '',
    [string]$Out = '',
    [string]$Data = '',
    [string]$DataA = '',
    [string]$DataB = '',
    [string]$CheckoutA = '',
    [string]$CheckoutB = '',
    [string]$MoreA = '',
    [string]$MoreB = '',
    [string]$More = '',
    [int]$Pairs = 4,
    [int]$WorldSeconds = 300,
    [int]$MaxMinutes = 45,
    [string]$PlayArgs = '',
    [int]$Retry = 1,
    [string]$Python = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$compare = Join-Path $repo 'tools\d3d12_ab_compare.py'
if (-not $Python) { $Python = (Get-Command python -ErrorAction Stop).Source }
$pwsh = (Get-Process -Id $PID).Path

foreach ($need in 'Game', 'DataTemplate', 'Out') {
    if (-not (Get-Variable $need -ValueOnly)) { throw "-$need is needed" }
}
if (-not $CheckoutA) { $CheckoutA = $repo }
if (-not $CheckoutB) { $CheckoutB = $repo }
$CheckoutA = (Resolve-Path $CheckoutA).Path
$CheckoutB = (Resolve-Path $CheckoutB).Path
$builds = $CheckoutA -ne $CheckoutB
if ($builds) {
    if (-not $DataA -or -not $DataB) { throw 'two builds need -DataA and -DataB: their caches differ' }
    if ([IO.Path]::GetFullPath($DataA) -eq [IO.Path]::GetFullPath($DataB)) {
        throw '-DataA and -DataB are one folder: two builds would share their caches'
    }
} else {
    if (-not $Data) { throw 'one exe with two settings needs -Data' }
    if (-not $MoreA -and -not $MoreB) { throw 'one exe and neither -MoreA nor -MoreB: the arms would be the same' }
    $DataA = $Data
    $DataB = $Data
}
if ($Pairs -lt 2) { throw '-Pairs is 2 or more (4 for a verdict from pairs)' }
$Out = [IO.Path]::GetFullPath($Out)
foreach ($checkout in $CheckoutA, $CheckoutB) {
    if (($Out + '\').StartsWith($checkout + '\', [StringComparison]::OrdinalIgnoreCase)) { throw "-Out is inside a checkout: $Out" }
}
$root = Join-Path $Out 'runs'

$planArgs = @('-I', $compare, 'plan', '--pairs', $Pairs, '--json')
if (-not $builds) { $planArgs += '--switch' }
$order = (& $Python @planArgs | Out-String) | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'd3d12_ab_compare.py plan failed' }
$slots = @($order.warm_up_and_discarded | ForEach-Object { [pscustomobject]@{ Kind = ($_ -split ' ')[0]; Arm = ($_ -split ' ')[-1] } }) +
    @($order.measured | ForEach-Object { [pscustomobject]@{ Kind = 'measured'; Arm = $_ } })
"mode: $(if ($builds) { 'two builds' } else { 'one exe, two settings' }); $($slots.Count) runs, $Pairs pairs"

$record = [ordered]@{ schema = 'leonida-abba-run/1'; builds = $builds; pairs = $Pairs; world_seconds = $WorldSeconds; runs = @() }
$exes = @{}
$measured = @()
$index = 0
foreach ($slot in $slots) {
    $index++
    $own = if ($slot.Arm -eq 'A') { $MoreA } else { $MoreB }
    $settings = (@($More, $own) | Where-Object { $_ }) -join ';'
    $gate = Join-Path $(if ($slot.Arm -eq 'A') { $CheckoutA } else { $CheckoutB }) 'scripts\game-gate.ps1'
    $armData = if ($slot.Arm -eq 'A') { $DataA } else { $DataB }
    for ($attempt = 0; $attempt -le $Retry; $attempt++) {
        $label = '{0:00}-{1}-{2}' -f $index, $slot.Kind, $slot.Arm
        if ($attempt) { $label += "-retry$attempt" }
        $dir = Join-Path $root $label
        $gateArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $gate, 'run', '-Game', $Game, '-Data', $armData,
            '-DataTemplate', $DataTemplate, '-Name', $label, '-RunRoot', $root, '-RunDir', $dir, '-WorldSeconds', $WorldSeconds,
            '-MaxMinutes', $MaxMinutes, '-More', $settings, '-PlayArgs', $PlayArgs, '-Python', $Python)
        if ($DryRun) {
            "$index $($slot.Kind) $($slot.Arm): $gate run -Name $label -Data $armData -More '$settings'"
            if ($slot.Kind -eq 'measured') { $measured += "$($slot.Arm):$dir" }
            break
        }
        "run $index/$($slots.Count) $($slot.Kind) $($slot.Arm)$(if ($attempt) { ", again" })..."
        & $pwsh @gateArgs | Out-Host
        $runFile = Join-Path $dir 'run.json'
        if (-not (Test-Path $runFile)) { throw "the gate did not start $label (exit $LASTEXITCODE)" }
        $exe = (Get-Content $runFile -Raw | ConvertFrom-Json).exe_sha16
        if (-not $exes.ContainsKey($slot.Arm)) { $exes[$slot.Arm] = $exe }
        $checkArgs = @('-I', $compare, 'check', $dir, '--exe', $exes[$slot.Arm])
        foreach ($item in ($own -split ';' | ForEach-Object { $_.Trim() } | Where-Object { $_ })) { $checkArgs += @('--setting', $item) }
        $seen = (& $Python @checkArgs | Out-String) | ConvertFrom-Json
        $why = if ($slot.Kind -eq 'measured') { $seen.excluded } else { $null }
        $record.runs += [ordered]@{ position = $index; kind = $slot.Kind; arm = $slot.Arm; folder = $label; exe = $exe; left_out = $why }
        if ($why) {
            Set-Content (Join-Path $dir 'ab-excluded.txt') $why -Encoding utf8
            "  left out: $why"
            if ($attempt -lt $Retry) { continue }
        }
        if ($slot.Kind -eq 'measured') { $measured += "$($slot.Arm):$dir" }
        break
    }
}

if ($DryRun) {
    "then: $Python -I $compare abba $($measured -join ' ')"
    exit 0
}
New-Item -ItemType Directory -Force $Out | Out-Null
$record | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $Out 'abba.json') -Encoding utf8
$text = & $Python -I $compare abba @measured | Out-String
& $Python -I $compare abba @measured --json | Out-String | Set-Content (Join-Path $Out 'comparison.json') -Encoding utf8
Set-Content (Join-Path $Out 'comparison.txt') $text -Encoding utf8
$text
