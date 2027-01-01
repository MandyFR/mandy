<#
.SYNOPSIS
  Builds Mandy's release files: mandy-win64.zip and SHA256SUMS.txt, as the launcher's updater reads them.

.DESCRIPTION
  The zip holds only the names the updater extracts (launcher/src-tauri/src/updater.rs, allowed_release_entry), at the
  archive's root, in their exact case:
    mandy-launcher.exe   the launcher (-Launcher, Mandy.exe): the updater replaces the running launcher with it
    leonida.exe          the game's runtime (-Leonida)
    pipeline-recipes.bin the shipped pipeline list (-Recipes)
    vcruntime140.dll, vcruntime140_1.dll, msvcp140.dll   Microsoft's Visual C++ runtime, only with -Runtime
    shader-replace/...   the compiled replacement shaders (-ShaderReplace, target\shader-replace of the build), which
                         the game loads from shader-replace beside leonida.exe (LEONIDA_SHADER_REPLACE=0 reads none)
    scripts/native/...   the native engine's programs, only with -Native: leonida-native.exe, leonida_native.dll,
                         make-pack.exe and D3D12/D3D12Core.dll, as scripts\build_native.ps1 leaves them. Without them the
                         launcher does not offer that engine. Under scripts/, which launchers up to 2.2.1 take when they
                         update (native/ they leave out): the launcher puts them in native/ when it starts
    linux/SHA256SUMS.txt what mandy-linux64.tar.gz must be, only with -LinuxFile: Linux's launcher updates itself from
                         that file, and trusts it because this zip says so. Windows' launcher passes over it
    macos/SHA256SUMS.txt what Mandy.pkg must be, only with -MacFile: the same for a Mac's launcher
    LICENSE              the project's licence (-License, the repository's LICENSE by default)
  Nothing else goes in: no game data, no config, no other file.

  The launcher is NOT stored as mandy.exe: the updater writes mandy.exe as a plain file beside leonida.exe (where
  Mandy.exe runs, the same file on Windows), and once it has written mandy.exe it deletes leonida.exe there (its
  legacy migration). mandy-launcher.exe is the name it takes for the launcher itself.

  SHA256SUMS.txt is one line "<sha256 in lower case>  mandy-win64.zip" (updater.rs, parse_checksum), LF, no BOM, and one
  for mandy-linux64.tar.gz with -LinuxFile and for Mandy.pkg with -MacFile. Lines of Mandy's other packages for Linux already in it are kept. The order is
  make-release-linux.sh and the Mac's installer first, this script after them: one made again is another file, which the zip
  does not know.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File launcher\scripts\make-release.ps1 `
    -Launcher D:\leonida-targets\target-launcher\release\Mandy.exe -Leonida <bin>\leonida.exe `
    -Recipes <bin>\pipeline-recipes.bin -ShaderReplace <repo>\target\shader-replace -Out D:\mandy-release-2.1.0

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File launcher\scripts\make-release.ps1 -About -Launcher <Mandy.exe>

  Only says whether that launcher was built with the places of the address book (docs/where-is-mandy.md): how many, never
  which.
#>
[CmdletBinding(DefaultParameterSetName = 'Release')]
param(
  [Parameter(Mandatory = $true)] [string] $Launcher,
  [Parameter(Mandatory = $true, ParameterSetName = 'About')] [switch] $About,
  [Parameter(Mandatory = $true, ParameterSetName = 'Release')] [string] $Leonida,
  [Parameter(Mandatory = $true, ParameterSetName = 'Release')] [string] $Recipes,
  [Parameter(Mandatory = $true, ParameterSetName = 'Release')] [string] $Out,
  # The compiled replacement shaders: the build's target\shader-replace (apps/leonida/build.rs), with its variant
  # folders and its shadow-atlas-layout mark. Required: without them the game runs without its replacement shaders.
  [Parameter(Mandatory = $true, ParameterSetName = 'Release')] [string] $ShaderReplace,
  # The licence to ship; the repository's LICENSE when not given.
  [string] $License,
  # A folder holding vcruntime140.dll, vcruntime140_1.dll and msvcp140.dll; without it the DLLs are left out.
  [string] $Runtime,
  # The folder scripts\build_native.ps1 filled: the native engine's programs.
  [string] $Native,
  # The mandy-linux64.tar.gz of the same release, made before (make-release-linux.sh).
  [string] $LinuxFile,

  # The Mandy.pkg of the same release, made before (tools/macos/build-release.sh, on a Mac).
  [string] $MacFile,
  [string] $Version = '2.1.0'
)

$ErrorActionPreference = 'Stop'
# Set here, not as the parameter's default: Windows PowerShell 5.1 has no $PSScriptRoot in param defaults under -File.
if (-not $License) { $License = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) '..\..\LICENSE' }
Set-StrictMode -Version 3

# The updater's own limits (updater.rs): a member over 128 MiB or an archive over 256 MiB is refused.
$MaxMember = 128MB
$MaxZip = 256MB
$AssetName = 'mandy-win64.zip'
$ChecksumsName = 'SHA256SUMS.txt'

function Get-InputFile([string] $Path, [string] $What) {
  if (-not $Path) { throw "$What is required" }
  $item = Get-Item -LiteralPath $Path -ErrorAction SilentlyContinue
  if (-not $item -or $item.PSIsContainer) { throw "$What not found: $Path" }
  if ($item.Length -le 0) { throw "$What is empty: $Path" }
  if ($item.Length -gt $MaxMember) { throw "$What is over the updater's 128 MiB limit per file: $Path" }
  return $item.FullName
}

# The places of Mandy, none of which is in the repository: the file MANDY_BOOK_PLACES names, compared with what the launcher
# holds. Their number only: an address is never written out.
function Show-Places([string] $Exe) {
  if (-not $env:MANDY_BOOK_PLACES) {
    Write-Warning '================================================================='
    Write-Warning 'MANDY_BOOK_PLACES is not set: nothing says that this launcher knows any address of Mandy.'
    Write-Warning 'Without them it never finds an update. Not for a release.'
    Write-Warning '================================================================='
    return
  }
  # A line is a folder, then voice= and releases= (src-tauri/src/place.rs).
  $lines = @([System.IO.File]::ReadAllLines($env:MANDY_BOOK_PLACES) | ForEach-Object { $_.Trim() } | Where-Object { $_ -like 'https://*' })
  $places = @($lines | ForEach-Object { ($_ -split '\s+')[0] })
  $others = @($lines | Where-Object { $_ -notmatch '\sreleases=' }).Count
  $held = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($Exe))
  $found = @($places | Where-Object { $held.Contains($_) }).Count
  if ($places.Count -eq 0 -or $found -ne $places.Count) {
    throw "This launcher holds $found of the $($places.Count) places of MANDY_BOOK_PLACES: build it again with that variable set"
  }
  Write-Host "Places  : $found (MANDY_BOOK_PLACES): $($found - $others) with releases, $others other(s)"
  # Where the games are counted and the bug reports go.
  $relay = @([System.IO.File]::ReadAllLines($env:MANDY_BOOK_PLACES) | Where-Object { $_ -match '^\s*relay\s+(\S+)' } | ForEach-Object { $Matches[1] })
  if ($relay.Count -eq 0) { Write-Warning 'No relay in MANDY_BOOK_PLACES: this launcher counts no game, and a bug report can only be saved as a file' }
  elseif (-not $held.Contains($relay[0])) { throw 'This launcher does not hold the relay of MANDY_BOOK_PLACES: build it again with that variable set' }
  if ($others -lt 2) { Write-Warning "Only $others place(s) besides those with releases: two voices must agree on a book, and three give room to lose one" }
}

if ($About) {
  Show-Places (Get-InputFile $Launcher '-Launcher (Mandy.exe)')
  return
}

# Archive name -> source file. The names are the updater's, exactly (release-entries-begin/end: updater.rs tests read
# this list).
$entries = [ordered]@{}
# release-entries-begin
$entries['mandy-launcher.exe'] = Get-InputFile $Launcher '-Launcher (Mandy.exe)'
$entries['leonida.exe'] = Get-InputFile $Leonida '-Leonida (leonida.exe)'
$entries['pipeline-recipes.bin'] = Get-InputFile $Recipes '-Recipes (pipeline-recipes.bin)'
if ($Runtime) {
  if (-not (Test-Path -LiteralPath $Runtime -PathType Container)) { throw "-Runtime folder not found: $Runtime" }
  foreach ($dll in @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll')) {
    $entries[$dll] = Get-InputFile (Join-Path $Runtime $dll) "-Runtime $dll"
  }
}
# release-entries-end
# native-entries-begin
if ($Native) {
  if (-not (Test-Path -LiteralPath $Native -PathType Container)) { throw "-Native folder not found: $Native" }
  foreach ($file in @('native/leonida-native.exe', 'native/leonida_native.dll', 'native/make-pack.exe', 'native/D3D12/D3D12Core.dll')) {
    $entries["scripts/$file"] = Get-InputFile (Join-Path $Native $file.Substring(7)) "-Native $file"
  }
  # Whose work it is made from, and the licences of the code of others in it.
  $source = Join-Path $PSScriptRoot '..\..\native'
  $entries['licenses/native/NOTICE.md'] = Get-InputFile (Join-Path $source 'NOTICE.md') 'native\NOTICE.md'
  foreach ($of in @('libdeflate-1.27', 'opus-1.5.2')) {
    $entries["licenses/native/$of-COPYING.txt"] = Get-InputFile (Join-Path $source "third-party\$of\COPYING") "$of's COPYING"
  }
  $entries['licenses/native/nis-LICENSE.txt'] = Get-InputFile (Join-Path $source 'crates\leonida-native-pc\shaders\nis\LICENSE.txt') "NIS's LICENSE.txt"
} else {
  Write-Warning 'No -Native: this release is without the native engine, and its launcher does not offer it'
}
# native-entries-end

# The compiled replacement shaders, under shader-replace/ as the game looks for them beside leonida.exe (the updater
# takes any file under shader-replace/), then the licence.
if (-not (Test-Path -LiteralPath $ShaderReplace -PathType Container)) { throw "-ShaderReplace folder not found: $ShaderReplace" }
$shaderRoot = (Resolve-Path -LiteralPath $ShaderReplace).Path
$shaderFiles = @(Get-ChildItem -LiteralPath $shaderRoot -Recurse -File | Where-Object { $_.Extension -ne '.part' })
if ($shaderFiles.Count -eq 0) { throw "-ShaderReplace holds no file: $ShaderReplace" }
if (-not (Test-Path -LiteralPath (Join-Path $shaderRoot 'shadow-atlas-layout') -PathType Leaf)) {
  throw "-ShaderReplace has no shadow-atlas-layout mark (not a build of this tree): $ShaderReplace"
}
# Both pressed (pack.mjs): a zip alone makes 23 MB more of them, and some hosts take no file over 100 MB.
$pressed = Join-Path ([System.IO.Path]::GetTempPath()) "mandy-pressed-$PID"
New-Item -ItemType Directory -Force -Path $pressed | Out-Null
foreach ($one in @(@('folder', $shaderRoot, 'all.bin'), @('file', $entries['pipeline-recipes.bin'], 'pipeline-recipes.bin'))) {
  & node (Join-Path $PSScriptRoot 'pack.mjs') $one[0] $one[1] (Join-Path $pressed $one[2])
  if ($LASTEXITCODE -ne 0) { throw "pack.mjs did not press $($one[1])" }
}
$entries['shader-replace/packed/all.bin'] = Join-Path $pressed 'all.bin'
$entries['pipeline-recipes.bin'] = Join-Path $pressed 'pipeline-recipes.bin'

$linuxLine = ''
$linuxSums = $null
if ($LinuxFile) {
  $linuxPath = Get-InputFile $LinuxFile '-LinuxFile (mandy-linux64.tar.gz)'
  if ((Split-Path -Leaf $linuxPath) -cne 'mandy-linux64.tar.gz') { throw "-LinuxFile is not mandy-linux64.tar.gz: $linuxPath" }
  $linuxLine = "$((Get-FileHash -LiteralPath $linuxPath -Algorithm SHA256).Hash.ToLowerInvariant())  mandy-linux64.tar.gz`n"
  $linuxSums = [System.IO.Path]::GetTempFileName()
  [System.IO.File]::WriteAllText($linuxSums, $linuxLine, (New-Object System.Text.UTF8Encoding($false)))
  $entries['linux/SHA256SUMS.txt'] = $linuxSums
} else {
  Write-Warning "No -LinuxFile: Linux's launcher will update the game and not itself"
}

# A Mac's launcher goes by the same: this zip is what the address book speaks for, and it says what Mandy.pkg must be.
$macLine = ''
$macSums = $null
if ($MacFile) {
  $macPath = Get-InputFile $MacFile '-MacFile (Mandy.pkg)'
  if ((Split-Path -Leaf $macPath) -cne 'Mandy.pkg') { throw "-MacFile is not Mandy.pkg: $macPath" }
  $macLine = "$((Get-FileHash -LiteralPath $macPath -Algorithm SHA256).Hash.ToLowerInvariant())  Mandy.pkg`n"
  $macSums = [System.IO.Path]::GetTempFileName()
  [System.IO.File]::WriteAllText($macSums, $macLine, (New-Object System.Text.UTF8Encoding($false)))
  $entries['macos/SHA256SUMS.txt'] = $macSums
} else {
  Write-Warning "No -MacFile: a Mac's launcher will not update itself to this release"
}

$entries['LICENSE'] = Get-InputFile $License '-License'
# The notices of the third-party code built into leonida.exe (libraries under MIT, Apache-2.0, BSD and the like),
# under licenses/ where the updater takes any file.
$entries['licenses/THIRD-PARTY-NOTICES.txt'] = Get-InputFile (Join-Path $PSScriptRoot '..\..\THIRD-PARTY-NOTICES.txt') 'THIRD-PARTY-NOTICES.txt'

# A program says where its source lay when nothing takes that out (--remap-path-prefix), and with it the name of the
# Windows account of whoever built it: in letters of one byte or of two, with either slash.
function Assert-NoBuilder([string] $Name, [string] $Path) {
  $latin = [System.Text.Encoding]::GetEncoding(28591)
  $held = $latin.GetString([System.IO.File]::ReadAllBytes($Path))
  $again = 'build it again with --remap-path-prefix (scripts\build_dist_pgo.ps1 and scripts\build_native.ps1 have them)'
  $source = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
  foreach ($folder in @($env:USERPROFILE.TrimEnd('\'), $source.TrimEnd('\'))) {
    foreach ($form in @($folder, $folder.Replace('\', '/'), $folder.Replace('\', '\\'))) {
      foreach ($encoding in @([System.Text.Encoding]::UTF8, [System.Text.Encoding]::Unicode)) {
        if ($held.IndexOf($latin.GetString($encoding.GetBytes($form)), [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
          throw "$Name holds the path of the builder's own folder: $again"
        }
      }
    }
  }
  # Ours may have been built in any folder: none of their sources says where on a drive it lay.
  if ($Name -match '(leonida|mandy|make-pack)[^/]*$') {
    $lay = [regex]::Match($held, '(?<![A-Za-z])[A-Za-z]:[\\/][\w .@+\\/-]{1,240}\.rs(?!\w)')
    if ($lay.Success) { throw "$Name says where a source of it lay ($($lay.Value)): $again" }
  }
}
foreach ($name in @($entries.Keys | Where-Object { $_ -match '\.(exe|dll)$' })) { Assert-NoBuilder $name $entries[$name] }

# Two different inputs, never one file under two names (a launcher given as -Leonida, say).
$sources = @($entries.Values | ForEach-Object { $_.ToLowerInvariant() })
if (($sources | Select-Object -Unique).Count -ne $sources.Count) { throw 'The same file was given for two entries' }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outDir = (Resolve-Path -LiteralPath $Out).Path
$zipPath = Join-Path $outDir $AssetName
$sumsPath = Join-Path $outDir $ChecksumsName
$packages = ''
if (Test-Path -LiteralPath $sumsPath) {
  $packages = -join @([System.IO.File]::ReadAllLines($sumsPath) | Where-Object { $_ -cmatch '^[0-9a-f]{64}  (mandy[-_]\d|bc250-)\S*$' } | ForEach-Object { "$_`n" })
}
foreach ($old in @($zipPath, $sumsPath)) {
  if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force }
}

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Create)
try {
  foreach ($name in $entries.Keys) {
    # File entries only, with their exact names (no folder entries).
    [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
      $zip, $entries[$name], $name, [System.IO.Compression.CompressionLevel]::Optimal)
  }
}
finally {
  $zip.Dispose()
  if ($linuxSums) { Remove-Item -LiteralPath $linuxSums -Force }
  if ($macSums) { Remove-Item -LiteralPath $macSums -Force }
  Remove-Item -LiteralPath $pressed -Recurse -Force -ErrorAction SilentlyContinue
}

$zipItem = Get-Item -LiteralPath $zipPath
if ($zipItem.Length -gt $MaxZip) { throw "$AssetName is over the updater's 256 MiB limit ($($zipItem.Length) bytes)" }

# Read back: exactly the names written, nothing else.
$check = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
try {
  $names = @($check.Entries | ForEach-Object { $_.FullName })
}
finally {
  $check.Dispose()
}
$expected = @($entries.Keys)
if ((Compare-Object -CaseSensitive $names $expected) -or $names.Count -ne $expected.Count) {
  throw "Unexpected entries in ${AssetName}: $($names -join ', ')"
}

$hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
[System.IO.File]::WriteAllText($sumsPath, "$hash  $AssetName`n" + $linuxLine + $macLine + $packages, (New-Object System.Text.UTF8Encoding($false)))

$mib = [math]::Round($zipItem.Length / 1MB, 1)
Write-Host ''
Write-Host "Entries : $($names.Count) ($(@($names | Where-Object { $_ -notlike 'shader-replace/*' }) -join ', '), and $(@($names | Where-Object { $_ -like 'shader-replace/*' }).Count) under shader-replace/)"
Write-Host "Zip     : $zipPath"
Write-Host "Size    : $($zipItem.Length) bytes ($mib MiB)"
Write-Host "SHA-256 : $hash"
Write-Host "Sums    : $sumsPath"
Show-Places $entries['mandy-launcher.exe']
Write-Host ''
Write-Host "Next: tag v$Version on Mandy's GitHub and attach $AssetName, $ChecksumsName and every other file it names to its release. The launcher reads versions and checksums there only."
