# Mandy (launcher)

The desktop launcher, Tauri 2 + Svelte. `pnpm check`, `pnpm lint`, `pnpm test` and `pnpm build` for the front end,
`cargo test --offline` in `src-tauri`, and `pnpm tauri build` for `Mandy.exe`. On a Mac: [docs/macos.md](../docs/macos.md), on Linux:
[README-LINUX.md](README-LINUX.md).

## Benchmark

The Benchmark page uses [VIrage v1.1.2](https://github.com/VIrage-bench/VIrage/releases/tag/v1.1.2).
The launcher downloads and checks the published Windows package on the first benchmark. The package includes its
licenses and requires no separate Python install. Prepare the shaders before measuring. VIrage starts in a run-specific
data directory with a copy of the picture settings. Each warm-up or measured run starts its own process.

The history lives under `benchmarks` in the launcher’s configuration folder. Each entry contains Mandy's
`mandy.json` and VIrage's run directory. The launcher shows the overall FPS and frame-time percentiles, the per-pass
results and the adapter reported by the runtime. Only completed, measured runs on the same track revision can be
selected together in the comparison. VIrage captures presentation intervals, so the launcher turns off frame
generation during benchmarks. The history and notes are stored locally.

On a Mac the page flies PortWatch's track alone: VIrage's library is loaded into the game under Wine. VIrage's own
runner, which flies the other tracks and compares settings, needs Windows.

## What the launcher says by itself

- **The news of a version.** One file, `src/lib/news/releases/<version>.json`: a title, a line under it and up to seven
  lines, in the launcher's six languages. That is all there is to do: the launcher of that version shows them once after
  an update (never after a first install), and _What's new_ in the top bar opens them again. `news.test.ts` refuses a
  file that lacks a language or whose text does not fit. An item with `"needs": "liveCount"` shows only in a launcher
  that counts its games. `"draft": true` marks a text that still has to be read over: take it out once it was.
- **A message to every player**, without a release: [docs/launcher-message.md](../docs/launcher-message.md).
- **How many people play.** While a game runs the launcher tells the team's relay its version, every hour, and when it ends, unless
  the player turned _Count me as a player_ off (SETTINGS › Launcher, or the button of the notice that says so once). PLAY
  asks the same relay how many are in game now, every five minutes at most while it is in view, and shows it under the
  headline; without that switch nothing is asked or shown. A player who turns it off is told of once: that somebody
  refused, and nothing else, so that the team knows how many do; then nothing more, but once that somebody is back if
  they turn it on again. The notice and the switch's hint say so before, in every language: **a change of what is sent
  changes them too**. Who refused in a launcher up to 2.2.1, whose texts did not say it, is not told of.
  `src-tauri/src/live_count.rs` has what is sent,
  [tools/live-count](../tools/live-count/README.md) the relay. A launcher that runs from where cargo built it, the
  preview (`pnpm dev:mock`) and the tests send nothing.

## Bug reports

After a crash, _Send the report_ in its notice, or _Report a bug_ on PC SETUP: a window with two optional fields, the text
that would leave, and _Send_. Nothing leaves without that press. `src-tauri/src/report.rs` makes it: the version, which bug
it is (a module and an offset, or a panic without what changes from one PC to the next), the PC, and the last game's log
within the relay's limits: its beginning (settings, card, memory) and its end, without the middle, a line said over and over
being said once and counted (`report_log.rs`). Behind it stand the lines on slowness of VISE's and ViceHook's own logs,
twenty at the most: those in the exact forms these two write, and nothing else of them, for anybody's words may be in there
(`slow_mods.rs`). `src-tauri/src/scrub.rs` first takes out what names the player and what belongs to the game; each rule has
a test there, and **a new line of the game's log that names a player, a folder or an address needs one**. To read what a log
becomes, from `src-tauri`:

```powershell
$env:MANDY_LOG = 'C:\path\launcher.log'; $env:MANDY_LOG_OUT = 'C:\path\report.txt'
cargo test --offline report_of_a_log -- --ignored
```

A launcher that is not a released one makes the report and shows it, but sends nothing.

## Releases

**No address of Mandy is in this source.** The launcher knows its places from two things only: a file given when it is built,
which `MANDY_BOOK_PLACES` names and which is not in the repository, and the address book it reads there.
[docs/where-is-mandy.md](../docs/where-is-mandy.md) has both, and how a version is decided on: by the book, and by the places
of releases (a forge and a GitHub repository, at most one of each) when no book is agreed on or one was forgotten. In short:

- **Built with a key** (`key` in that list, every release from now on), the launcher goes by a book signed with it and by
  nothing else: no place, nor all of them together, can offer a version. Without a key:
- A book that two voices agree on decides: its version, its SHA-256, its hosts.
- Without one, a version is offered when **every place of releases that answers has it with the same SHA-256** for
  `mandy-win64.zip`. On one alone it waits for the other; with another SHA-256 on each it is refused, with an error. One that
  cannot be reached, refuses requests for now (GitHub's API answers 60 an hour per address) or no longer has the repository
  is not waited for.
- Never an older version, and wherever the zip comes from, it is kept only with the SHA-256 decided on.

Built without that file (from the public source alone), the launcher works, says in its settings that it does not look for
updates, and asks nothing of anybody.

A player can also give the launcher a zip (dropped on its window, or SETTINGS › Launcher › Updates). It goes in as an update
does, after the launcher has said whether it is the official file, that it cannot tell, or that the version is an older one.

`launcher.log` says what each place answered and which way was taken (`[updater] The address book decides: v2.2.1`). To take
a release back, publish a later book with the version before. The forge must serve the files itself: a redirect of its own is
not followed.

Two places of releases protect from somebody who takes over one only as long as that one gives no way to publish on the
other: nothing on the forge's server may be able to make a GitHub release, not even through a GitHub workflow that the
mirror's key could push.

An update, and an install over an older one, goes in whole or not at all (`src-tauri/src/replace.rs`): every file is
written beside its place first, then all take their names, and `mandy-update.json` tells the next start what to end or
undo after a power cut. The launcher's own exe is replaced in one step, so that there is always one to start. The
launchers up to 2.1.4 replace the files one by one, the launcher last: cut, they offer the same update again, which mends
the folder.

**No update deletes a file.** One that a version no longer has stays in the players' folders for good: what reads a
folder (`shader-replace\`, say) must not take a file it does not know.

`scripts/make-release.ps1` makes the two files:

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
- Then tag the version (`v2.0.0`, three numbers) and attach the same two files to its release on the forge and on
  GitHub, neither being a draft or a pre-release, **then publish the book** (docs/where-is-mandy.md). The launchers up to
  2.1.4 know GitHub alone.
- `cargo test --offline --features real-places both_hosts_agree -- --ignored --nocapture` (in `src-tauri`, with
  `MANDY_BOOK_PLACES` set) says what the places of releases have. The other tests go nowhere: their places are made up.
