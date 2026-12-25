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
# Each measured run is checked from its report: it has all of its measures (the laps driven to the end, and the
# renderer's fps, preparing, present and errors lines), its arm's -A/-B settings show in its settings line (a value
# the line hides, a path, counts as shown), and its build is the one the arm's first run had. A run that fails a
# check is left out with its pair, and abba.txt says which and why.
# Exit code 0 with a comparison ("not told from noise" is one), 1 without a whole pair.
#
# As Mandy's: the A B B A order after warm-ups, the paired difference with its Student interval, runs that fail a
# check left out, a warm-up that fails stopping everything. Not here: her gate runs (`game-gate.ps1`) and
# `d3d12_ab_compare.py`, which this base has not (the bench and its report.txt take their place); a failed run's slot
# is not run again (-Retry); the memory stops of her gate.
param(
    [string]$A = '',
    [string]$B = '',
    [string]$LeonidaA = '',
    [string]$LeonidaB = '',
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

# Parse one report number without depending on the current culture. Invariant N1 (comma thousands, dot decimal) is
# tried first; legacy comma-decimal forms are accepted only when their separator layout is valid, so a comma is
# never simply deleted.
function ReportNumber($text) {
    $inv = [Globalization.CultureInfo]::InvariantCulture
    $plain = [Globalization.NumberStyles]::AllowLeadingSign -bor [Globalization.NumberStyles]::AllowDecimalPoint
    $value = 0.0
    if ([double]::TryParse($text, $plain, $inv, [ref]$value)) { return $value }
    if ($text -match '^[+-]?\d{1,3}(,\d{3})+(\.\d+)?$' -and
        [double]::TryParse($text, ($plain -bor [Globalization.NumberStyles]::AllowThousands), $inv, [ref]$value)) { return $value }
    if ($text -match '^[+-]?\d+,\d+$' -and
        [double]::TryParse(($text -replace ',', '.'), $plain, $inv, [ref]$value)) { return $value }
    if ($text -match '^[+-]?\d{1,3}(\.\d{3})+,\d+$' -and
        [double]::TryParse((($text -replace '\.', '') -replace ',', '.'), $plain, $inv, [ref]$value)) { return $value }
    if ($text -match '^[+-]?\d{1,3}([\u00A0\u202F]\d{3})+,\d+$' -and
        [double]::TryParse((($text -replace '[\u00A0\u202F]', '') -replace ',', '.'), $plain, $inv, [ref]$value)) { return $value }
    throw "not a report number: '$text'"
}

# A run's measures from its report.txt. Every renderer line is required: a report missing a metric would otherwise
# feed nulls into the medians and paired differences. Values is $null and Problem names the file and metric when
# the report is missing, incomplete or has an invalid number.
function Measures($report) {
    $result = [pscustomobject]@{ Values = $null; Problem = '' }
    $text = @(Get-Content -LiteralPath $report -ErrorAction SilentlyContinue)
    if (-not $text.Count) {
        $result.Problem = "report '$report' is missing or empty"
        return $result
    }
    $m = [ordered]@{}
    $seenWindows = $false; $seenPresent = $false; $seenErrors = $false
    $problems = @()
    foreach ($l in $text) {
        if ($l -match '^windows (\d+), fps avg ([0-9][0-9.,\u00A0\u202F]*), fps 10th percentile ([0-9][0-9.,\u00A0\u202F]*), preparing median ([0-9][0-9.,\u00A0\u202F]*) ms\s*$') {
            if ($seenWindows) { $problems += 'more than one windows line'; continue }
            $seenWindows = $true
            $tokens = @($Matches[2], $Matches[3], $Matches[4])
            $names = @('fps avg', 'fps 10th percentile', 'preparing ms')
            for ($i = 0; $i -lt $names.Count; $i++) {
                try { $m[$names[$i]] = ReportNumber $tokens[$i] }
                catch { $problems += "$($names[$i]): $($_.Exception.Message)" }
            }
        }
        if ($l -match '^present times: 95th percentile median ([0-9][0-9.,\u00A0\u202F]*) ms, 99th median ([0-9][0-9.,\u00A0\u202F]*) ms, longest ([0-9][0-9.,\u00A0\u202F]*) ms\s*$') {
            if ($seenPresent) { $problems += 'more than one present times line'; continue }
            $seenPresent = $true
            $tokens = @($Matches[1], $Matches[2])
            $longest = $Matches[3]
            $names = @('present 95th ms', 'present 99th ms')
            for ($i = 0; $i -lt $names.Count; $i++) {
                try { $m[$names[$i]] = ReportNumber $tokens[$i] }
                catch { $problems += "$($names[$i]): $($_.Exception.Message)" }
            }
            try { [void](ReportNumber $longest) } catch { $problems += "present longest ms: $($_.Exception.Message)" }
        }
        if ($l -match '^errors (\d+), device lost (\d+)\s*$') {
            if ($seenErrors) { $problems += 'more than one errors line'; continue }
            $seenErrors = $true
            try {
                $m['errors'] = [int]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) +
                    [int]::Parse($Matches[2], [Globalization.CultureInfo]::InvariantCulture)
            } catch { $problems += "errors: $($_.Exception.Message)" }
        }
    }
    if (-not $seenWindows) { $problems += 'missing windows line (fps avg, fps 10th percentile, preparing median)' }
    if (-not $seenPresent) { $problems += 'missing present times line (present 95th/99th ms)' }
    if (-not $seenErrors) { $problems += 'missing errors line' }
    if ($problems.Count) {
        $result.Problem = "report '$report' is incomplete or invalid: $($problems -join '; ')"
        return $result
    }
    $result.Values = $m
    $result
}

# Two-sided 95 % Student t by degrees of freedom 1..30, then 1.96.
$T95 = @(12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145, 2.131,
    2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042)
function Median($a) { $s = @($a | Sort-Object); if ($s.Count % 2) { $s[($s.Count - 1) / 2] } else { ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2 } }

function Table($session) {
    $runs = Get-Content (Join-Path $session 'runs.txt') | Where-Object { $_ -match '^\d+ [AB] (measured|warmup) ' } | ForEach-Object {
        $f = $_ -split ' ', 4
        $m = Measures $f[3]
        [pscustomobject]@{ N = [int]$f[0]; Arm = $f[1]; Kind = $f[2]; Report = $f[3]; M = $m.Values; Why = $m.Problem; Build = '' }
    }
    $armText = Get-Content (Join-Path $session 'arms.txt')
    $lines = @("# ABBA on the autopilot benchmark, $session", "# A: $($armText[0])", "# B: $($armText[1])", '')
    $measured = @($runs | Where-Object { $_.Kind -eq 'measured' })
    # The checks: all measures, the arm's settings in the settings line, the arm's build.
    foreach ($r in $measured) {
        if (-not $r.M) { continue }
        $head = @(Get-Content -LiteralPath $r.Report -TotalCount 2)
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
        foreach ($r in $ok | Where-Object { $_.Build -ne $most }) { $r.Why = "another build than most of its arm's runs: $($r.Build)" }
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
    $script:compared = $true
    $names = $pairs[0][0].M.Keys
    foreach ($name in $names) {
        $a = @($pairs | ForEach-Object { $_ | Where-Object { $_.Arm -eq 'A' } | ForEach-Object { $_.M[$name] } })
        $b = @($pairs | ForEach-Object { $_ | Where-Object { $_.Arm -eq 'B' } | ForEach-Object { $_.M[$name] } })
        $diffs = @($pairs | ForEach-Object {
            $p = $_
            (($p | Where-Object { $_.Arm -eq 'B' } | ForEach-Object { $_.M[$name] } | Measure-Object -Average).Average) -
            (($p | Where-Object { $_.Arm -eq 'A' } | ForEach-Object { $_.M[$name] } | Measure-Object -Average).Average)
        })
        $mean = ($diffs | Measure-Object -Average).Average
        $text = '{0}: median A {1:N2} B {2:N2}; B-A {3:+0.00;-0.00;0.00}' -f $name, (Median $a), (Median $b), $mean
        if ($diffs.Count -ge 2) {
            $sd = [math]::Sqrt((($diffs | ForEach-Object { ($_ - $mean) * ($_ - $mean) } | Measure-Object -Sum).Sum) / ($diffs.Count - 1))
            $t = if ($diffs.Count - 1 -le $T95.Count) { $T95[$diffs.Count - 2] } else { 1.96 }
            $half = $t * $sd / [math]::Sqrt($diffs.Count)
            $verdict = if ([math]::Abs($mean) -gt $half) { 'OUTSIDE the 95 % interval: a real gap' } else { 'INSIDE the 95 % interval: not told from noise' }
            $text += ' +-{0:N2} (95 %, {1} pairs) {2}' -f $half, $diffs.Count, $verdict
        } else { $text += ' (one pair: no interval)' }
        $lines += $text
    }
    $lines
}

# Dot-sourced by the test: only the functions above are wanted.
if ($MyInvocation.InvocationName -eq '.') { return }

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
$names = @($arms.A.Keys) + @($arms.B.Keys) | Sort-Object -Unique
$before = @{}; foreach ($n in $names + 'LEONIDA_BENCH_LEONIDA', 'LEONIDA_BENCH_OUT') { $before[$n] = [Environment]::GetEnvironmentVariable($n) }

$runs = Join-Path $session 'runs.txt'
'# n arm kind report' | Set-Content $runs -Encoding utf8
$n = 0
try {
    foreach ($step in $order) {
        $n++
        $arm, $kind = $step
        foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $(if ($arms[$arm].Contains($name)) { $arms[$arm][$name] } else { $before[$name] })) }
        [Environment]::SetEnvironmentVariable('LEONIDA_BENCH_LEONIDA', $(if ($exes[$arm]) { $exes[$arm] } else { $before['LEONIDA_BENCH_LEONIDA'] }))
        $env:LEONIDA_BENCH_OUT = Join-Path $session ('{0:D2}-{1}' -f $n, $arm)
        "run $n of $($order.Count): arm $arm ($kind)"
        $said = & (Join-Path $PSScriptRoot 'Run-AutopilotBench.ps1') -Ini $Ini
        $report = $said | Where-Object { $_ -match '^report: (.*)$' } | Select-Object -Last 1 | ForEach-Object { $_ -replace '^report: ', '' }
        if (-not $report) { $report = '(none)' }
        "$n $arm $kind $report" | Add-Content $runs -Encoding utf8
        # A warm-up run with no usable report fails the same way the measured ones would: stop at once.
        if ($kind -eq 'warmup') {
            $warm = Measures $report
            if (-not $warm.Values) { throw "the warm-up run $n wrote no usable measures: $($warm.Problem)" }
        }
    }
} finally {
    foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
$table = Table $session
$table | Set-Content (Join-Path $session 'abba.txt') -Encoding utf8
$table
"abba: $(Join-Path $session 'abba.txt')"
exit $(if ($script:compared) { 0 } else { 1 })
