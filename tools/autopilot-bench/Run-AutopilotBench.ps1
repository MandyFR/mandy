# The autopilot benchmark (README.md): copies mods\autopilot enabled, with bench.ini's settings, starts the title
# with the game actions on, waits for the laps, then writes a report of the laps: the mod's own figures per lap and
# the renderer's over the same time (fps, its 10th percentile, the presents' times, the preparation, errors).
param([string]$Ini = (Join-Path $PSScriptRoot 'bench.ini'))
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

# bench.ini, then LEONIDA_BENCH_<NAME> over it.
$cfg = @{}
foreach ($line in Get-Content $Ini) {
    $text = ($line -replace '#.*$', '').Trim()
    if ($text -match '^([a-z_]+)\s*=\s*(.*)$') { $cfg[$Matches[1]] = $Matches[2].Trim() }
}
foreach ($name in @($cfg.Keys)) {
    $over = [Environment]::GetEnvironmentVariable('LEONIDA_BENCH_' + $name.ToUpper())
    if ($over) { $cfg[$name] = $over }
}

$game = $cfg['game']
if (-not $game) { $game = Read-Host "The title's executable (game_scarlett_master.exe)" }
if (-not (Test-Path $game)) { throw "the title's executable is not at $game" }
$leonida = $cfg['leonida']
if (-not $leonida) {
    $built = Join-Path $repo 'target\x86_64-pc-windows-msvc\release\leonida.exe'
    if (-not (Test-Path $built)) { $built = Join-Path $repo 'target\release\leonida.exe' }
    $leonida = if (Test-Path $built) { $built } else { (Get-Command leonida.exe).Source }
}
$out = if ($cfg['out']) { $cfg['out'] } else { Join-Path $PSScriptRoot 'bench-out' }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$run = Join-Path $out $stamp
New-Item -ItemType Directory -Force $run | Out-Null

# The mod, enabled, with the benchmark asked of it.
$mods = Join-Path $run 'mods'
Copy-Item (Join-Path $repo 'mods\autopilot') (Join-Path $mods 'autopilot') -Recurse
$modDir = Join-Path $mods 'autopilot'
$json = Join-Path $modDir 'mod.json'
(Get-Content $json -Raw) -replace '"enabled":\s*false', '"enabled": true' | Set-Content $json -Encoding utf8
$set = [ordered]@{
    skip_menus = 'true'; autopilot_benchmark = 'true'; benchmark_laps = $cfg['laps']; benchmark_exit = $cfg['exit']
    vehicle = $cfg['vehicle']; style = $cfg['style']; no_npc = $cfg['no_npc']; no_damages = $cfg['no_damages']
    infinite_fuel = 'true'; spawn_vehicle = 'false'; start_on = 'false'
}
$lines = foreach ($line in Get-Content (Join-Path $modDir 'config.txt')) {
    if ($line -match '^([a-z_]+)\s*=' -and $set.Contains($Matches[1]) -and $set[$Matches[1]]) {
        "$($Matches[1]) = $($set[$Matches[1]])"
    } else { $line }
}
$lines | Set-Content (Join-Path $modDir 'config.txt') -Encoding utf8

# The run: the game actions on, the mods from the copy; every other LEONIDA_* set before stays as it is.
$env:LEONIDA_GAME_ACTIONS = '1'
$env:LEONIDA_MODS = $mods
$log = Join-Path $run 'leonida.log'
$started = Get-Date
"benchmark: $($cfg['laps']) lap(s), $($cfg['vehicle']), log in $log"
$p = Start-Process -FilePath $leonida -ArgumentList @('run', "`"$game`"", '--execute', '--', '-skipToIIS') `
    -WorkingDirectory (Split-Path $leonida) -NoNewWindow -PassThru `
    -RedirectStandardOutput "$log.out" -RedirectStandardError $log
# leonida starts itself again once: the run lasts as long as a leonida of that path does.
function Running { Get-Process leonida -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Resolve-Path $leonida).Path } }
Start-Sleep 5
$report = Join-Path $modDir 'benchmark-report.txt'
$limit = [int]$cfg['max_minutes']
while ((Running) -and ((Get-Date) - $started).TotalMinutes -lt $limit) { Start-Sleep 5 }
if (Running) { "stopped after $limit min"; Running | Stop-Process -Force }

# The report: the renderer's 5 s windows between the mod's first and last benchmark lines.
$clean = Get-Content $log, "$log.out" -ErrorAction SilentlyContinue | ForEach-Object { $_ -replace "$([char]27)\[[0-9;]*m", '' }
function At($l) { if ($l -match '^(\d{4}-\d\d-\d\dT[\d:.]+)Z') { [datetime]::Parse($Matches[1]) } }
$from = $clean | Where-Object { $_ -match 'Benchmark start:' } | Select-Object -First 1 | ForEach-Object { At $_ }
$to = $clean | Where-Object { $_ -match 'Benchmark: lap \d+ in' } | Select-Object -Last 1 | ForEach-Object { At $_ }
$fps = @(); $prep = @(); $p95 = @(); $p99 = @(); $longest = 0.0
foreach ($l in $clean) {
    $t = At $l
    if (-not $t -or -not $from -or -not $to -or $t -lt $from -or $t -gt $to) { continue }
    if ($l -match ' ([\d.]+) fps, [\d.]+ ms/frame \(([\d.]+) ms preparing') { $fps += [double]$Matches[1]; $prep += [double]$Matches[2] }
    if ($l -match 'times between presents over \d+ frames: .*95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)') {
        $p95 += [double]$Matches[1]; $p99 += [double]$Matches[2]; $longest = [math]::Max($longest, [double]$Matches[3])
    }
}
function Median($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) / 2)] } else { [double]::NaN } }
function Tenth($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) * 0.1)] } else { [double]::NaN } }
$errors = @($clean | Where-Object { $_ -match '^\S+\s+ERROR ' }).Count
$lost = @($clean | Where-Object { $_ -match 'device (removed|lost|hung)' }).Count
$vars = Get-ChildItem env:LEONIDA_* | Where-Object { $_.Name -notmatch '_DIR$|_PATH$|^LEONIDA_MODS$|^LEONIDA_BENCH_' } |
    ForEach-Object { "$($_.Name)=$($_.Value)" }
$summary = @(
    "# autopilot benchmark $stamp, leonida $((Get-Item $leonida).VersionInfo.FileVersion) $(git -C $repo rev-parse --short HEAD 2>$null)"
    "# settings: $(($vars | Sort-Object) -join ' ')"
    ''
    $(if (Test-Path $report) { Get-Content $report } else { '# the mod wrote no report (the laps were not driven to the end)' })
    ''
    '# the renderer over the laps (5 s windows):'
    $(if ($fps.Count) {
        'windows {0}, fps avg {1:N1}, fps 10th percentile {2:N1}, preparing median {3:N1} ms' -f $fps.Count, ($fps | Measure-Object -Average).Average, (Tenth $fps), (Median $prep)
        'present times: 95th percentile median {0:N1} ms, 99th median {1:N1} ms, longest {2:N1} ms' -f (Median $p95), (Median $p99), $longest
    } else { 'no window between the benchmark start and its last lap' })
    "errors $errors, device lost $lost"
)
$summary | Set-Content (Join-Path $run 'report.txt') -Encoding utf8
$summary
"report: $(Join-Path $run 'report.txt')"
