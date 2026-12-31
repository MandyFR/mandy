# The autopilot benchmark (README.md): copies mods\autopilot enabled, with bench.ini's settings, starts the title
# with the game actions on, waits for the laps, then writes a report of the laps: the mod's own figures per lap and
# the renderer's over the same time (fps, its 10th percentile, the presents' times, the preparation, errors).
# With LEONIDA_NATIVE=1 the native engine plays: its figures come from its own log (native.log, beside the report),
# with the card's memory in the preparation's place, as that engine says none.
#
# -Proof: a pattern (a regular expression) that a line of the playing engine's log must match: the line that says the
# measured setting is active. -Without: one that no line may match. A run that fails either has no figures in its
# report, but `# no measurement:` and why, and the exit code is 1; so has one of the native engine that lacks any.
param([string]$Ini = (Join-Path $PSScriptRoot 'bench.ini'), [string]$Proof = '', [string]$Without = '')
$ErrorActionPreference = 'Stop'
# (A pattern that is none ends it here, not after the laps.)
$null = [regex]$Proof; $null = [regex]$Without
# As leonida.exe reads the switch.
$native = "$env:LEONIDA_NATIVE".Trim() -notin '', '0', 'off', 'false', 'no'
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
if ($native) {
    # That engine takes a whole path for its log, and none inside the source tree (`policy.rs` of its core).
    $out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($out)
    for ($dir = $out; $dir; $dir = Split-Path $dir) {
        if (Test-Path (Join-Path $dir '.leonida-root')) {
            throw "$out is inside the source tree, where the native engine writes no log: set ``out`` in bench.ini (or -Out of the ABBA) to a folder elsewhere"
        }
    }
}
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
$found = $lines | ForEach-Object { if ($_ -match '^([a-z_]+)\s*=') { $Matches[1] } }
foreach ($key in $set.Keys) { if ($set[$key] -and $found -notcontains $key) { "warning: no ``$key`` line in the mod's config.txt: it keeps its own value" } }

# The run: the game actions on, the mods from the copy; every other LEONIDA_* set before stays as it is.
$env:LEONIDA_GAME_ACTIONS = '1'
$env:LEONIDA_MODS = $mods
$log = Join-Path $run 'leonida.log'
if ($native) { $env:LEONIDA_NATIVE_LOG_FILE = Join-Path $run 'native.log' }
$started = Get-Date
"benchmark: $($cfg['laps']) lap(s), $($cfg['vehicle']), log in $log"
$p = Start-Process -FilePath $leonida -ArgumentList @('run', "`"$game`"", '--execute', '--', '-skipToIIS') `
    -WorkingDirectory (Split-Path $leonida) -NoNewWindow -PassThru `
    -RedirectStandardOutput "$log.out" -RedirectStandardError $log
# leonida starts itself again once: the run lasts as long as a leonida of that path does.
function Running { Get-Process leonida -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Resolve-Path $leonida).Path } }
Start-Sleep 5
$report = Join-Path $modDir 'benchmark-report.txt'
$limit = if ([int]$cfg['max_minutes'] -gt 0) { [int]$cfg['max_minutes'] } else { 30 }
while ((Running) -and ((Get-Date) - $started).TotalMinutes -lt $limit) { Start-Sleep 5 }
if (Running) { "stopped after $limit min"; Running | Stop-Process -Force }

# The report: the renderer's 5 s windows between the mod's first and last benchmark lines.
$clean = Get-Content $log, "$log.out" -ErrorAction SilentlyContinue | ForEach-Object { $_ -replace "$([char]27)\[[0-9;]*m", '' }
function At($l) {
    if ($l -match '^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)') {
        [datetime]::ParseExact($Matches[1], 'yyyy-MM-ddTHH:mm:ss', [Globalization.CultureInfo]::InvariantCulture)
    }
}
# The build as the run's own log gives it (`leonida build ..., commit ...`), not the repository's.
$build = $clean | Where-Object { $_ -match '^leonida\s+build (.*)$' } | Select-Object -First 1 | ForEach-Object { $Matches[1].Trim() }
if (-not $build) { $build = '(build line not found in the log)' }
$why = ''
if ($native) {
    $why = $clean | Where-Object { $_ -match '^native engine\s+not used: (.*)$' } | Select-Object -First 1 | ForEach-Object { "the native engine did not play: $($Matches[1])" }
    # A game that begins anew goes on in `native-again2.log` and so on: the one with the laps counts.
    $clean = @()
    foreach ($file in Get-ChildItem $run -Filter 'native*.log' | Where-Object { $_.Name -match '^native(-again\d+)?\.log$' }) {
        $text = @(Get-Content $file.FullName -Encoding UTF8)
        if (-not $clean.Count -or $text -match 'Benchmark start:') { $clean = $text }
    }
    if (-not $why -and -not $clean.Count) { $why = 'the native engine wrote no log' }
}
$from = $clean | Where-Object { $_ -match 'Benchmark start:' } | Select-Object -First 1 | ForEach-Object { At $_ }
$to = $clean | Where-Object { $_ -match 'Benchmark: lap \d+ in' } | Select-Object -Last 1 | ForEach-Object { At $_ }
$fps = @(); $prep = @(); $p95 = @(); $p99 = @(); $longest = 0.0
$each = @(); $used = @(); $budget = @(); $shared = @()
foreach ($l in $clean) {
    $t = At $l
    if (-not $t -or -not $from -or -not $to -or $t -lt $from -or $t -gt $to) { continue }
    if ($l -match ' ([\d.]+) fps, [\d.]+ ms/frame \(([\d.]+) ms preparing') { $fps += [double]$Matches[1]; $prep += [double]$Matches[2] }
    if ($l -match 'times between presents over \d+ frames: .*95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)') {
        $p95 += [double]$Matches[1]; $p99 += [double]$Matches[2]; $longest = [math]::Max($longest, [double]$Matches[3])
    }
    if (-not $native) { continue }
    if ($l -match ' ([\d.]+) fps, ([\d.]+) ms/frame, \d+ draws/frame') { $fps += [double]$Matches[1]; $each += [double]$Matches[2] }
    if ($l -match "card memory: the card's own in use (\d+) MB of a budget of (\d+) MB, the PC's shared with the card in use (\d+) MB") {
        $used += [double]$Matches[1]; $budget += [double]$Matches[2]; $shared += [double]$Matches[3]
    }
}
function Median($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) / 2)] } else { [double]::NaN } }
function Tenth($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) * 0.1)] } else { [double]::NaN } }
if ($native -and -not $why) {
    $driven = @($clean | Where-Object { $_ -match 'Benchmark: lap \d+ in' }).Count
    $asked = [math]::Max(1, [int]$cfg['laps'])
    if ($driven -lt $asked) { $why = "$driven of $asked laps were driven to the end" }
    elseif (-not ($fps.Count -and $p95.Count -and $used.Count)) {
        $why = "the log has no frame times or no card memory between the benchmark's start and its last lap"
    }
}
# What shows that the measured setting was active, or that it was not.
$shows = @()
if ($Proof -and -not $why) {
    $line = $clean | Where-Object { $_ -match $Proof } | Select-Object -First 1
    if ($line) { $shows += "# proof: $line" } else { $why = "no line of the log matches `"$Proof`", so nothing shows that the setting was active" }
}
if ($Without -and -not $why) {
    $line = $clean | Where-Object { $_ -match $Without } | Select-Object -First 1
    if ($line) { $why = "the log has a line that must not be there (`"$Without`"): $line" } else { $shows += "# proof: no line matches `"$Without`"" }
}
if ($native -and -not $shows.Count) { $shows += '# proof: not asked for (-Proof): nothing here shows which setting was active' }
$errors = @($clean | Where-Object { $_ -match '^\S+\s+ERROR ' }).Count
$lost = @($clean | Where-Object { $_ -match 'device (removed|lost|hung)' }).Count
$vars = Get-ChildItem env:LEONIDA_* | Where-Object {
        # No paths, and nothing that holds a place in the title (an address, a site, a watchdog's kick).
        $_.Name -notmatch '_DIR$|_PATH$|_KICK$|_SITES?$|_ADDR(ESS)?$|_RVA$|^LEONIDA_MODS$|^LEONIDA_BENCH_' -and
        $_.Value -notmatch '0x[0-9a-fA-F]{5,}|\+[0-9a-fA-F]{5,}|[\\/]'
    } |
    ForEach-Object { "$($_.Name)=$($_.Value)" }
$head = @(
    "# autopilot benchmark $stamp, leonida $build"
    "# settings: $(($vars | Sort-Object) -join ' ')"
)
$summary = if ($why) { $head + "# no measurement: $why" + "errors $errors, device lost $lost" } else { @(
    $head
    $shows
    ''
    $(if (Test-Path $report) { Get-Content $report } else { '# the mod wrote no report (the laps were not driven to the end)' })
    ''
    '# the renderer over the laps (5 s windows):'
    $(if ($native) {
        # (With a point whatever the country: the ABBA reads these again.)
        $say = { [string]::Format([Globalization.CultureInfo]::InvariantCulture, $args[0], [object[]]$args[1]) }
        $most = { ($args[0] | Measure-Object -Maximum).Maximum }
        & $say 'windows {0}, fps avg {1:F1}, fps 10th percentile {2:F1}, ms/frame median {3:F1}' @($fps.Count, ($fps | Measure-Object -Average).Average, (Tenth $fps), (Median $each))
        & $say 'present times: 95th percentile median {0:F1} ms, 99th median {1:F1} ms, longest {2:F1} ms' @((Median $p95), (Median $p99), $longest)
        & $say "card memory: in use median {0:F0} MB, most {1:F0} MB, budget at least {2:F0} MB; the PC's shared with the card median {3:F0} MB, most {4:F0} MB" @((Median $used), (& $most $used), ($budget | Measure-Object -Minimum).Minimum, (Median $shared), (& $most $shared))
    } elseif ($fps.Count) {
        'windows {0}, fps avg {1:N1}, fps 10th percentile {2:N1}, preparing median {3:N1} ms' -f $fps.Count, ($fps | Measure-Object -Average).Average, (Tenth $fps), (Median $prep)
        'present times: 95th percentile median {0:N1} ms, 99th median {1:N1} ms, longest {2:N1} ms' -f (Median $p95), (Median $p99), $longest
    } else { 'no window between the benchmark start and its last lap' })
    "errors $errors, device lost $lost"
) }
$summary | Set-Content (Join-Path $run 'report.txt') -Encoding utf8
$summary
"report: $(Join-Path $run 'report.txt')"
if ($why) { exit 1 }
