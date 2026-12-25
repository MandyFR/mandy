# Tests for tools/autopilot-bench: invariant report emission, invariant and legacy report parsing, and
# metric-incomplete report handling. Uses synthetic reports in a temporary directory only; sets the process
# culture to fr-FR for the checks and restores it at the end.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\autopilot-bench\Test-AutopilotBench.ps1
$ErrorActionPreference = 'Stop'
$bench = Join-Path $PSScriptRoot 'Run-AutopilotBench.ps1'
$abba = Join-Path $PSScriptRoot 'Run-AutopilotAbba.ps1'
$powershell = if (Test-Path (Join-Path $PSHOME 'powershell.exe')) { Join-Path $PSHOME 'powershell.exe' } else { 'powershell.exe' }
$originalCulture = [Globalization.CultureInfo]::CurrentCulture
$root = Join-Path ([IO.Path]::GetTempPath()) ('mandy-autopilot-bench-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root -Force | Out-Null
$script:checks = 0

function Assert-True($condition, $what) {
    $script:checks++
    if (-not $condition) { throw "$what`: condition is false" }
}
function Assert-Equal($actual, $expected, $what) {
    $script:checks++
    if ($actual -ne $expected) { throw "$what`: expected '$expected', got '$actual'" }
}
function Assert-Near($actual, $expected, $what) {
    $script:checks++
    if ([math]::Abs([double]$actual - [double]$expected) -gt 1e-9) { throw "$what`: expected $expected, got $actual" }
}
function Assert-Contains($text, $needle, $what) {
    $script:checks++
    if (-not ([string]$text).Contains($needle)) { throw "$what`: '$needle' not found in:`n$text" }
}
function Assert-Match($text, $pattern, $what) {
    $script:checks++
    if ([string]$text -notmatch $pattern) { throw "$what`: pattern '$pattern' not matched in:`n$text" }
}

function Write-Report($path, $settings, $summaryLines) {
    New-Item -ItemType Directory -Path (Split-Path $path) -Force | Out-Null
    @("# autopilot benchmark 20260101-000000, leonida synthetic-build", "# settings: LEONIDA_TEST=$settings", '') + @($summaryLines) |
        Set-Content -LiteralPath $path -Encoding utf8
}

function Legacy-Summary($fps, $p10, $prep, $p95, $p99) {
    @(
        "windows 2, fps avg $fps, fps 10th percentile $p10, preparing median $prep ms"
        "present times: 95th percentile median $p95 ms, 99th median $p99 ms, longest 14,0 ms"
        'errors 0, device lost 0'
    )
}

function New-Session($name, $arms, $runs) {
    $session = Join-Path $root $name
    New-Item -ItemType Directory -Path $session -Force | Out-Null
    $arms | Set-Content -LiteralPath (Join-Path $session 'arms.txt') -Encoding utf8
    $lines = @('# n arm kind report')
    $n = 0
    foreach ($r in $runs) {
        $n++
        $path = Join-Path $session ("{0:D2}-{1}\report.txt" -f $n, $r.Arm)
        Write-Report $path $(if ($r.Arm -eq 'A') { '0' } else { '1' }) $r.Lines
        $lines += "$n $($r.Arm) $($r.Kind) $path"
    }
    $lines | Set-Content -LiteralPath (Join-Path $session 'runs.txt') -Encoding utf8
    $session
}

$wrapper = Join-Path $root 'reread-fr.ps1'
@'
[CultureInfo]::CurrentCulture = [CultureInfo]::GetCultureInfo('fr-FR')
& $args[0] -Reread $args[1]
exit $LASTEXITCODE
'@ | Set-Content -LiteralPath $wrapper -Encoding utf8
function Invoke-RereadFr($session) {
    $output = @(& $powershell -NoProfile -ExecutionPolicy Bypass -File $wrapper $abba $session 2>&1)
    $code = $LASTEXITCODE
    [pscustomobject]@{ Code = $code; Output = (($output | ForEach-Object { "$_" }) -join "`n") }
}

try {
    [Globalization.CultureInfo]::CurrentCulture = [Globalization.CultureInfo]::GetCultureInfo('fr-FR')
    Assert-Equal ([Globalization.CultureInfo]::CurrentCulture.Name) 'fr-FR' 'test process uses fr-FR'

    # ReportSummary writes invariant numbers even under fr-FR: dot decimal, comma thousands, one decimal place.
    $summary = @(& {
        . $bench
        ReportSummary @(60.0, 62.0) @(2.0, 3.0) @(10.0, 11.5) @(11.5, 13.5) 13.5 0 0
    })
    Assert-Equal $summary.Count 3 'ReportSummary emits three lines'
    Assert-Equal $summary[0] 'windows 2, fps avg 61.0, fps 10th percentile 60.0, preparing median 2.0 ms' 'fps/preparing line is invariant'
    Assert-Equal $summary[1] 'present times: 95th percentile median 10.0 ms, 99th median 11.5 ms, longest 13.5 ms' 'present line is invariant'
    Assert-Equal $summary[2] 'errors 0, device lost 0' 'errors line is invariant'

    $large = @(& {
        . $bench
        ReportSummary @(1234.5) @(1234.5) @(1234.5) @(1234.5) 1234.5 2 1
    })
    Assert-Equal $large[0] 'windows 1, fps avg 1,234.5, fps 10th percentile 1,234.5, preparing median 1,234.5 ms' 'grouped invariant fps line'
    Assert-Equal $large[1] 'present times: 95th percentile median 1,234.5 ms, 99th median 1,234.5 ms, longest 1,234.5 ms' 'grouped invariant present line'
    Assert-Equal $large[2] 'errors 2, device lost 1' 'grouped invariant errors line'

    $empty = @(& { . $bench; ReportSummary @() @() @() @() 0.0 1 0 })
    Assert-Equal $empty[0] 'no window between the benchmark start and its last lap' 'no-window line'
    Assert-Equal $empty[1] 'errors 1, device lost 0' 'errors line with no windows'

    # Dot-sourcing Abba exposes the reader without running the comparison.
    . $abba

    # Round-trip: the emitted invariant lines parse to the numbers that produced them, including thousands groups.
    $invariantPath = Join-Path $root 'invariant-report.txt'
    Write-Report $invariantPath '0' $summary
    $m = Measures $invariantPath
    Assert-True ($null -ne $m.Values) 'invariant report has complete measures'
    Assert-Equal $m.Problem '' 'invariant report has no problem'
    Assert-Near $m.Values['fps avg'] 61 'round-trip fps avg'
    Assert-Near $m.Values['fps 10th percentile'] 60 'round-trip fps 10th percentile'
    Assert-Near $m.Values['preparing ms'] 2 'round-trip preparing ms'
    Assert-Near $m.Values['present 95th ms'] 10 'round-trip present 95th ms'
    Assert-Near $m.Values['present 99th ms'] 11.5 'round-trip present 99th ms'
    Assert-Near $m.Values['errors'] 0 'round-trip errors'

    $largePath = Join-Path $root 'invariant-grouped-report.txt'
    Write-Report $largePath '0' $large
    $m = Measures $largePath
    Assert-True ($null -ne $m.Values) 'grouped invariant report has complete measures'
    foreach ($name in 'fps avg', 'fps 10th percentile', 'preparing ms', 'present 95th ms', 'present 99th ms') {
        Assert-Near $m.Values[$name] 1234.5 "round-trip grouped $name"
    }
    Assert-Near $m.Values['errors'] 3 'round-trip grouped errors'

    # Legacy fr-FR comma-decimal reports still read correctly, including NNBSP/NBSP thousands groups.
    $legacyPath = Join-Path $root 'legacy-fr-report.txt'
    Write-Report $legacyPath '0' (Legacy-Summary '60,0' '59,0' '2,0' '10,0' '11,5')
    $m = Measures $legacyPath
    Assert-True ($null -ne $m.Values) 'legacy report has complete measures'
    Assert-Near $m.Values['fps avg'] 60 'legacy fps avg'
    Assert-Near $m.Values['fps 10th percentile'] 59 'legacy fps 10th percentile'
    Assert-Near $m.Values['preparing ms'] 2 'legacy preparing ms'
    Assert-Near $m.Values['present 95th ms'] 10 'legacy present 95th ms'
    Assert-Near $m.Values['present 99th ms'] 11.5 'legacy present 99th ms'

    $nnbsp = [string][char]0x202F
    $nbsp = [string][char]0x00A0
    $groupedLegacyPath = Join-Path $root 'legacy-grouped-fr-report.txt'
    Write-Report $groupedLegacyPath '0' @(
        "windows 2, fps avg 1${nnbsp}234,5, fps 10th percentile 1${nbsp}200,0, preparing median 2,0 ms"
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms, longest 14,0 ms'
        'errors 0, device lost 0'
    )
    $m = Measures $groupedLegacyPath
    Assert-True ($null -ne $m.Values) 'grouped legacy report has complete measures'
    Assert-Near $m.Values['fps avg'] 1234.5 'NNBSP-grouped legacy fps avg'
    Assert-Near $m.Values['fps 10th percentile'] 1200 'NBSP-grouped legacy fps 10th percentile'

    $dotGroupedPath = Join-Path $root 'legacy-dot-grouped-report.txt'
    Write-Report $dotGroupedPath '0' @(
        'windows 2, fps avg 1.234,5, fps 10th percentile 1.200,0, preparing median 2,0 ms'
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms, longest 14,0 ms'
        'errors 0, device lost 0'
    )
    $m = Measures $dotGroupedPath
    Assert-True ($null -ne $m.Values) 'dot-grouped legacy report has complete measures'
    Assert-Near $m.Values['fps avg'] 1234.5 'dot-grouped legacy fps avg'
    Assert-Near $m.Values['fps 10th percentile'] 1200 'dot-grouped legacy fps 10th percentile'

    # Legacy comma-decimal is recognised independently of the process culture.
    [Globalization.CultureInfo]::CurrentCulture = [Globalization.CultureInfo]::GetCultureInfo('en-US')
    $m = Measures $legacyPath
    Assert-True ($null -ne $m.Values) 'legacy report parses under en-US too'
    Assert-Near $m.Values['fps avg'] 60 'legacy fps avg under en-US'
    [Globalization.CultureInfo]::CurrentCulture = [Globalization.CultureInfo]::GetCultureInfo('fr-FR')

    # Malformed separators and every missing renderer line make the run unusable, naming the file and metric.
    $badPath = Join-Path $root 'bad-number-report.txt'
    Write-Report $badPath '0' @(
        'windows 2, fps avg 1,23,4, fps 10th percentile 60,0, preparing median 2,0 ms'
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms, longest 14,0 ms'
        'errors 0, device lost 0'
    )
    $bad = Measures $badPath
    Assert-True ($null -eq $bad.Values) 'malformed number is rejected'
    Assert-Contains $bad.Problem $badPath 'malformed number problem names file'
    Assert-Contains $bad.Problem 'fps avg' 'malformed number problem names metric'
    Assert-Contains $bad.Problem "1,23,4" 'malformed number problem names token'

    $missingPresentPath = Join-Path $root 'missing-present-report.txt'
    Write-Report $missingPresentPath '0' @(
        'windows 2, fps avg 60,0, fps 10th percentile 59,0, preparing median 2,0 ms'
        'errors 0, device lost 0'
    )
    $missingPresent = Measures $missingPresentPath
    Assert-True ($null -eq $missingPresent.Values) 'missing present line is rejected'
    Assert-Contains $missingPresent.Problem $missingPresentPath 'missing present problem names file'
    Assert-Contains $missingPresent.Problem 'missing present times line' 'missing present problem names line'

    $missingErrorsPath = Join-Path $root 'missing-errors-report.txt'
    Write-Report $missingErrorsPath '0' @(
        'windows 2, fps avg 60,0, fps 10th percentile 59,0, preparing median 2,0 ms'
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms, longest 14,0 ms'
    )
    $missingErrors = Measures $missingErrorsPath
    Assert-True ($null -eq $missingErrors.Values) 'missing errors line is rejected'
    Assert-Contains $missingErrors.Problem 'missing errors line' 'missing errors problem names line'

    $missingWindowsPath = Join-Path $root 'missing-windows-report.txt'
    Write-Report $missingWindowsPath '0' @(
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms, longest 14,0 ms'
        'errors 0, device lost 0'
    )
    $missingWindows = Measures $missingWindowsPath
    Assert-True ($null -eq $missingWindows.Values) 'missing windows line is rejected'
    Assert-Contains $missingWindows.Problem 'missing windows line' 'missing windows problem names line'

    $shortPresentPath = Join-Path $root 'short-present-report.txt'
    Write-Report $shortPresentPath '0' @(
        'windows 2, fps avg 60,0, fps 10th percentile 59,0, preparing median 2,0 ms'
        'present times: 95th percentile median 10,0 ms, 99th median 11,5 ms'
        'errors 0, device lost 0'
    )
    $shortPresent = Measures $shortPresentPath
    Assert-True ($null -eq $shortPresent.Values) 'truncated present line is rejected'
    Assert-Contains $shortPresent.Problem 'missing present times line' 'truncated present line problem'

    $missingFile = Measures (Join-Path $root 'does-not-exist.txt')
    Assert-True ($null -eq $missingFile.Values) 'missing report is rejected'
    Assert-Contains $missingFile.Problem 'missing or empty' 'missing report problem'

    # End to end under fr-FR: legacy reports give the unscaled medians and differences.
    $arms = @('LEONIDA_TEST=0', 'LEONIDA_TEST=1', 'LEONIDA_TEST=0', 'LEONIDA_TEST=1')
    $valid = New-Session 'valid-legacy-fr' $arms @(
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '60,0' '59,0' '2,0' '10,0' '11,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = (Legacy-Summary '70,0' '69,0' '4,0' '12,0' '13,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = (Legacy-Summary '72,0' '71,0' '4,0' '12,0' '13,5') }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '62,0' '61,0' '2,0' '10,0' '11,5') }
    )
    $r = Invoke-RereadFr $valid
    Assert-Equal $r.Code 0 'valid legacy reread exits 0'
    Assert-Match $r.Output 'pairs: 1 \(A B B A each\), runs measured: 4, warm-up runs left out: 0' 'valid legacy pair count'
    Assert-Match $r.Output 'fps avg: median A 61,00 B 71,00; B-A \+10,00 \(one pair: no interval\)' 'legacy fps avg table'
    Assert-Match $r.Output 'fps 10th percentile: median A 60,00 B 70,00; B-A \+10,00' 'legacy fps 10th table'
    Assert-Match $r.Output 'preparing ms: median A 2,00 B 4,00; B-A \+2,00' 'legacy preparing table'
    Assert-Match $r.Output 'present 95th ms: median A 10,00 B 12,00; B-A \+2,00' 'legacy present 95th table'
    Assert-Match $r.Output 'present 99th ms: median A 11,50 B 13,50; B-A \+2,00' 'legacy present 99th table'
    Assert-Match $r.Output 'errors: median A 0,00 B 0,00; B-A 0,00' 'legacy errors table'
    Assert-Contains (Get-Content (Join-Path $valid 'abba.txt') -Raw) 'fps avg: median A 61,00 B 71,00; B-A +10,00' 'abba.txt written'

    # A later pair with incomplete reports is excluded from every metric instead of contributing nulls.
    $truncated = New-Session 'truncated-later-pair' $arms @(
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '60,0' '59,0' '2,0' '10,0' '11,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = (Legacy-Summary '70,0' '69,0' '4,0' '12,0' '13,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = (Legacy-Summary '72,0' '71,0' '4,0' '12,0' '13,5') }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '62,0' '61,0' '2,0' '10,0' '11,5') }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '64,0' '63,0' '2,0' '10,0' '11,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = @('windows 2, fps avg 74,0, fps 10th percentile 73,0, preparing median 4,0 ms') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = @(
            'windows 2, fps avg 76,0, fps 10th percentile 75,0, preparing median 4,0 ms'
            'present times: 95th percentile median 12,0 ms, 99th median 13,5 ms, longest 14,0 ms'
        ) }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '66,0' '65,0' '2,0' '10,0' '11,5') }
    )
    $r = Invoke-RereadFr $truncated
    Assert-Equal $r.Code 0 'reread with one whole pair exits 0'
    Assert-Match $r.Output 'pairs: 1 \(A B B A each\), runs measured: 8' 'later truncated pair is excluded'
    Assert-True (-not $r.Output.Contains('pairs: 2')) 'no second pair counted'
    Assert-Match $r.Output 'run 6 \(B\) left out with its pair: report ''[^'']*06-B\\report\.txt'' is incomplete or invalid: missing present times line \(present 95th/99th ms\); missing errors line' 'run 6 left out with file and metrics'
    Assert-Match $r.Output 'run 7 \(B\) left out with its pair: report ''[^'']*07-B\\report\.txt'' is incomplete or invalid: missing errors line' 'run 7 left out with file and metric'
    Assert-Match $r.Output 'fps avg: median A 61,00 B 71,00; B-A \+10,00' 'later pair does not change fps avg'
    Assert-Match $r.Output 'present 95th ms: median A 10,00 B 12,00; B-A \+2,00' 'later pair does not contribute null present values'
    Assert-Match $r.Output 'present 99th ms: median A 11,50 B 13,50; B-A \+2,00' 'later pair does not contribute null present 99 values'

    # Without a whole pair the reread still writes abba.txt and exits 1.
    $none = New-Session 'no-whole-pair' $arms @(
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '60,0' '59,0' '2,0' '10,0' '11,5') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = @('windows 2, fps avg 70,0, fps 10th percentile 69,0, preparing median 4,0 ms') }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = (Legacy-Summary '72,0' '71,0' '4,0' '12,0' '13,5') }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = (Legacy-Summary '62,0' '61,0' '2,0' '10,0' '11,5') }
    )
    $r = Invoke-RereadFr $none
    Assert-Equal $r.Code 1 'reread with no whole pair exits 1'
    Assert-Match $r.Output 'pairs: 0 \(A B B A each\)' 'no pair counted'
    Assert-Contains $r.Output 'no whole pair: nothing to compare' 'no-pair message'
    Assert-Contains $r.Output 'run 2 (B) left out with its pair' 'no-pair run reason'
    Assert-Contains (Get-Content (Join-Path $none 'abba.txt') -Raw) 'no whole pair: nothing to compare' 'abba.txt written without a pair'

    # End to end round-trip from ReportSummary's invariant output to -Reread under fr-FR.
    $bSummary = @(& {
        . $bench
        ReportSummary @(70.0, 72.0) @(4.0, 5.0) @(12.0, 12.0) @(13.5, 14.0) 15.0 1 0
    })
    $roundTrip = New-Session 'invariant-roundtrip' $arms @(
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = $summary }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = $bSummary }
        [pscustomobject]@{ Arm = 'B'; Kind = 'measured'; Lines = $bSummary }
        [pscustomobject]@{ Arm = 'A'; Kind = 'measured'; Lines = $summary }
    )
    $r = Invoke-RereadFr $roundTrip
    Assert-Equal $r.Code 0 'invariant round-trip reread exits 0'
    Assert-Match $r.Output 'fps avg: median A 61,00 B 71,00; B-A \+10,00' 'round-trip fps avg table'
    Assert-Match $r.Output 'preparing ms: median A 2,00 B 4,00; B-A \+2,00' 'round-trip preparing table'
    Assert-Match $r.Output 'present 95th ms: median A 10,00 B 12,00; B-A \+2,00' 'round-trip present 95th table'
    Assert-Match $r.Output 'present 99th ms: median A 11,50 B 13,50; B-A \+2,00' 'round-trip present 99th table'
    Assert-Match $r.Output 'errors: median A 0,00 B 1,00; B-A \+1,00' 'round-trip errors table'

    "PASS: $script:checks checks under fr-FR"
} finally {
    [Globalization.CultureInfo]::CurrentCulture = $originalCulture
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
