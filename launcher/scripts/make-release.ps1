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
    LICENSE              the project's licence (-License, the repository's LICENSE by default)
  Nothing else goes in: no game data, no config, no other file.

  The launcher is NOT stored as mandy.exe: the updater writes mandy.exe as a plain file beside leonida.exe (where
  Mandy.exe runs, the same file on Windows), and once it has written mandy.exe it deletes leonida.exe there (its
  legacy migration). mandy-launcher.exe is the name it takes for the launcher itself.

  SHA256SUMS.txt is one line "<sha256 in lower case>  mandy-win64.zip" (updater.rs, parse_checksum), LF, no BOM.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File launcher\scripts\make-release.ps1 `
    -Launcher D:\leonida-targets\target-launcher\release\Mandy.exe -Leonida <bin>\leonida.exe `
    -Recipes <bin>\pipeline-recipes.bin -ShaderReplace <repo>\target\shader-replace -Out D:\mandy-release-2.1.0
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)] [string] $Launcher,
  [Parameter(Mandatory = $true)] [string] $Leonida,
  [Parameter(Mandatory = $true)] [string] $Recipes,
  [Parameter(Mandatory = $true)] [string] $Out,
  # The compiled replacement shaders: the build's target\shader-replace (apps/leonida/build.rs), with its variant
  # folders and its shadow-atlas-layout mark. Required: without them the game runs without its replacement shaders.
  [Parameter(Mandatory = $true)] [string] $ShaderReplace,
  # The licence to ship; the repository's LICENSE when not given.
  [string] $License,
  # A folder holding vcruntime140.dll, vcruntime140_1.dll and msvcp140.dll; without it the DLLs are left out.
  [string] $Runtime,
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

# The compiled replacement shaders, under shader-replace/ as the game looks for them beside leonida.exe (the updater
# takes any file under shader-replace/), then the licence.
if (-not (Test-Path -LiteralPath $ShaderReplace -PathType Container)) { throw "-ShaderReplace folder not found: $ShaderReplace" }
$shaderRoot = (Resolve-Path -LiteralPath $ShaderReplace).Path
$shaderFiles = @(Get-ChildItem -LiteralPath $shaderRoot -Recurse -File | Where-Object { $_.Extension -ne '.part' })
if ($shaderFiles.Count -eq 0) { throw "-ShaderReplace holds no file: $ShaderReplace" }
if (-not (Test-Path -LiteralPath (Join-Path $shaderRoot 'shadow-atlas-layout') -PathType Leaf)) {
  throw "-ShaderReplace has no shadow-atlas-layout mark (not a build of this tree): $ShaderReplace"
}
foreach ($file in $shaderFiles) {
  $relative = $file.FullName.Substring($shaderRoot.Length).TrimStart('\', '/') -replace '\\', '/'
  $entries["shader-replace/$relative"] = Get-InputFile $file.FullName "-ShaderReplace $relative"
}

$entries['LICENSE'] = Get-InputFile $License '-License'
# The notices of the third-party code built into leonida.exe (libraries under MIT, Apache-2.0, BSD and the like),
# under licenses/ where the updater takes any file.
$entries['licenses/THIRD-PARTY-NOTICES.txt'] = Get-InputFile (Join-Path $PSScriptRoot '..\..\THIRD-PARTY-NOTICES.txt') 'THIRD-PARTY-NOTICES.txt'

# Two different inputs, never one file under two names (a launcher given as -Leonida, say).
$sources = @($entries.Values | ForEach-Object { $_.ToLowerInvariant() })
if (($sources | Select-Object -Unique).Count -ne $sources.Count) { throw 'The same file was given for two entries' }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outDir = (Resolve-Path -LiteralPath $Out).Path
$zipPath = Join-Path $outDir $AssetName
$sumsPath = Join-Path $outDir $ChecksumsName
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
[System.IO.File]::WriteAllText($sumsPath, "$hash  $AssetName`n", (New-Object System.Text.UTF8Encoding($false)))

$mib = [math]::Round($zipItem.Length / 1MB, 1)
Write-Host ''
Write-Host "Entries : $($names.Count) ($(@($names | Where-Object { $_ -notlike 'shader-replace/*' }) -join ', '), and $(@($names | Where-Object { $_ -like 'shader-replace/*' }).Count) under shader-replace/)"
Write-Host "Zip     : $zipPath"
Write-Host "Size    : $($zipItem.Length) bytes ($mib MiB)"
Write-Host "SHA-256 : $hash"
Write-Host "Sums    : $sumsPath"
Write-Host ''
Write-Host "Next: tag v$Version on Mandy's GitHub and attach both files to its release: $AssetName and $ChecksumsName. The launcher reads versions and checksums there only."
