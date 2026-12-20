# Mandy (launcher)

The desktop launcher, Tauri 2 + Svelte. `pnpm check`, `pnpm lint`, `pnpm test` and `pnpm build` for the front end,
`cargo test --offline` in `src-tauri`, and `pnpm tauri build` for `Mandy.exe`.

## Benchmark

The Benchmark page uses [VIrage v0.7.2](https://github.com/VIrage-bench/VIrage/releases/tag/v0.7.2).
The launcher downloads and checks the published Windows package on the first benchmark. The package includes its
licenses and requires no separate Python install. Prepare the shaders before measuring. VIrage starts in a run-specific
data directory with a copy of the picture settings. Each warm-up or measured run starts its own process.

The history lives under `benchmarks` in the launcher’s configuration folder. Each entry contains Mandy's
`mandy.json` and VIrage's run directory. The launcher shows the overall FPS and frame-time percentiles, the per-pass
results and the adapter reported by the runtime. Only completed, measured runs on the same track revision can be
selected together in the comparison. VIrage captures presentation intervals, so the launcher turns off frame
generation during benchmarks. The history and notes are stored locally.

## Releases

The updater (`src-tauri/src/updater.rs`) installs `mandy-win64.zip` from the latest release on Mandy's Forgejo, after
checking it against `SHA256SUMS.txt`. When the Forgejo cannot be reached (no connection, a timeout, an HTTP 5xx; not an
HTTP 404), the updater and the standalone install read the same release from GitHub instead (`MandyFR/mandy`, the
`GITHUB_REPO` constant), with the same checks, and the update card says so. Attach the same two files to the release of
the same tag on both. `scripts/make-release.ps1` makes them:

```powershell
powershell -ExecutionPolicy Bypass -File launcher\scripts\make-release.ps1 `
  -Launcher <Mandy.exe> -Leonida <leonida.exe> -Recipes <pipeline-recipes.bin> -ShaderReplace <repo>\target\shader-replace -Out <folder> [-Runtime <folder>]
```

- The zip holds only names the updater extracts, at its root: `mandy-launcher.exe` (the launcher, which the updater
  puts in place of the running one), `leonida.exe`, `pipeline-recipes.bin`, and with `-Runtime` (a folder holding them)
  `vcruntime140.dll`, `vcruntime140_1.dll` and `msvcp140.dll`, and under `shader-replace/` the compiled replacement
  shaders (`-ShaderReplace`, the build's `target\shader-replace` with its variant folders and its `shadow-atlas-layout`
  mark), which the game reads beside `leonida.exe`. Nothing else: no game data.
- The launcher never goes in as `mandy.exe`: the updater writes that as a plain file beside `leonida.exe`, and then
  deletes `leonida.exe`.
- `SHA256SUMS.txt` is one line, `<sha256>  mandy-win64.zip`. The script prints the zip's size and SHA-256.
- Before uploading, check the folder with the updater's own code:
  `$env:MANDY_RELEASE_DIR='<folder>'; cargo test --offline release_zip -- --ignored` (in `src-tauri`).
- Then tag the version (`v2.0.0`) and attach both files to its release, on the Forgejo and on GitHub.
