# Run the CI of git.leonida.now pull requests on this PC and post the result on each pull request, while the
# project's Forgejo has no runners. Same as `python -I scripts/local_ci.py`, see that file.
#
#   .\scripts\run_ci_local.ps1 -Pr 2
#   .\scripts\run_ci_local.ps1 -Pr 2,3 -NoPost
#   .\scripts\run_ci_local.ps1 -Pr 2 -Quick      # quick run: no-game-data, docs checks, tests related to the change
#                                                 (the default for launcher, Setup, scripts or docs pull requests)
#   .\scripts\run_ci_local.ps1 -Pr 2 -Full       # everything: all tests, the Rust steps, the translator suite
#   .\scripts\run_ci_local.ps1 -Pr 2 -Jobs 6     # 6 jobs instead of this PC's logical CPUs minus one or two
#   .\scripts\run_ci_local.ps1 -Pr 2 -Clean      # start the reused worktree over
param(
    [Parameter(Mandatory = $true)][int[]]$Pr,
    [switch]$NoPost,
    [switch]$Quick,
    [switch]$Full,
    [switch]$AiAssisted,
    [int]$Jobs = 0,
    [switch]$Clean,
    [switch]$TrustPrCode,   # run a pull request that changes how the checks run, after reading those changes
    [string[]]$ExpectHead = @()   # PR=SHA: refuse a pull request whose head is not that commit
)
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'local_ci.py'
$argsList = @('-I', $script)
foreach ($n in $Pr) { $argsList += @('--pr', "$n") }
if ($NoPost) { $argsList += '--no-post' }
if ($Quick) { $argsList += '--quick' }
if ($Full) { $argsList += '--full' }
if ($AiAssisted) { $argsList += '--ai-assisted' }
if ($Jobs -gt 0) { $argsList += @('--jobs', "$Jobs") }
if ($TrustPrCode) { $argsList += '--trust-pr-code' }
if ($Clean) { $argsList += '--clean' }
foreach ($e in $ExpectHead) { $argsList += @('--expect-head', $e) }
$python = (Get-Command python -ErrorAction SilentlyContinue)
if (-not $python) { $python = (Get-Command py -ErrorAction SilentlyContinue) }
if (-not $python) { Write-Host 'Python 3 is needed (python or py on PATH).'; exit 1 }
& $python.Source @argsList
exit $LASTEXITCODE
