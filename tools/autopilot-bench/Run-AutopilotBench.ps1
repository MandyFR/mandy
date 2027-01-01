# The autopilot benchmark (README.md): copies mods\autopilot enabled, with bench.ini's settings, starts the title
# with the game actions on, waits for the laps, then writes a report of the laps: the mod's own figures per lap and
# the renderer's over the same time (fps, its 10th percentile, the presents' times, the preparation, errors).
# With LEONIDA_NATIVE=1 the native engine plays: its figures come from its own log (native.log, beside the report),
# with the card's memory in the preparation's place, as that engine says none.
#
# -Proof: a pattern (a regular expression) that a line of the playing engine's log must match: the line that says the
# measured setting is active. -Without: one that no line may match. A run that fails either has no figures in its
# report, but `# no measurement:` and why, and the exit code is 1; so has one of the native engine that lacks any.
#
# The title saves as it is driven: LEONIDA_DATA_DIR is a folder of the bench's own, with a copy of the saves and the
# file bench-folder.txt, which says that it is the bench's. The native engine does not start without one, or with the
# player's own; the usual one starts, with a warning.
#
# -Which: says which leonida.exe it would start, and starts none.
param([string]$Ini = (Join-Path $PSScriptRoot 'bench.ini'), [string]$Proof = '', [string]$Without = '', [switch]$Which)
$ErrorActionPreference = 'Stop'
# (A pattern that is none ends it here, not after the laps.)
$null = [regex]$Proof; $null = [regex]$Without
# As leonida.exe reads the switch.
$native = "$env:LEONIDA_NATIVE".Trim() -notin '', '0', 'off', 'false', 'no'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

# bench.ini, then LEONIDA_BENCH_<NAME> over it.
# (A key that a bench.ini of one's own may lack: its LEONIDA_BENCH_ variable still counts.)
$cfg = @{ fixed_day = 'false' }
foreach ($line in Get-Content $Ini) {
    $text = ($line -replace '#.*$', '').Trim()
    if ($text -match '^([a-z_]+)\s*=\s*(.*)$') { $cfg[$Matches[1]] = $Matches[2].Trim() }
}
foreach ($name in @($cfg.Keys)) {
    $over = [Environment]::GetEnvironmentVariable('LEONIDA_BENCH_' + $name.ToUpper())
    if ($over) { $cfg[$name] = $over }
}

$fixedDay = $cfg['fixed_day'] -in 'true', '1', 'on', 'yes'
$leonida = $cfg['leonida']
if (-not $leonida) {
    $built = Join-Path $repo 'target\x86_64-pc-windows-msvc\release\leonida.exe'
    if (-not (Test-Path $built)) { $built = Join-Path $repo 'target\release\leonida.exe' }
    $leonida = if (Test-Path $built) { $built } else { (Get-Command leonida.exe).Source }
}
# (Windows is asked for its processes by that name. A leonida.cmd is what stands in its place in this bench's tests.)
if ((Split-Path $leonida -Leaf) -notin 'leonida.exe', 'leonida.cmd') { throw "the bench only sees a program named leonida.exe, which $leonida is not: give it that name, in a folder of its own" }
if ($Which) { return (Resolve-Path $leonida).Path }
$game = $cfg['game']
if (-not $game) { $game = Read-Host "The title's executable (game_scarlett_master.exe)" }
if (-not (Test-Path $game)) { throw "the title's executable is not at $game" }
$out = if ($cfg['out']) { $cfg['out'] } else { Join-Path $PSScriptRoot 'bench-out' }

# The leonidas of that path. One that is there before the bench is somebody's, and the bench could not tell it from its own.
function Running { Get-Process leonida -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Resolve-Path $leonida).Path } }
$there = @(Running)
if ($there.Count) { throw "$leonida is already running (process $($there.Id -join ', ')): end it first, the bench leaves it alone" }

# Where a folder really is, by whatever name it is asked for (a junction, a link, `..`, a short name): the part of it
# that is there as Windows has it, and the rest.
if (-not ('Bench.Files' -as [type])) {
    Add-Type -Namespace Bench -Name Files -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
public static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint how, uint flags, IntPtr template);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
public static extern uint GetFinalPathNameByHandleW(Microsoft.Win32.SafeHandles.SafeFileHandle file, System.Text.StringBuilder path, uint room, uint flags);
'@
}
function Resolve-Folder($path) {
    $rest = ''
    for ($at = [IO.Path]::GetFullPath($path); $at; $at = [IO.Path]::GetDirectoryName($at)) {
        # (No access but to its name, shared with everybody, one that is there, folders too.)
        $file = [Bench.Files]::CreateFileW($at, 0, 7, [IntPtr]::Zero, 3, 0x02000000, [IntPtr]::Zero)
        $name = New-Object Text.StringBuilder 32768
        $known = -not $file.IsInvalid -and [Bench.Files]::GetFinalPathNameByHandleW($file, $name, 32768, 0)
        $file.Dispose()
        if ($known) { return $name.ToString().TrimEnd('\') + $rest }
        $rest = '\' + [IO.Path]::GetFileName($at) + $rest
    }
    [IO.Path]::GetFullPath($path)
}

# Why LEONIDA_DATA_DIR is not a folder of the bench's own; nothing when it is.
function Test-DataFolder {
    $title = '7952987A'
    # (As leonida.exe reads it: `env_path_value` in crates/leonida-core/src/config.rs.)
    $asked = "$env:LEONIDA_DATA_DIR".Trim().Trim('"').Trim()
    if (-not $asked) { return "LEONIDA_DATA_DIR is not set, so the title would play in the player's own folder, saves and all" }
    if (-not [IO.Path]::IsPathRooted($asked)) { return "LEONIDA_DATA_DIR ($asked) is not a whole path" }
    # The player's own: leonida.exe's when it is told none (`default_dir` there), and the launcher's: the ones it has
    # saved, now and before, and those it takes by itself (`default_data_dir` in launcher/src-tauri/src/config.rs).
    $beside = Split-Path (Resolve-Path $leonida).Path
    $package = Split-Path $beside
    $own = @(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'leonida\data' })
    $own += @($beside, $package, (Split-Path (Resolve-Path $game).Path)) | Where-Object { $_ } | ForEach-Object { Join-Path $_ 'data' } |
        Where-Object { Test-Path (Join-Path $_ $title) }
    $launchers = @(if ($env:APPDATA) { Join-Path $env:APPDATA 'app.mandy.launcher' }) + $beside + $package + 'F:\UserData\leonida-launcher'
    foreach ($launcher in $launchers | Where-Object { $_ }) {
        $file = [IO.Path]::Combine($launcher, 'launcher-config.json')
        if (-not [IO.File]::Exists($file)) { continue }
        $own += Join-Path $launcher 'data'
        try { $saved = Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json }
        catch { return "$file could not be read, so the player's own folder is not known" }
        $own += @($saved.paths.dataDir) + @($saved.dataDirsUsed) | Where-Object { $_ -and [IO.Path]::IsPathRooted($_) }
    }
    $real = Resolve-Folder ([IO.Path]::Combine($asked, $title))
    foreach ($folder in $own) {
        if ((Resolve-Folder ([IO.Path]::Combine($folder, $title))) -eq $real) { return "LEONIDA_DATA_DIR ($asked) is the player's own folder ($folder)" }
    }
    # (A player can have saves where none of those say: what nobody gave to the bench is not its own.)
    if (-not [IO.File]::Exists([IO.Path]::Combine($asked, 'bench-folder.txt'))) { return "LEONIDA_DATA_DIR ($asked) has no bench-folder.txt, the file that says it is the bench's own and not a player's" }
}
$why = Test-DataFolder
if ($why -and ($native -or $fixedDay)) { throw "${why}: set it to a folder of the bench's own, with a copy of the saves (README.md, `"The saves`")" }
if ($why) { Write-Warning "${why}: this run drives and saves there. README.md, `"The saves`", has how to give the bench its own." }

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
New-Item -ItemType Directory -Force $out | Out-Null
# (Without -Force: a folder that is there is that of another run, begun in the same second.)
try { New-Item -ItemType Directory $run -ErrorAction Stop | Out-Null } catch { throw "the run's own folder could not be made, so nothing is started: $_" }

# The mod, enabled, with the benchmark asked of it.
$mods = Join-Path $run 'mods'
Copy-Item (Join-Path $repo 'mods\autopilot') (Join-Path $mods 'autopilot') -Recurse
$modDir = Join-Path $mods 'autopilot'
$json = Join-Path $modDir 'mod.json'
(Get-Content $json -Raw) -replace '"enabled":\s*false', '"enabled": true' | Set-Content $json -Encoding utf8
$set = [ordered]@{
    skip_menus = 'true'; autopilot_benchmark = 'true'; benchmark_laps = $cfg['laps']; benchmark_exit = $cfg['exit']
    vehicle = $cfg['vehicle']; style = $cfg['style']; no_npc = $cfg['no_npc']; no_damages = $cfg['no_damages']
    benchmark_fixed_day = if ($fixedDay) { 'true' } else { 'false' }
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

# (`$null`: gone. .NET's own call leaves it there, empty, in PowerShell 7.)
function Set-Env($name, $value) {
    if ($null -eq $value) { Remove-Item "env:$name" -ErrorAction SilentlyContinue } else { Set-Item "env:$name" $value }
}
# The run: the game actions on, the mods from the copy; every other LEONIDA_* set before stays as it is. What is set here
# is the started program's alone: the shell has its own back as soon as that has begun, or has not.
$log = Join-Path $run 'leonida.log'
$sets = @{ LEONIDA_GAME_ACTIONS = '1'; LEONIDA_MODS = $mods }
if ($native) { $sets['LEONIDA_NATIVE_LOG_FILE'] = Join-Path $run 'native.log' }
$before = @{}; foreach ($name in $sets.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
$started = Get-Date
"benchmark: $($cfg['laps']) lap(s), $($cfg['vehicle']), log in $log"
try {
    foreach ($name in $sets.Keys) { Set-Env $name $sets[$name] }
    $vars = Get-ChildItem env:LEONIDA_* | Where-Object {
            # No paths, and nothing that holds a place in the title (an address, a site, a watchdog's kick).
            $_.Name -notmatch '_DIR$|_PATH$|_KICK$|_SITES?$|_ADDR(ESS)?$|_RVA$|^LEONIDA_MODS$|^LEONIDA_BENCH_(?!FIXED_DAY$)' -and
            $_.Value -notmatch '0x[0-9a-fA-F]{5,}|\+[0-9a-fA-F]{5,}|[\\/]'
        } |
        ForEach-Object { "$($_.Name)=$($_.Value)" }
    $p = Start-Process -FilePath $leonida -ArgumentList @('run', "`"$game`"", '--execute', '--', '-skipToIIS') `
        -WorkingDirectory (Split-Path $leonida) -NoNewWindow -PassThru `
        -RedirectStandardOutput "$log.out" -RedirectStandardError $log
} finally {
    foreach ($name in $before.Keys) { Set-Env $name $before[$name] }
}
# leonida starts itself again once: the run lasts as long as a leonida of that path does that began with it or after.
# (The one started here by its number: Windows' clock for a start can be some milliseconds behind.)
function Ours { Running | Where-Object { $_.Id -eq $p.Id -or $_.StartTime -ge $started } }
Start-Sleep 5
$report = Join-Path $modDir 'benchmark-report.txt'
$limit = if ([int]$cfg['max_minutes'] -gt 0) { [int]$cfg['max_minutes'] } else { 30 }
while ((Ours) -and ((Get-Date) - $started).TotalMinutes -lt $limit) { Start-Sleep 5 }
$left = @(Ours)
if ($left.Count) {
    "stopped after $limit min"
    # (One that ends by itself meanwhile is no error. Gone before the next run of an ABBA looks.)
    $left | Stop-Process -Force -ErrorAction SilentlyContinue
    $left | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
    $left = @(Ours)
    if ($left.Count) { Write-Warning "$leonida still runs (process $($left.Id -join ', ')): it could not be stopped. End it before the next run, which does not start beside it." }
}

# The report: the renderer's 5 s windows between the mod's first and last benchmark lines.
$clean = Get-Content $log, "$log.out" -ErrorAction SilentlyContinue | ForEach-Object { $_ -replace "$([char]27)\[[0-9;]*m", '' }
# (With the fractions of its second for the native engine; the usual one's windows are told by the second, as ever.)
function At($l) {
    if ($l -match '^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d{1,7}))?') {
        $t = [datetime]::ParseExact($Matches[1], 'yyyy-MM-ddTHH:mm:ss', [Globalization.CultureInfo]::InvariantCulture)
        if ($native -and $Matches[2]) { $t.AddTicks([long]$Matches[2].PadRight(7, '0')) } else { $t }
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
    # (Only NTFS lists a folder by name. `native.log` is looked at last.)
    foreach ($file in Get-ChildItem $run -Filter 'native*.log' | Where-Object { $_.Name -match '^native(-again\d+)?\.log$' } | Sort-Object { $_.Name -eq 'native.log' }, Name) {
        $text = @(Get-Content $file.FullName -Encoding UTF8)
        if (-not $clean.Count -or $text -match 'Benchmark start: at ') { $clean = $text }
    }
    if (-not $why -and -not $clean.Count) { $why = 'the native engine wrote no log' }
}
# The native engine's laps are those after the last start: the ones before it are of a drive that was begun anew. (`at`:
# the mod has another line of these words, for a start that the player saves.)
$laps = $clean
if ($native) {
    for ($i = $clean.Count - 1; $i -ge 0 -and $clean[$i] -notmatch 'Benchmark start: at '; $i--) { }
    $laps = @(if ($i -ge 0) { $clean[$i..($clean.Count - 1)] })
}
$from = $laps | Where-Object { $_ -match 'Benchmark start:' } | Select-Object -First 1 | ForEach-Object { At $_ }
$lastLap = $laps | Where-Object { $_ -match 'Benchmark: lap \d+ in' } | Select-Object -Last 1
$to = At $lastLap
$light = 'unknown'
if ($native -and -not $why -and $from -and $to -and $from -le $to) {
    $light = 'probably day'
    # Keep the last drive and stop at its last lap, even when two lines share a timestamp.
    $last = [array]::LastIndexOf($laps, $lastLap)
    foreach ($l in $laps[0..$last] -match 'street lamps: at the most ') {
        $t = At $l
        if ($t -and $t -ge $from -and $t -le $to) { $light = 'night seen'; break }
    }
}
$fps = @(); $prep = @(); $p95 = @(); $p99 = @(); $longest = 0.0
foreach ($l in $clean) {
    $t = At $l
    if ($native -or -not $t -or -not $from -or -not $to -or $t -lt $from -or $t -gt $to) { continue }
    if ($l -match ' ([\d.]+) fps, [\d.]+ ms/frame \(([\d.]+) ms preparing') { $fps += [double]$Matches[1]; $prep += [double]$Matches[2] }
    if ($l -match 'times between presents over \d+ frames: .*95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)') {
        $p95 += [double]$Matches[1]; $p99 += [double]$Matches[2]; $longest = [math]::Max($longest, [double]$Matches[3])
    }
}
# The native engine's: a window is said when it is over, in three lines (the presents' times with how many frames, the
# rate, the card's memory: `figures` in its session.rs). Only those count that were wholly inside the laps: one said just
# after the start is of the loading before it. (A log whose times are of whole seconds: so much is left at either end.)
$each = @(); $used = @(); $budget = @(); $shared = @(); $frames = 0; $seconds = 0.0; $dropped = 0
$edge = [timespan]::FromSeconds($(if ($clean -match '^\S+:\d\d\.\d.*Benchmark start:') { 0 } else { 1 }))
foreach ($l in $(if ($native -and $from -and $to) { $clean })) {
    if ($l -match 'times between presents over (\d+) frames: .*95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)') {
        $n = [int]$Matches[1]; $times = [double]$Matches[2], [double]$Matches[3], [double]$Matches[4]; $whole = $false; $said = At $l
    } elseif ($l -match ' ([\d.]+) fps, ([\d.]+) ms/frame, \d+ draws/frame') {
        $rate = [double]$Matches[1]; $ms = [double]$Matches[2]
        # (As early as it can have begun: the milliseconds a frame are rounded to a tenth, and one more is for the writing of it.)
        $began = $said.AddTicks(-[long](($n * ($ms + 0.05) + 1) * 10000))
        $whole = $began -ge $from + $edge -and $said + $edge -le $to
        if ($whole) {
            $fps += $rate; $each += $ms; $frames += $n; $seconds += $n * $ms / 1000
            $p95 += $times[0]; $p99 += $times[1]; $longest = [math]::Max($longest, $times[2])
        } elseif ($said -ge $from -and $began -le $to) { $dropped++ }
    } elseif ($whole -and $l -match "card memory: the card's own in use (\d+) MB of a budget of (\d+) MB, the PC's shared with the card in use (\d+) MB") {
        $used += [double]$Matches[1]; $budget += [double]$Matches[2]; $shared += [double]$Matches[3]
    }
}
# Text with its numbers written the same in every country: the ABBA reads them.
$say = { [string]::Format([Globalization.CultureInfo]::InvariantCulture, $args[0], [object[]]$args[1]) }
function Median($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) / 2)] } else { [double]::NaN } }
function Tenth($a) { if ($a.Count) { $s = $a | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) * 0.1)] } else { [double]::NaN } }
if ($native -and -not $why) {
    $driven = @($laps | Where-Object { $_ -match 'Benchmark: lap \d+ in' }).Count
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
$head = @(
    "# autopilot benchmark $stamp, leonida $build"
    "# settings: $(($vars | Sort-Object) -join ' ')"
    "# lighting: $light"
    if ($fixedDay) { "# fixed day: requested" }
)
$summary = if ($why) { $head + "# no measurement: $why" + "errors $errors, device lost $lost" } else { @(
    $head
    $shows
    ''
    $(if (Test-Path $report) { Get-Content $report } else { '# the mod wrote no report (the laps were not driven to the end)' })
    ''
    '# the renderer over the laps (5 s windows):'
    $(if ($native) {
        $most = { ($args[0] | Measure-Object -Maximum).Maximum }
        & $say 'windows {0}, fps avg {1:F1}, fps 10th percentile {2:F1}, ms/frame median {3:F1}; dropped {4} (not wholly inside the laps)' @($fps.Count, ($frames / $seconds), (Tenth $fps), (Median $each), $dropped)
        & $say 'present times: 95th percentile median {0:F1} ms, 99th median {1:F1} ms, longest {2:F1} ms' @((Median $p95), (Median $p99), $longest)
        & $say "card memory: in use median {0:F0} MB, most {1:F0} MB, budget at least {2:F0} MB; the PC's shared with the card median {3:F0} MB, most {4:F0} MB" @((Median $used), (& $most $used), ($budget | Measure-Object -Minimum).Minimum, (Median $shared), (& $most $shared))
    } elseif ($fps.Count) {
        & $say 'windows {0}, fps avg {1:N1}, fps 10th percentile {2:N1}, preparing median {3:N1} ms' @($fps.Count, ($fps | Measure-Object -Average).Average, (Tenth $fps), (Median $prep))
        & $say 'present times: 95th percentile median {0:N1} ms, 99th median {1:N1} ms, longest {2:N1} ms' @((Median $p95), (Median $p99), $longest)
    } else { 'no window between the benchmark start and its last lap' })
    "errors $errors, device lost $lost"
) }
$summary | Set-Content (Join-Path $run 'report.txt') -Encoding utf8
$summary
"report: $(Join-Path $run 'report.txt')"
if ($why) { exit 1 }
