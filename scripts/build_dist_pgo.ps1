# Builds the leonida.exe shipped to players with PGO on top of the `dist`
# profile (full LTO). Only for a release: tests and A/B runs use the plain
# `release` profile.
#
#   1. .\scripts\build_dist_pgo.ps1 -Phase Instrument
#        builds an instrumented exe into <Out>\instrumented\leonida.exe
#   2. play a few minutes with that exe (the bench route, 1440p and 4K), with
#        LLVM_PROFILE_FILE=<Out>\profiles\leonida-%p.profraw
#      the `pgo_gen` cfg writes the counters every 30 s, so a game ended
#      by force still leaves its profile
#   3. .\scripts\build_dist_pgo.ps1 -Phase Optimize
#        merges the profiles and builds <Out>\final\leonida.exe
#   4. compare the final exe with a plain `dist` build before shipping it
#
# Needs the `llvm-tools-preview` rustup component (llvm-profdata).

param(
    [Parameter(Mandatory = $true)][ValidateSet('Instrument', 'Optimize')][string]$Phase,
    [string]$Out = 'C:\leonida-targets\pgo',
    [string]$TargetBase = 'C:\leonida-targets'
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$profiles = Join-Path $Out 'profiles'
$merged = Join-Path $Out 'merged.profdata'

# No path of the builder's folders in the shipped exe (panic locations of the
# registry's crates and of what build scripts write): the cargo and rustup homes,
# this source and the builds are named neutrally, in both phases, so the profile's
# names match the build that uses it. (LEONIDA_BUILD, a release's name, takes out
# the last one: where the first start looks for its list in a build of one's own.)
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$remap = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$rustupHome=rustup", "--remap-path-prefix=$repo=mandy", "--remap-path-prefix=$TargetBase=build"

function Find-ProfData {
    $sysroot = (& rustc --print sysroot).Trim()
    $tool = Get-ChildItem -Path (Join-Path $sysroot 'lib\rustlib') -Recurse -Filter 'llvm-profdata.exe' -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $tool) { throw 'llvm-profdata not found: rustup component add llvm-tools-preview' }
    return $tool.FullName
}

Push-Location $repo
try {
    if ($Phase -eq 'Instrument') {
        New-Item -ItemType Directory -Force -Path $profiles | Out-Null
        Get-ChildItem -Path $profiles -Filter '*.profraw' -ErrorAction SilentlyContinue | Remove-Item -Force
        $env:CARGO_TARGET_DIR = Join-Path $TargetBase 'target-pgo-gen'
        $env:CARGO_ENCODED_RUSTFLAGS = "-Cprofile-generate=$profiles", '--cfg=pgo_gen', '-Ctarget-cpu=x86-64-v3' + $remap -join [char]0x1f
        & cargo build --profile dist -p leonida
        if ($LASTEXITCODE -ne 0) { throw 'instrumented build failed' }
        $dest = Join-Path $Out 'instrumented'
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'dist\leonida.exe') $dest -Force
        Write-Host "instrumented exe: $dest\leonida.exe"
        Write-Host "play with: LLVM_PROFILE_FILE=$profiles\leonida-%p.profraw"
    }
    else {
        # The game's only: the build's own tools, instrumented too, leave `default_*.profraw` there.
        $raw = @(Get-ChildItem -Path $profiles -Filter 'leonida-*.profraw' -ErrorAction SilentlyContinue)
        if ($raw.Count -eq 0) { throw "no .profraw in ${profiles}: play with the instrumented exe first" }
        $profdata = Find-ProfData
        & $profdata merge -o $merged @($raw | ForEach-Object { $_.FullName })
        if ($LASTEXITCODE -ne 0) { throw 'llvm-profdata merge failed' }
        $env:CARGO_TARGET_DIR = Join-Path $TargetBase 'target-pgo-use'
        $env:CARGO_ENCODED_RUSTFLAGS = "-Cprofile-use=$merged", '-Cllvm-args=-pgo-warn-missing-function', '-Ctarget-cpu=x86-64-v3' + $remap -join [char]0x1f
        & cargo build --profile dist -p leonida
        if ($LASTEXITCODE -ne 0) { throw 'optimized build failed' }
        $dest = Join-Path $Out 'final'
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'dist\leonida.exe') $dest -Force
        Write-Host "PGO exe: $dest\leonida.exe ($($raw.Count) profiles merged)"
    }
}
finally {
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS, Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    Pop-Location
}
