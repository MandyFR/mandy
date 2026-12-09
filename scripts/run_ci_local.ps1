# Run the CI of git.leonida.now pull requests on this PC and post the result on each pull request, while the
# project's Forgejo has no runners. Same as `python -I scripts/local_ci.py`, see that file.
#
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<head sha>      # -ExpectHead is required for each pull request:
#                                                                   # 12 to 40 hex characters of the head you read
#   .\scripts\run_ci_local.ps1 -Pr 2,3 -ExpectHead 2=<sha>,3=<sha> -NoPost
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<sha> -Quick    # no-game-data, docs checks, tests related to the
#                                                                   # change (default for launcher, Setup, scripts, docs)
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<sha> -Full     # everything: all tests, Rust, translator suite
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<sha> -Jobs 6   # 6 jobs instead of the logical CPUs minus 1 or 2
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<sha> -Clean    # fetch the mirror over again
#   .\scripts\run_ci_local.ps1 -Pr 2 -ExpectHead 2=<sha> -AiAssisted 'Claude Code'   # AI-assisted line, naming who
#
# Posting: the normal mode is one comment, with MANDY_FORGEJO_TOKEN set to a token that has only the issue scope.
# -SetStatus also sets the local-ci commit status: that needs repository write (which can push) and is meant for a
# future runner server with a bot account the admins manage, not for contributors' PCs.
param(
    [Parameter(Mandatory = $true)][int[]]$Pr,
    [Parameter(Mandatory = $true)][string[]]$ExpectHead,   # PR=SHA for each pull request: the head you read
    [switch]$NoPost,
    [switch]$SetStatus,
    [switch]$Quick,
    [switch]$Full,
    [string]$AiAssisted,   # who assisted, for the comment's AI-assisted line ('' gives the line without a name)
    [int]$Jobs = 0,
    [switch]$Clean,
    [switch]$TrustPrCode   # run a pull request that changes how the checks run, after reading those changes
)
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'local_ci.py'
$argsList = @('-I', $script)
foreach ($n in $Pr) { $argsList += @('--pr', "$n") }
foreach ($e in $ExpectHead) { $argsList += @('--expect-head', $e) }
if ($NoPost) { $argsList += '--no-post' }
if ($SetStatus) { $argsList += '--set-status' }
if ($Quick) { $argsList += '--quick' }
if ($Full) { $argsList += '--full' }
if ($PSBoundParameters.ContainsKey('AiAssisted')) {
    if ($AiAssisted) { $argsList += "--ai-assisted=$AiAssisted" } else { $argsList += '--ai-assisted' }
}
if ($Jobs -gt 0) { $argsList += @('--jobs', "$Jobs") }
if ($TrustPrCode) { $argsList += '--trust-pr-code' }
if ($Clean) { $argsList += '--clean' }
$python = (Get-Command python -ErrorAction SilentlyContinue)
if (-not $python) { $python = (Get-Command py -ErrorAction SilentlyContinue) }
if (-not $python) { Write-Host 'Python 3 is needed (python or py on PATH).'; exit 1 }
& $python.Source @argsList
exit $LASTEXITCODE
