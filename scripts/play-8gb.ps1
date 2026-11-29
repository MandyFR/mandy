# Leonida, 8 GB card / 16 GB RAM profile.
#
# This is the best 540p combination measured on the RTX 3060 Ti 8 GB on
# 2026-11-29, after the VIctory 8 GB reports (Marvisak/VIctory #1820):
#
#   - LEONIDA_TEXTURE_BUDGET_MB=4000 bounds the host copies of textures.
#     resource::room() still refuses new copies while the card is over the
#     DXGI budget; both are needed on 8 GB.
#   - LEONIDA_TEXTURE_STAGE_MB=1024 drains that queue without the 2 GB
#     staging backlog the 32 GB-RAM reports use.
#   - LEONIDA_CARD_BUFFERS_MB=1024 is the 8 GB end of the reported range;
#     1536 is too much, 512 costs too much CPU (19 -> 7 fps here).
#   - 512 MB of title-memory windows. 0 caused a shared-buffer OOM.
#
# The VIctory fork's 256 KiB / tails window trick is deliberately not used:
# in this runtime it created 37,579 windows / 36 GB of PC memory and paged
# the game to 1 fps. Its plain-window host-copy patch is not here.
#
# Expect about 18-19 fps in the prison interiors, 15-19 in the cutscenes,
# 7.7-7.8 GB of VRAM and about 1 GB of free RAM on a 16 GB machine. The
# remaining failures at the heaviest cutscenes are the 8 GB / 16 GB wall,
# not the texture queue.
#
#   powershell -ExecutionPolicy Bypass -File scripts\play-8gb.ps1 -Game <dump>
param(
    [Parameter(Mandatory = $true)][string]$Game,
    [string]$Data = (Join-Path $env:LOCALAPPDATA "Leonida\d3d12"),
    [switch]$Quality,
    [switch]$NoPrecompile,
    [switch]$Log,
    [switch]$DryRun
)

$more = @{
    LEONIDA_WINDOWS_BAR_MB           = '512'
    LEONIDA_TEXTURE_BUDGET_MB        = '4000'
    LEONIDA_TEXTURE_STAGE_MB         = '1024'
    LEONIDA_TEXTURE_NO_WAIT          = '1'
    LEONIDA_CARD_BUFFERS_MB          = '1024'
    LEONIDA_CARD_BUFFERS_MIN_KB      = '64'
    LEONIDA_CARD_ROOM_FOR_TARGETS_MB = '3584'
    LEONIDA_PAGE_WRITES              = '262'
    LEONIDA_HEAP_RECHECK_EVERY       = '120'
    LEONIDA_JOIN_PARTS               = '1'
    LEONIDA_BAKE_TEXTURES_MS         = '0'
}

$launch = @{
    Game       = $Game
    Data       = $Data
    SeriesS    = $true
    Resolution = '540'
    More       = $more
}
if ($Quality) { $launch.Quality = $true }
if ($NoPrecompile) { $launch.NoPrecompile = $true }
if ($Log) { $launch.Log = $true }
if ($DryRun) { $launch.DryRun = $true }

& (Join-Path $PSScriptRoot 'play-d3d12.ps1') @launch
