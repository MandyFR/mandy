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

## What the launcher says by itself

- **The news of a version.** One file, `src/lib/news/releases/<version>.json`: a title, a line under it and up to six
  lines, in the launcher's six languages. That is all there is to do: the launcher of that version shows them once after
  an update (never after a first install), and _What's new_ in the top bar opens them again. `news.test.ts` refuses a
  file that lacks a language or whose text does not fit. An item with `"needs": "liveCount"` shows only in a launcher
  that counts its games. `"draft": true` marks a text that still has to be read over: take it out once it was.
- **A message to every player**, without a release: [docs/launcher-message.md](../docs/launcher-message.md).
- **How many people play.** While a game runs the launcher tells the team's relay its version, every ten minutes, unless
  the player turned _Count my games_ off (SETTINGS › Launcher). `src-tauri/src/live_count.rs` has what is sent,
  [tools/live-count](../tools/live-count/README.md) the relay. A launcher that runs from where cargo built it, the
  preview (`pnpm dev:mock`) and the tests send nothing.

## Bug reports

After a crash, _Send the report_ in its notice, or _Report a bug_ on PC SETUP: a window with two optional fields, the
text that would leave, and _Send_. Nothing leaves without that press. `src-tauri/src/report.rs` makes it: the version,
which bug it is (a module and an offset, or a panic without what changes from one PC to the next), the PC, and the end
of the last game's log, within the relay's limits. `src-tauri/src/scrub.rs` first takes out what names the player and
what belongs to the game; each rule has a test there, and **a new line of the game's log that names a player, a folder
or an address needs one**. To read what a log becomes, from `src-tauri`:

```powershell
$env:MANDY_LOG = 'C:\path\launcher.log'; $env:MANDY_LOG_OUT = 'C:\path\report.txt'
cargo test --offline report_of_a_log -- --ignored
```

A launcher that is not a released one makes the report and shows it, but sends nothing.

## Releases

GitHub (`MandyFR/mandy`, the `GITHUB_REPO` constant of `src-tauri/src/updater.rs`) is the one source for versions and
checksums: the updater and the standalone install read the release's number, notes and `SHA256SUMS.txt` there and
nowhere else. When GitHub cannot be reached, or refuses requests for now (its API answers 60 an hour per address), there
is no update and the launcher says why. One launch asks it once. `mandy-win64.zip` comes from GitHub too; when GitHub
does not give it, the mirror's file of the same tag is tried, and kept only with the SHA-256 of GitHub's
`SHA256SUMS.txt`. A release exists for the players once it is on GitHub with both files.
`scripts/make-release.ps1` makes them:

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
- Then tag the version (`v2.0.0`) and attach both files to its release on GitHub. The mirror only needs the same
  `mandy-win64.zip` under the same tag.
