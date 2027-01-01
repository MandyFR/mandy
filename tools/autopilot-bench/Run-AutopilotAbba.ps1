# An ABBA comparison on the autopilot benchmark (README.md): runs of Run-AutopilotBench.ps1 in the order
# A B B A, -Pairs times, then one table: each arm's median per measure and the paired difference B - A with its
# 95 % interval, said to be a real gap or not told from noise. Mandy's `scripts/game-abba.ps1`, on this base's bench.
#
#   One exe, two settings:
#     powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A 'LEONIDA_X=0' -B 'LEONIDA_X=1'
#   Two builds (the same settings, or each its own):
#     powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA <a\leonida.exe> -LeonidaB <b\leonida.exe>
#
# -A/-B: `LEONIDA_NAME=value;...` (LEONIDA_* names only), set for that arm's runs only (a name of the other arm's
# takes back the value it had before the session). -Warmup runs
# of each arm come first, A then B, and are left out (each arm's pipeline cache warms: two builds do not share
# theirs). Every other setting comes from bench.ini (-Ini) and the LEONIDA_* variables set before. Writes abba.txt in
# the session folder (-Out, default bench-out\abba-<stamp>); `-Reread <session folder>` writes it again from runs
# already made; -DryRun prints the runs' order and starts none.
#
# With the native engine (LEONIDA_NATIVE=1, for both arms) a run is told apart by its log: -ProofA/-ProofB is a pattern
# (a regular expression) of the line by which that engine says the arm's setting is active. Each run must have its own
# arm's line and not the other's, and abba.txt has the line. Two settings of that engine need one of them: a build that
# does not know a setting says nothing of it, and would be compared with itself. -Out is outside the source tree then.
#   -A 'LEONIDA_NATIVE_X=0' -B 'LEONIDA_NATIVE_X=1' -ProofB 'what the log says with it' -Out E:\bench\x
#
# Each measured run is checked from its report: it has measures (the laps driven to the end), its arm's -A/-B
# settings show in its settings line (a value the line hides, a path, counts as shown), and its build is the one the
# arm's first run had. A run that fails a check is left out with its pair, and abba.txt says which and why.
# Exit code 0 with a comparison ("not told from noise" is one), 1 without a whole pair.
#
# As Mandy's: the A B B A order after warm-ups, the paired difference with its Student interval, runs that fail a
# check left out, a warm-up that fails stopping everything. Not here: her gate runs (`game-gate.ps1`) and
# `d3d12_ab_compare.py`, which this base has not (the bench and its report.txt take their place); a failed run's slot
# is not run again (-Retry); the memory stops of her gate.
#
# Before each run it looks for a leonida.exe of either arm, one that could not be stopped or the player's. If it sees one it
# ends there, and -Reread has the table of the runs made. (README.md has which ones it cannot see.) Do not start either
# yourself meanwhile: it would be taken for the run's.
param(
    [string]$A = '',
    [string]$B = '',
    [string]$LeonidaA = '',
    [string]$LeonidaB = '',
    [string]$ProofA = '',
    [string]$ProofB = '',
    [int]$Pairs = 3,
    [int]$Warmup = 1,
    [string]$Ini = (Join-Path $PSScriptRoot 'bench.ini'),
    [string]$Out = '',
    [string]$Reread = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'

function Settings($text) {
    $map = [ordered]@{}
    foreach ($part in ($text -split ';')) {
        if ($part.Trim() -match '^(LEONIDA_[A-Z0-9_]+)=(.*)$') { $map[$Matches[1]] = $Matches[2] }
        elseif ($part.Trim()) { throw "not a LEONIDA_NAME=value setting: $part" }
    }
    $map
}

# A number of a report: 1,234.5; 42,5 and 1 234,5 are of before, from a Windows that writes them so. (`\s` is any space,
# also those that do not break: U+00A0, U+202F.)
$figure = '(\d[\d.,\s]*)'
function Number($text) {
    $text = $text -replace '\s', ''
    [double]$(if ($text -match '^\d+,\d$') { $text -replace ',', '.' } else { $text -replace ',', '' })
}

# Text with its numbers written the same in every country.
function Say($text) { [string]::Format([Globalization.CultureInfo]::InvariantCulture, $text, [object[]]$args) }

# A run's measures from its report.txt; $null when it has none (the laps not driven to the end).
function Measures($report) {
    $text = Get-Content $report -Encoding UTF8 -ErrorAction SilentlyContinue
    $m = [ordered]@{}
    foreach ($l in $text) {
        if ($l -match "^windows \d+, fps avg $figure, fps 10th percentile $figure, preparing median $figure ms") {
            $said = $Matches
            $m['fps avg'] = Number $said[1]
            $m['fps 10th percentile'] = Number $said[2]
            $m['preparing ms'] = Number $said[3]
        }
        if ($l -match "^present times: 95th percentile median $figure ms, 99th median $figure ms") {
            $said = $Matches
            $m['present 95th ms'] = Number $said[1]
            $m['present 99th ms'] = Number $said[2]
        }
        if ($l -match "^windows \d+, fps avg $figure, fps 10th percentile $figure, ms/frame median $figure; dropped \d+ ") {
            $said = $Matches
            $m['fps avg'] = Number $said[1]; $m['fps 10th percentile'] = Number $said[2]; $m['ms/frame'] = Number $said[3]
        }
        if ($l -match "^card memory: in use median $figure MB, most $figure MB, .* shared with the card median $figure MB") {
            $said = $Matches
            $m['card memory MB'] = Number $said[1]; $m['card memory most MB'] = Number $said[2]; $m['shared memory MB'] = Number $said[3]
        }
        if ($l -match '^errors (\d+), device lost (\d+)') { $m['errors'] = [int]$Matches[1] + [int]$Matches[2] }
    }
    if ($m.Contains('fps avg')) { $m } else { $null }
}

# What a run's report says after these words; nothing when it has no such line.
function Said($report, $words) {
    Get-Content $report -Encoding UTF8 -ErrorAction SilentlyContinue | Where-Object { $_.StartsWith($words) } | Select-Object -First 1 | ForEach-Object { $_.Substring($words.Length) }
}

# The first line of a report that is there for its measures and gave none, as it is written in a way not known here:
# nothing when all are read. (A `NaN` is read: the run had nothing to say there. In French it was `Non Numérique`.)
function Unread($report, $m) {
    foreach ($line in @('windows ', 'fps avg'), @('present times: ', 'present 95th ms'), @('card memory: ', 'card memory MB')) {
        $said = Said $report $line[0]
        if ($said -and $said -notmatch 'NaN|Non Num' -and -not ($m -and $m.Contains($line[1]))) { return "a line of its report is not read: $($line[0])$said" }
    }
}

# (`$null`: gone. .NET's own call leaves it there, empty, in PowerShell 7.)
function Set-Env($name, $value) {
    if ($null -eq $value) { Remove-Item "env:$name" -ErrorAction SilentlyContinue } else { Set-Item "env:$name" $value }
}

# Two-sided 95 % Student t by degrees of freedom 1..30, then 1.96.
$T95 = @(12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145, 2.131,
    2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042)
function Median($a) { $s = @($a | Sort-Object); if ($s.Count % 2) { $s[($s.Count - 1) / 2] } else { ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2 } }

function Table($session) {
    $runs = Get-Content (Join-Path $session 'runs.txt') | Where-Object { $_ -match '^\d+ [AB] (measured|warmup) ' } | ForEach-Object {
        $f = $_ -split ' ', 4
        [pscustomobject]@{ N = [int]$f[0]; Arm = $f[1]; Kind = $f[2]; Report = $f[3]; M = (Measures $f[3]); Why = ''; Build = '' }
    }
    $armText = Get-Content (Join-Path $session 'arms.txt')
    $lines = @("# ABBA on the autopilot benchmark, $session", "# A: $($armText[0])", "# B: $($armText[1])", '')
    $measured = @($runs | Where-Object { $_.Kind -eq 'measured' })
    # The checks: measures, the arm's settings in the settings line, the arm's build.
    foreach ($r in $measured) {
        $r.Why = Unread $r.Report $r.M
        if ($r.Why) { continue }
        if (-not $r.M) {
            $said = Said $r.Report '# no measurement: '
            $r.Why = if ($said) { $said } else { 'no measures (the laps not driven to the end)' }
            continue
        }
        $head = @(Get-Content $r.Report -TotalCount 2)
        $r.Build = if ($head[0] -match ', leonida (.*)$') { $Matches[1] } else { '' }
        $shown = if ($head.Count -gt 1) { " $($head[1] -replace '^# settings: ', '') " } else { ' ' }
        $want = Settings ((Get-Content (Join-Path $session 'arms.txt'))[[int]($r.Arm -eq 'B') + 2])
        # Plain text, not a pattern: a value with `[`, `*` or `?` is matched as written.
        $absent = @($want.GetEnumerator() | Where-Object { $_.Value -notmatch '[\\/]' -and -not $shown.Contains(" $($_.Key)=$($_.Value) ") })
        if ($absent.Count) { $r.Why = "its arm's setting not in its settings line: $(($absent | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ')" }
    }
    # Each arm's build is the one most of its runs that pass so far had; on a tie, the one most runs of both arms
    # had (one exe for both arms), then the first. A run of another build is the one named, whichever came first.
    $all = @($measured | Where-Object { -not $_.Why })
    foreach ($arm in 'A', 'B') {
        $ok = @($measured | Where-Object { $_.Arm -eq $arm -and -not $_.Why })
        if (-not $ok.Count) { continue }
        $most = @($ok | Group-Object Build | Sort-Object @{ Expression = 'Count'; Descending = $true },
            @{ Expression = { $name = $_.Name; @($all | Where-Object { $_.Build -eq $name }).Count }; Descending = $true },
            @{ Expression = { $name = $_.Name; [array]::IndexOf(@($ok | ForEach-Object { $_.Build }), $name) } })[0].Name
        $lines += "build $arm`: $most"
        $proof = Said $ok[0].Report '# proof: '
        if ($proof) { $lines += "proof $arm`: $proof" }
        foreach ($r in $ok | Where-Object { $_.Build -ne $most }) { $r.Why = "another build than most of its arm's runs: $($r.Build)" }
    }
    # A measure that only some have would be compared with nothing.
    $good = @($measured | Where-Object { -not $_.Why })
    $names = @($good | ForEach-Object { $_.M.Keys } | Select-Object -Unique)
    foreach ($r in $good) {
        $lacks = @($names | Where-Object { -not $r.M.Contains($_) })
        if ($lacks.Count) { $r.Why = "no $($lacks -join ', ') in its report, which other runs have" }
    }
    foreach ($r in $measured | Where-Object { $_.Why }) { $lines += "run $($r.N) ($($r.Arm)) left out with its pair: $($r.Why)" }
    # A pair is A B B A in a row: B - A from the means of its two of each.
    $pairs = @()
    for ($i = 0; $i + 3 -lt $measured.Count; $i += 4) {
        $four = $measured[$i..($i + 3)]
        # In @(): one match alone is no array in Windows PowerShell 5.1, and has no Count there.
        if (@($four | Where-Object { $_.Why }).Count) { continue }
        $pairs += , $four
    }
    $lines += "pairs: $($pairs.Count) (A B B A each), runs measured: $($measured.Count), warm-up runs left out: $(@($runs | Where-Object { $_.Kind -eq 'warmup' }).Count)"
    if (-not $pairs.Count) { return $lines + 'no whole pair: nothing to compare' }
    $lights = @($pairs | ForEach-Object { $_ | ForEach-Object {
        $light = Said $_.Report '# lighting: '
        if ($light) { $light } else { 'unknown' }
    } } | Sort-Object -Unique)
    if ($lights.Count -gt 1) { $lines += "warning: lighting differs between compared runs ($($lights -join ', '))" }
    $script:compared = $true
    foreach ($name in $names) {
        $a = @($pairs | ForEach-Object { $_ | Where-Object { $_.Arm -eq 'A' } | ForEach-Object { $_.M[$name] } })
        $b = @($pairs | ForEach-Object { $_ | Where-Object { $_.Arm -eq 'B' } | ForEach-Object { $_.M[$name] } })
        $diffs = @($pairs | ForEach-Object {
            $p = $_
            (($p | Where-Object { $_.Arm -eq 'B' } | ForEach-Object { $_.M[$name] } | Measure-Object -Average).Average) -
            (($p | Where-Object { $_.Arm -eq 'A' } | ForEach-Object { $_.M[$name] } | Measure-Object -Average).Average)
        })
        $mean = ($diffs | Measure-Object -Average).Average
        $text = Say '{0}: median A {1:N2} B {2:N2}; B-A {3:+0.00;-0.00;0.00}' $name (Median $a) (Median $b) $mean
        if ($diffs.Count -ge 2) {
            $sd = [math]::Sqrt((($diffs | ForEach-Object { ($_ - $mean) * ($_ - $mean) } | Measure-Object -Sum).Sum) / ($diffs.Count - 1))
            $t = if ($diffs.Count - 1 -le $T95.Count) { $T95[$diffs.Count - 2] } else { 1.96 }
            $half = $t * $sd / [math]::Sqrt($diffs.Count)
            $verdict = if ([math]::Abs($mean) -gt $half) { 'OUTSIDE the 95 % interval: a real gap' } else { 'INSIDE the 95 % interval: not told from noise' }
            $text += Say ' +-{0:N2} (95 %, {1} pairs) {2}' $half $diffs.Count $verdict
        } else { $text += ' (one pair: no interval)' }
        $lines += $text
    }
    $lines
}

$script:compared = $false
if ($Reread) {
    $table = Table $Reread
    $table | Set-Content (Join-Path $Reread 'abba.txt') -Encoding utf8
    $table
    exit $(if ($script:compared) { 0 } else { 1 })
}
if ($Pairs -lt 1) { throw '-Pairs must be 1 or more' }
$arms = @{ A = (Settings $A); B = (Settings $B) }
$exes = @{ A = $LeonidaA; B = $LeonidaB }
foreach ($arm in 'A', 'B') { if ($exes[$arm] -and -not (Test-Path $exes[$arm])) { throw "no leonida.exe at $($exes[$arm]) (arm $arm)" } }
# Which engine each arm plays with, as leonida.exe reads the switch.
$native = @{}
foreach ($arm in 'A', 'B') {
    $switch = if ($arms[$arm].Contains('LEONIDA_NATIVE')) { $arms[$arm]['LEONIDA_NATIVE'] } else { $env:LEONIDA_NATIVE }
    $native[$arm] = "$switch".Trim() -notin '', '0', 'off', 'false', 'no'
}
if ($native.A -ne $native.B) { throw 'one arm is the native engine and the other is not: they do not say the same figures, and are not compared here' }
# (Neither, or the same for both, would tell nothing apart.)
if ($native.A -and $A -ne $B -and $ProofA -eq $ProofB) {
    throw 'two settings of the native engine need -ProofA or -ProofB, not the same for both: a pattern of the log line that says the setting is active'
}
$proofs = @{ A = $ProofA; B = $ProofB }
$order = @(@('A') * $Warmup + @('B') * $Warmup | ForEach-Object { , @($_, 'warmup') }) + @(1..$Pairs | ForEach-Object { 'A', 'B', 'B', 'A' } | ForEach-Object { , @($_, 'measured') })
if ($DryRun) {
    $i = 0
    $order | ForEach-Object { $i++; "run ${i}: arm $($_[0]) ($($_[1]))" }
    return
}
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$session = if ($Out) { $Out } else { Join-Path $PSScriptRoot "bench-out\abba-$stamp" }
New-Item -ItemType Directory -Force $session | Out-Null
@(
    "$(($arms.A.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ') $(if ($LeonidaA) { "exe $LeonidaA" })".Trim()
    "$(($arms.B.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ') $(if ($LeonidaB) { "exe $LeonidaB" })".Trim()
    $A
    $B
) | Set-Content (Join-Path $session 'arms.txt') -Encoding utf8
$names = @(@($arms.A.Keys) + @($arms.B.Keys) | Sort-Object -Unique)
$before = @{}; foreach ($n in $names + 'LEONIDA_BENCH_LEONIDA', 'LEONIDA_BENCH_OUT') { $before[$n] = [Environment]::GetEnvironmentVariable($n) }

$runs = Join-Path $session 'runs.txt'
'# n arm kind report' | Set-Content $runs -Encoding utf8
$n = 0
$bench = Join-Path $PSScriptRoot 'Run-AutopilotBench.ps1'
try {
    # Each arm's leonida.exe, from wherever the bench takes it.
    $paths = foreach ($arm in 'A', 'B') {
        Set-Env 'LEONIDA_BENCH_LEONIDA' $(if ($exes[$arm]) { $exes[$arm] } else { $before['LEONIDA_BENCH_LEONIDA'] })
        & $bench -Ini $Ini -Which
    }
    foreach ($step in $order) {
        $n++
        $arm, $kind = $step
        # (The bench looks for the one it starts, and does not know the other arm's.)
        $there = @(Get-Process leonida -ErrorAction SilentlyContinue | Where-Object { $_.Path -in $paths })
        if ($there.Count) { throw "run $n (arm $arm) does not start: $($there[0].Path) still runs (process $($there.Id -join ', ')), and would be measured beside it. End it first. The runs made are in $session" }
        foreach ($name in $names) { Set-Env $name $(if ($arms[$arm].Contains($name)) { $arms[$arm][$name] } else { $before[$name] }) }
        Set-Env 'LEONIDA_BENCH_LEONIDA' $(if ($exes[$arm]) { $exes[$arm] } else { $before['LEONIDA_BENCH_LEONIDA'] })
        $env:LEONIDA_BENCH_OUT = Join-Path $session ('{0:D2}-{1}' -f $n, $arm)
        "run $n of $($order.Count): arm $arm ($kind)"
        $other = $proofs[$(if ($arm -eq 'A') { 'B' } else { 'A' })]
        if ($other -eq $proofs[$arm]) { $other = '' }
        $said = & $bench -Ini $Ini -Proof $proofs[$arm] -Without $other
        $report = $said | Where-Object { $_ -match '^report: (.*)$' } | Select-Object -Last 1 | ForEach-Object { $_ -replace '^report: ', '' }
        if (-not $report) { $report = '(none)' }
        "$n $arm $kind $report" | Add-Content $runs -Encoding utf8
        # A warm-up run with no report fails the same way the measured ones would: stop at once.
        $m = Measures $report; $why = Unread $report $m
        if ($kind -eq 'warmup' -and ($why -or -not $m)) {
            if (-not $why) { $why = Said $report '# no measurement: ' }
            throw "the warm-up run $n wrote no measures: $(if ($why) { "$why; " })$report"
        }
    }
} finally {
    foreach ($name in $before.Keys) { Set-Env $name $before[$name] }
}
$table = Table $session
$table | Set-Content (Join-Path $session 'abba.txt') -Encoding utf8
$table
"abba: $(Join-Path $session 'abba.txt')"
exit $(if ($script:compared) { 0 } else { 1 })
