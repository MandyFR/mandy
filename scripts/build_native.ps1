# Builds the native engine's programs (native/, docs/native-engine.md) as they are shipped, into <Out>:
#
#   leonida-native.exe, leonida_native.dll, make-pack.exe, D3D12\D3D12Core.dll
#
#   .\scripts\build_native.ps1 -Out C:\mandy-native -Core <Mandy's folder>\D3D12\D3D12Core.dll
#
# With a profile of how it is played (native\docs\PC_SYSTEM.md, "A build that knows how it is played"): once with -Train, which is slower and counts;
# somebody plays it; llvm-profdata merge; then once more with -Profile <the .profdata>. The two need folders of their own (-TargetDir).
#
# launcher\scripts\make-release.ps1 takes that folder as -Native. Needs what native/ needs: a C compiler and dxc.exe.
#
# -Release: for the players. Stops where who has the last release's render pack would keep programs of it that are others now
# (native\pack\crates\leonida-native-pack\tests\released.rs), where nobody said that this was looked at, or where git does not have that release. Without it
# that is one line, here and once more at the end.

param(
    [Parameter(Mandatory = $true)][string]$Out,
    # Microsoft's Direct3D 12 runtime, the one leonida.exe itself plays with (1.620).
    [Parameter(Mandatory = $true)][string]$Core,
    [string]$TargetDir = 'C:\leonida-targets\target-native',
    # Makes the engine count what runs how often, for a profile.
    [switch]$Train,
    # Builds the engine by this profile.
    [string]$Profile = '',
    # It is for the players: see above.
    [switch]$Release,
    # Only looks at what is in <Out>.
    [switch]$Check
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$programs = 'leonida-native.exe', 'leonida_native.dll', 'make-pack.exe'
$warning = ''

# As make-release.ps1 looks at every program of a release: none may name the folder of whoever built it,
# nor those of this source and of this build.
function Find-Builder([string]$Path) {
    $latin = [Text.Encoding]::GetEncoding(28591)
    $held = $latin.GetString([IO.File]::ReadAllBytes($Path))
    foreach ($folder in @($env:USERPROFILE, $repo, $TargetDir | ForEach-Object { $_.TrimEnd('\', '/').Replace('/', '\') })) {
        foreach ($form in $folder, $folder.Replace('\', '/'), $folder.Replace('\', '\\')) {
            foreach ($encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
                if ($held.IndexOf($latin.GetString($encoding.GetBytes($form)), [StringComparison]::OrdinalIgnoreCase) -ge 0) { return $true }
            }
        }
    }
    return $false
}

if (-not $Check) {
    if (-not (Test-Path -LiteralPath $Core -PathType Leaf)) { throw "-Core not found: $Core" }
    # (The same words for all four as scripts\build_dist_pgo.ps1. The build's folder holds sources too: those the engine takes from Stable.)
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
    $flags = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$rustupHome=rustup", "--remap-path-prefix=$repo=mandy", "--remap-path-prefix=$TargetDir=build"
    if ($Train -and $Profile) { throw '-Train or -Profile, not both' }
    # (What leonida.exe is built for as well: the game's own program asks for no less.)
    $engine = @($flags) + '-Ctarget-cpu=x86-64-v3'
    if ($Train) { $engine += '-Cprofile-generate' }
    if ($Profile) { $engine += "-Cprofile-use=$((Resolve-Path -LiteralPath $Profile).Path)", '-Cllvm-args=-pgo-warn-missing-function' }
    $before = $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR, $env:LEONIDA_NATIVE_BUILD_ID, $env:CARGO_PROFILE_RELEASE_DEBUG, $env:LEONIDA_NATIVE_PROFILE_TRAIN, $env:LEONIDA_PACK_MUST_LOOK
    Push-Location (Join-Path $repo 'native')
    try {
        $env:CARGO_TARGET_DIR = $TargetDir
        $env:LEONIDA_NATIVE_BUILD_ID = (& git -C $repo rev-parse --short=12 HEAD).Trim()
        # (No line tables: nobody of the players has a use for them, and they cost gigabytes on this drive.)
        # (LEONIDA_NATIVE_NAMES=1: functions keep their names and lines, for a profile.)
        $env:CARGO_PROFILE_RELEASE_DEBUG = if ($env:LEONIDA_NATIVE_NAMES -eq '1') { 'line-tables-only' } else { 'false' }
        # First, for the engine takes longer. Not with the release's profile: that links the test through the whole converter (`lto`), which takes minutes and
        # tells no more. (What the test says of itself, `reading::`, is left out.)
        if (Test-Path -LiteralPath 'pack\crates\leonida-native-pack\tests\released.rs' -PathType Leaf) {
            $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
            $test = 'test', '--locked', '--config', 'profile.dev.debug=false', '-p', 'leonida-native-pack', '--test', 'released'
            $said = @()
            # (Then it fails as well where it cannot look, and this says so.)
            $env:LEONIDA_PACK_MUST_LOOK = '1'
            $wrong = 'the test of the render pack does not build'
            & cargo @test --no-run
            if ($LASTEXITCODE -eq 0) {
                $wrong = 'who has the last release''s render pack may keep programs that are others now, or the test for that could not look'
                $said = & cargo @test --quiet '--' --skip reading::
            }
            if ($LASTEXITCODE -ne 0 -and $Release) { Write-Host ($said -join "`n"); throw $wrong }
            if ($LASTEXITCODE -ne 0) { $warning = "$wrong. -Release would stop here. More, in native: cargo test -p leonida-native-pack --test released"; Write-Warning $warning }
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $engine -join [char]0x1f
        $env:LEONIDA_NATIVE_PROFILE_TRAIN = if ($Train) { '1' } else { $null }
        # (Its target is named, so that build scripts and macros do not count; and in all three kinds of build, for the functions' names go by it.)
        & cargo build --release --locked --target x86_64-pc-windows-msvc -p leonida-native
        if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
        $env:LEONIDA_NATIVE_PROFILE_TRAIN = $null
        & cargo build --release --locked -p leonida-native-pack
        if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
    }
    finally {
        Pop-Location
        $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR, $env:LEONIDA_NATIVE_BUILD_ID, $env:CARGO_PROFILE_RELEASE_DEBUG, $env:LEONIDA_NATIVE_PROFILE_TRAIN, $env:LEONIDA_PACK_MUST_LOOK = $before
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $Out 'D3D12') | Out-Null
    foreach ($program in $programs) {
        $made = if ($program -eq 'make-pack.exe') { 'release' } else { 'x86_64-pc-windows-msvc\release' }
        Copy-Item -LiteralPath (Join-Path $TargetDir "$made\$program") -Destination $Out -Force
    }
    Copy-Item -LiteralPath $Core -Destination (Join-Path $Out 'D3D12\D3D12Core.dll') -Force
}

foreach ($program in $programs + 'D3D12\D3D12Core.dll') {
    $file = Get-Item -LiteralPath (Join-Path $Out $program)
    if (Find-Builder $file.FullName) { throw "$program holds the path of the builder's own folder" }
    Write-Host ('{0,-26} {1,12:n0} bytes  {2}' -f $program, $file.Length, (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant())
}
Write-Host "No path of the builder's folder in them. For make-release.ps1: -Native $Out"
if ($warning) { Write-Warning $warning }
