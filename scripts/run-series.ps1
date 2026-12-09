#requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$Manifest,
    [Parameter(Mandatory)][string]$CaptureRunner,
    [Parameter(Mandatory)][string]$ProjectRoot,
    [Parameter(Mandatory)][string]$ArchiveRoot,
    [Parameter(Mandatory)][string]$SlotLock,
    [string]$Owner = 'operator',
    [string]$Python = 'python',
    [string]$Ledger,
    [switch]$Start
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$tool = Join-Path $PSScriptRoot '../tools/run_series.py'
$manifestFile = (Resolve-Path -LiteralPath $Manifest).ProviderPath
$base = Split-Path -Parent $manifestFile
$CaptureRunner = (Resolve-Path -LiteralPath $CaptureRunner).ProviderPath
$supervisorSHA = (Get-FileHash -LiteralPath $CaptureRunner -Algorithm SHA256).Hash
$ProjectRoot = (Resolve-Path -LiteralPath $ProjectRoot).ProviderPath
$ArchiveRoot = (Resolve-Path -LiteralPath $ArchiveRoot).ProviderPath
$SlotLock = (Resolve-Path -LiteralPath $SlotLock).ProviderPath
$ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$items = @(foreach ($entry in (Import-PowerShellDataFile -LiteralPath $manifestFile).Series) {
    if ($entry.Owner -cne $Owner -or $entry.Status -cne 'Ready') { continue }
    if ($entry.Id -cnotmatch '^[A-Za-z0-9][A-Za-z0-9-]{0,31}$' -or !$ids.Add($entry.Id) -or
        $entry.Order -cnotin 'A','AB','BA','ABBA','BAAB') { throw 'InvalidSeries' }
    @{
        Id = $entry.Id; Order = $entry.Order
        Plan = [IO.Path]::GetFullPath($entry.Plan, $base)
        P5Plan = [IO.Path]::GetFullPath($entry.P5Plan, $base)
    }
})
if (!$items.Count) { throw 'NoEligibleSeries' }
if ($Start -and !$Ledger) { throw 'Pass -Ledger with -Start.' }

function Invoke-SeriesCheck([string[]]$Arguments) {
    $PSNativeCommandUseErrorActionPreference = $false
    $reply = @(& $Python -I -B $tool @Arguments 2>&1) -join [char]10
    if ($LASTEXITCODE -eq 0) { return ConvertFrom-Json -AsHashtable -InputObject $reply }
    if ($reply -cmatch '\A[A-Za-z][A-Za-z0-9]{0,63}\z') { throw $reply }
    throw 'VerifierFailed'
}

function Write-SeriesEvent($Item, [string]$State, $Detail) {
    $line = @{ Series=$Item.Id; Owner=$Owner; State=$State; Utc=[DateTimeOffset]::UtcNow; Details=$Detail } |
        ConvertTo-Json -Compress -Depth 6
    if ($journal) { $journal.WriteLine($line) }
    $line
}

function Confirm-SlotFree {
    try { [IO.File]::Open($SlotLock, 'Open', 'ReadWrite', 'None').Dispose() }
    catch { throw 'SlotUnavailable' }
}

function Confirm-Supervisor {
    try { $actual = (Get-FileHash -LiteralPath $CaptureRunner -Algorithm SHA256).Hash }
    catch { throw 'SupervisorUnavailable' }
    if ($actual -ine $supervisorSHA) { throw 'SupervisorChangedSincePreflight' }
}

function Get-Preflight($Item, $Plan) {
    if ($Plan.Series -ine $Item.Id -or ($Plan.Runs.CaptureArm -join '') -cne $Item.Order) {
        throw 'PlanOrderMismatch'
    }
    $nativePlanSHA = (Get-FileHash -LiteralPath $Item.Plan -Algorithm SHA256).Hash
    $arms = @{}
    foreach ($group in $Plan.Runs | Group-Object CaptureArm) {
        Confirm-Supervisor
        $receipt = & $CaptureRunner -ProjectRoot $ProjectRoot -Plan $Item.Plan -Arm $group.Name -CaptureP5Probe -CheckRuntime
        if ($receipt.Status -cne 'Validated' -or $receipt.RunnerSHA256 -notmatch '^[0-9a-f]{64}$' -or
            $receipt.Arm -cne $group.Name) {
            throw 'RuntimePreflightUnavailable'
        }
        if ($receipt.PlanSHA256 -ine $nativePlanSHA) { throw 'PreflightCapturePlanMismatch' }
        foreach ($step in $group.Group) {
            if ($receipt.Runtime.Revision -ine $step.Revision -or $receipt.Runtime.SHA256 -ine $step.BuildSHA256) {
                throw 'PreflightBuildMismatch'
            }
            foreach ($setting in $step.Settings.Keys) {
                $observed = $receipt.Runtime.PSObject.Properties[$setting]
                if ($null -eq $observed) { throw 'PreflightSettingMismatch' }
                $value = $observed.Value
                if ($setting -ceq 'FsrFrameGen' -and $value -ceq 'off') { $value = '0' }
                if (![object]::Equals($value, $step.Settings[$setting])) { throw 'PreflightSettingMismatch' }
            }
        }
        $arms[$group.Name] = $receipt
    }
    return @{ Arms = $arms; PlanSHA256 = $nativePlanSHA }
}

function Confirm-PlannedInputs($Item, $Plan, [string]$NativePlanSHA) {
    $currentPlan = Invoke-SeriesCheck @('plan', $Item.P5Plan)
    if ($currentPlan.PlanSHA256 -cne $Plan.PlanSHA256) { throw 'PlanChangedSincePreflight' }
    if ((Get-FileHash -LiteralPath $Item.Plan -Algorithm SHA256).Hash -ine $NativePlanSHA) {
        throw 'CapturePlanChangedSincePreflight'
    }
    Confirm-Supervisor
}

function Get-ErrorCode($ErrorRecord) {
    $message = $ErrorRecord.Exception.Message
    if ($message -cmatch '\A[A-Za-z][A-Za-z0-9]{0,63}\z') { return $message }
    return 'RunSeriesFailed'
}

function Confirm-Digests($Paths) {
    foreach ($path in $Paths.Keys) {
        if (![IO.File]::Exists($path) -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ine $Paths[$path]) {
            throw 'VerifiedProofChanged'
        }
    }
}

$journal = $null
$waiting = $false
$previous = @{}
try {
    if ($Start) {
        $handle = [IO.File]::Open($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Ledger),
            'CreateNew', 'Write', 'Read')
        $journal = [IO.StreamWriter]::new($handle, [Text.UTF8Encoding]::new($false))
        $journal.NewLine = [string][char]10
        $journal.AutoFlush = $true
    }
    foreach ($item in $items) {
        try {
            $plan = Invoke-SeriesCheck @('plan', $item.P5Plan)
            $preflight = Get-Preflight $item $plan
            if (!$Start) { Confirm-PlannedInputs $item $plan $preflight.PlanSHA256 }
        } catch {
            Write-SeriesEvent $item Waiting @{ Error = Get-ErrorCode $_ }
            if ($Start) { exit 2 }
            $waiting = $true
            continue
        }
        Write-SeriesEvent $item Ready @{ PlanSHA256=$plan.PlanSHA256 }
        if (!$Start) { continue }
        $verified = @{}
        try {
            foreach ($step in $plan.Runs) {
                $arm = $step.CaptureArm
                $expected = $preflight.Arms[$arm]
                Confirm-PlannedInputs $item $plan $preflight.PlanSHA256
                Confirm-Digests $previous
                Confirm-Digests $verified
                $existingNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
                foreach ($entry in Get-ChildItem -LiteralPath $ArchiveRoot -Force) { [void]$existingNames.Add($entry.Name) }
                Confirm-SlotFree
                Write-SeriesEvent $item Started @{ Step=$step.Step; Arm=$arm }
                $receipts = @(& $CaptureRunner -ProjectRoot $ProjectRoot -Plan $item.Plan -Arm $arm -CaptureP5Probe -Start -EmitReceipt |
                    Where-Object { $_.PSObject.Properties['Schema'] -and $_.Schema -ceq 'mandy-series-arm/1' })
                Confirm-Supervisor
                if ($receipts.Count -ne 1 -or $receipts[0].Arm -cne $arm) { throw 'MissingCaptureReceipt' }
                $capture = $receipts[0]
                $archive = (Resolve-Path -LiteralPath $capture.Archive).ProviderPath
                $name = [IO.Path]::GetFileName($archive)
                if ((Split-Path -Parent $archive) -ine $ArchiveRoot -or $name -cnotmatch '^[A-Za-z0-9][A-Za-z0-9.-]{0,100}\.zip$' -or
                    ([IO.File]::GetAttributes($archive) -band [IO.FileAttributes]::ReparsePoint)) { throw 'UnexpectedCaptureArchive' }
                if ($existingNames.Contains($name)) { throw 'ExistingCaptureArchive' }
                $directory = Join-Path $ArchiveRoot ("proof-" + [IO.Path]::GetFileNameWithoutExtension($name))
                $proof = Invoke-SeriesCheck @('accept', $item.P5Plan, $archive, $directory, '--step', $step.Step,
                    '--plan-sha256', $plan.PlanSHA256, '--archive-sha256', $capture.SHA256,
                    '--capture-plan-sha256', $expected.PlanSHA256, '--runner-sha256', $expected.RunnerSHA256)
                $paths = @{
                    $archive = $proof.ArchiveSHA256
                    (Join-Path $directory 'observed.json') = $proof.ObservationSHA256
                    (Join-Path $directory 'summary.json') = $proof.SummarySHA256
                }
                Confirm-Digests $paths
                foreach ($path in $paths.Keys) { $verified[$path] = $paths[$path] }
                Write-SeriesEvent $item Captured @{ Arm=$arm; Archive=$name; Verification=$proof }
            }
            Confirm-Digests $verified
            Confirm-SlotFree
            Write-SeriesEvent $item Complete @{ Captures=$plan.Runs.Count }
            $previous = $verified
        } catch {
            Write-SeriesEvent $item Failed @{ Error = Get-ErrorCode $_ }
            exit 1
        }
    }
} finally {
    if ($journal) { $journal.Dispose() }
}
if ($waiting) { exit 2 }
