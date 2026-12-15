<h1 align="center">
  <br>
  <a>
  <img src="launcher/src/assets/logo/mandy-logo-full.svg" alt="Mandy" width="200">
</a>

  <br>
  <b>Mandy</b>
  <br>
</h1>

<h4 align="center">Grand Theft Auto VI (Xbox Series) running on Windows, from your own copy.
</h4>

<p align="center">
  <a href="#where-it-stands">Status</a> |
  <a href="#playing-it">Playing it</a> |
  <a href="#installing-with-the-mandy-launcher">Installing</a> |
  <a href="#in-the-game">In the game</a> |
  <a href="#without-the-launcher">Without the launcher</a> |
  <a href="#known-problems">Known problems</a> |
  <a href="#how-it-fits-together">How it fits together</a> |
  <a href="#want-to-help">Want to help?</a> |
  <a href="#credits">Credits</a> |
  <a href="#license">License</a> |
  <a href="https://discord.gg/GrandTheftPC">Discord</a> |
  <a href="https://t.me/mandyport">Telegram</a>
</p>

**Mandy** runs the Xbox Series build of Grand Theft Auto VI natively on Windows, on Direct3D 12, from a copy the
player supplies. The console's processor is x86-64 like a PC's, so the game's own code is loaded and run as it is;
the console's system software is reimplemented, and its graphics programs are translated for the PC's graphics card.
`leonida.exe` is that compatibility layer; the **Mandy launcher** (`mandy-launcher.exe` in the release archive) installs, configures, updates and
starts it.

This page describes **Mandy 2** (version 2.0.0 and later): the new launcher and the runtime it ships with.

> [!IMPORTANT]
> **This repository contains no game files, code or assets**, no keys and no executable of the game, and it does not
> explain how to get them. You need your own copy, with its files already readable on disk. Nothing here decrypts or
> works around any protection, and nothing connects to Xbox or Rockstar services. Everything Mandy creates from the
> game (translated shaders, compiled pipelines, caches and your saves) comes from your copy and stays on your PC:
> never share those files. Mandy is not affiliated with or endorsed by the game's publisher or by Microsoft.

Discord: https://discord.gg/GrandTheftPC · Telegram: https://t.me/mandyport

## Where it stands

**Playable in the open world, below the goal of a steady 30 frames a second.** Version 2.0.0, as the project's
testers found it on 2026-12-13.

| | |
|---|---|
| First start | the shader preparation with an empty cache, measured on 2026-12-13: about 22 minutes on an RTX 3090 with an i9-13900K, about 92 minutes on an RTX 4060 with a 6-core Ryzen 5 3600 ([details](docs/pipeline-recipes.md)). Later starts take seconds |
| What works | loading a save into the open world; walking and driving; keyboard and mouse, Xbox and PlayStation pads, each with its own button prompts ([controls](docs/controls-and-input.md)) |
| Players' reports | RTX 4060 Laptop: about 20 to 29 frames a second (a player's first report of 2.0.2, 2026-12-14; settings not stated) |
| Goal | a steady 30 rendered frames a second. **Not reached yet**: the frame rate is what most of the work goes into |

## Playing it

### Before you start

By following these steps you agree to use only a copy of the game that you obtained lawfully, and you confirm that
you own or are otherwise authorised to use the copy you point Mandy at. The project does not help you obtain it and
does not support unlawfully obtained copies. If that is not the case, do not continue.

Do not ask for, link to or distribute repackaged builds that bundle proprietary code, assets, keys or cracks: such a
package is not this project, and problems it causes are out of scope. If you share a build, share this repository's
source and let each player supply their own copy.

### What you need

- **Your own copy** of the Xbox Series package, **version 1.0.2.1**, with its files readable on disk: the folder that
  holds `game_scarlett_master.exe`. The launcher can check every file of it against the package's sizes and SHA-256
  (PC Setup, *Game files*).
- **Windows 10 or 11, 64-bit.** The launcher installs Microsoft's Direct3D 12 Agility SDK runtime beside
  `leonida.exe` by itself.
- **A graphics card with hardware ray tracing: DirectX Raytracing (DXR) tier 1.1**, shader model 6.6 and mesh
  shaders. A card with no DXR at all stops at start with exit code 78; a DXR 1.0 card (GTX 16 series) is not
  supported either ([docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md)). Mandy is tuned and
  tested on **NVIDIA GeForce RTX** cards; the launcher's PC Setup page warns on other cards.
- **Video memory** decides the console profile the launcher recommends (`launcher/src-tauri/src/pcsetup.rs`):

  | Video memory | Recommended |
  |---|---|
  | under 7 GB | Series S profile, textures two levels down |
  | 7 to 10 GB | Series S profile |
  | 11 GB and more | Series X profile |

  On its very first start the launcher picks the profile from this table (Series S when the video memory cannot be
  read). After that the choice is yours: PC Setup offers the recommendation with an *Apply* button and never changes
  a saved setting by itself.

- **16 GB of RAM or more, and a Windows page file.** The game commits far more memory than most PCs have; with the
  page file turned off it crashes. The PC Setup page checks both.
- **Disk space** for the shader cache and the compiled pipelines, which the first start writes.

### Installing with the Mandy launcher

The [releases page](https://clearfieldswimming.com/leonida/mandy/releases/latest) offers two ways to the same
install. The release lists the SHA-256 of its files (`SHA256SUMS.txt`): in PowerShell, for example,
`Get-FileHash .\mandy-win64.zip -Algorithm SHA256`. The launcher is not signed: if Windows SmartScreen stops it,
choose **More info**, then **Run anyway**.

- **`Mandy.exe` alone.** Download it and run it. It is the launcher by itself: on its first start it offers to
  install Mandy into `C:\Mandy` (or a `Mandy` folder where you choose, on another drive for example), then downloads the release's
  `mandy-win64.zip`, checks it against the release's SHA-256, extracts it there and starts again from there.
- **Or `mandy-win64.zip`.** Download it and **extract the whole archive** into a folder of its own (not into the
  game's folder): `mandy-launcher.exe`, `leonida.exe`, the `shader-replace` folder and the other files must stay
  together. Then run **`mandy-launcher.exe`**. On its first start it offers to install itself, with those files,
  into `C:\Mandy` (or a `Mandy` folder where you choose) and starts again from there. Your saves and the shader
  cache stay in the launcher's own folder under `AppData`, not in the install folder. Started from
  inside the zip without extracting it, it asks you to extract the whole archive first.

Either way you end with the same install, and what follows is the same.

On its first start the launcher:

- **finds the game folder by itself**: it looks for `game_scarlett_master.exe` in your Documents, Desktop, Downloads
  and Games folders and in the Games, XboxGames and Program Files folders and the root of every drive, a few levels
  down. If it does not find it, choose the folder yourself;
- **offers to create shortcuts**: `Mandy.lnk` on the Desktop and in the Start menu (also in *Settings*, *Game &
  Paths*);
- **prepares the shaders before the first game**. This step is required: `leonida.exe` translates the game's shaders
  and compiles every pipeline of the list shipped with it (`pipeline-recipes.bin`) before the game starts, with a
  progress bar under PLAY. Measured on this version with an empty cache: about 22 minutes on an RTX 3090 with an
  i9-13900K, about 92 minutes on an RTX 4060 with a 6-core Ryzen 5 3600. The time depends mostly on the processor: let it finish, it
  is not stuck. It is
  done once, and again after a graphics driver update (compiled pipelines are kept per driver) or a Mandy update
  that changes the shaders; later starts take seconds. What the game meets while playing that the list did not hold
  is made at the next start. How the list works: [docs/pipeline-recipes.md](docs/pipeline-recipes.md);

and then **keeps itself up to date**: at each start it asks the releases page for a newer version and offers it; one
click downloads `mandy-win64.zip`, checks it against the release's SHA-256 and installs it, `leonida.exe` and the
launcher together. Your saves, settings and caches are kept. Releases come from
[clearfieldswimming.com/leonida/mandy](https://clearfieldswimming.com/leonida/mandy) only.

### The launcher

Five pages, in the order of the top bar:

- **Play.** PLAY starts the game, after the shader preparation when one is due. The page shows that preparation's
  progress and a quick choice of the main settings. The settings recommended for this PC are in *PC Setup* and
  in *Settings › Upscaling* (applied only when you click *Apply*).
- **PC Setup.** Checks this PC and says what to change: the graphics card and its driver, the preset recommended for
  its video memory (the table above), NVIDIA's shader heap for `leonida.exe` (at the driver's default 512 MiB the
  game fills it and the card is reset, `0x887A0005`; raising it needs an administrator prompt), the card Windows
  gives `leonida.exe` on a PC with two, hardware-accelerated GPU scheduling, the page file, free memory and disk,
  overlays and controller tools that get in the way, and the game's files. A fix is applied when you click it (or
  *Fix all*); nothing is changed without that click. The page also shows the state of the shaders (*Compile now*),
  installs the runtime files the chosen settings need, copies your story saves over from another Mandy install on
  this PC (your current saves are backed up first, never deleted), and exports the logs for a bug report.
- **Settings.** The game's options and the launcher's own:
  - **Upscaling:** DLSS (NVIDIA RTX), FSR (every card) or DittoSR, its quality mode and sharpening, and for DLSS
    its model preset;
  - **Frame generation:** off or 2x to 6x, with DLSS, FSR, MVFG, DittoSR or XeFG making the frames (XeFG 2x only
    off Intel Arc cards), MFG Unlocker for DLSS frame generation on RTX 20 and 30 cards, and NVIDIA Reflex;
  - **DLSS 5 (Neural Rendering)**, GeForce RTX 50 only, **off by default**: it needs NVIDIA's `nvngx_dlssnr.dll`,
    which the launcher downloads only when you click *Download*, from NVIDIA's RTX Remix 1.6.1 release (557 MB
    downloaded, 254 MB kept), and checks by size, SHA-256 and NVIDIA's signature. It has not been tested with frame
    generation yet;
  - graphics, display and ray tracing options, the language (English, French, Spanish, Portuguese, German), the
    folders (game, `leonida.exe`, data, cache), *Skip intro movies*, the look of the launcher, and *Clear
    shader cache*.

  The NVIDIA, AMD and Intel files these options need (DLSS, FidelityFX, XeSS, Streamline...) are not in the
  repository: the launcher downloads each from its publisher's own release when it is needed, and checks every file
  against a SHA-256 pinned in the launcher before it is kept.
- **Mods.** A catalogue of third-party mods kept by the project: install, update and remove each with a click. Every
  file comes from the mod's official release and is checked against the SHA-256 in Mandy's list before anything is
  written; a mod whose files have not been checked yet shows as *coming soon*. *Remove* deletes only the files the
  launcher wrote. Mods are other people's programs and run inside the game with your rights: install only those you
  trust. `leonida.exe` loads every `.dll` and `.asi` of its mods folder at start (`LEONIDA_NO_MODS=1` turns that
  off); Lua mods are described in [docs/lua-modding.md](docs/lua-modding.md).
- **Console.** The output of the game and of the shader preparation as it comes, filtered by errors, game or
  shaders, and copied in one click for a bug report.

### In the game

- **F1** (or on a pad View + Menu, or LB + RB + View; on a PlayStation pad Create + Options, or L1 + R1 + Create, Create
  being Share on a DualShock 4): the settings menu, over the game. Its *Keys* tab lists every key, and a key is changed
  there.
- **F3**: the frame rate, then the full panel (frame times, memory, the upscaler and frame generation in use), then
  nothing.
- **F4** (or on a pad LB + RB held, then Menu held about 0.4 s; L1 + R1, then Options held on a PlayStation pad):
  the trainer menu, single player only ([docs/mod-menu.md](docs/mod-menu.md)). A short press of Menu stays the
  game's pause. It is off by default: turn on *Trainer menu (F4)* in F1 (*HUD and stats*) or in the launcher
  (*Game & Paths*).
- **Alt+Enter**: borderless window on or off.

None of these pad combinations uses RB with the d-pad: players reported that the game switches the character with it.

The title first shows its idle screen, which can look like a plain grey screen: press **Enter** (keyboard) or
**Start** / **A** (pad) to go on. Keyboard, mouse and pads: [docs/controls-and-input.md](docs/controls-and-input.md).

When something goes wrong: [docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md) (exit codes
and what to do), [docs/faq.md](docs/faq.md), and PC Setup's *Export logs* for a bug report. Check the zip before
sharing it: it must not hold game files.

### Coming from the earlier launcher

Version 2 has a new launcher. **Install it once**, as above: the earlier launcher does not update to version 2, and
it is not updated any more. Then:

- your story saves: on the new launcher's PC Setup page, *Saves from another install?* finds Mandy's saves on this
  PC (or pick the earlier install's folder) and copies them over, your current ones backed up first;
- expect the shader preparation on the first start of version 2, as on any new install;
- remove the earlier launcher from Windows' installed apps when you no longer need it.

### Without the launcher

`leonida.exe` runs without the launcher. Without it you choose the folders yourself, nothing updates itself, and the
NVIDIA, AMD and Intel files the launcher downloads (DLSS, FidelityFX, XeSS...) are not there unless you put them in
place yourself ([docs/environment-variables.md](docs/environment-variables.md) names the folders, for example
`LEONIDA_DLSS_PATH`).

#### Already built: the release archive

1. Download **`mandy-win64.zip`** from the
   [releases page](https://clearfieldswimming.com/leonida/mandy/releases/latest) and extract it into a folder of its
   own. Besides the launcher it holds `leonida.exe`, `pipeline-recipes.bin` (the shipped pipeline list), the
   `shader-replace` folder and Microsoft's Visual C++ runtime DLLs (`vcruntime140.dll`, `vcruntime140_1.dll`,
   `msvcp140.dll`), which must stay beside `leonida.exe`. Without the launcher you can ignore `mandy-launcher.exe`.
2. Prepare the shaders, once (this is the step the launcher runs before the first game; see above for its length):

   ```powershell
   .\leonida.exe first-start "D:\path\to\your\game\game_scarlett_master.exe"
   ```

   It translates the game's shaders and compiles every pipeline of `pipeline-recipes.bin`. If you skip it, `run`
   does it by itself before the title whenever it is due.
3. Start the game:

   ```powershell
   .\leonida.exe run "D:\path\to\your\game\game_scarlett_master.exe" --execute --console series-x
   ```

   `--console series-s` picks the lighter profile (the table under [What you need](#what-you-need)); `--` ends
   `leonida.exe`'s options and passes what follows to the game, for example `-- -skipToIIS` to skip the intro
   movies as the launcher's option does. Caches and saves go to `%LOCALAPPDATA%\leonida\cache` and
   `%LOCALAPPDATA%\leonida\data` unless `LEONIDA_CACHE_DIR` and `LEONIDA_DATA_DIR` say otherwise; `leonida.exe
   config` shows the folders in use. Every subcommand and switch: [docs/environment-variables.md](docs/environment-variables.md).

#### From source

Take the **Source code** archive (zip or tar.gz) the releases page attaches to each release, or clone the repository.
Those archives hold the repository's files only; the repository has no Git submodules, so nothing else needs
fetching. With the toolchain of [`rust-toolchain.toml`](rust-toolchain.toml) (rustup installs it by itself) and
Visual Studio 2022 Build Tools with *Desktop development with C++*, from the repository root:

```powershell
git clone https://clearfieldswimming.com/leonida/mandy.git
cd mandy
cargo build --release --locked -p leonida          # target\release\leonida.exe
```

The build also compiles the replacement shaders of [`shaders/replace`](shaders/replace) into
`target\shader-replace`, where `leonida.exe` finds them when it is run from the repository root, and the first start
finds `pipeline-recipes.bin` at the root of the source tree it was built from. Then run `first-start` and `run` as
above with `target\release\leonida.exe`. `cargo build --profile diag -p leonida --features diagnostics` builds the
diagnostics variant (debug-level logs, frame capture).

The launcher is a Tauri 2 app in [`launcher/`](launcher/) (Svelte front end, Rust back end in `launcher/src-tauri`,
its own Cargo project), built with Node.js and pnpm:

```powershell
cd launcher
pnpm install --frozen-lockfile
pnpm tauri build                                   # launcher\src-tauri\target\release\Mandy.exe
```

`pnpm dev:mock` runs its front end in a browser with a mock back end. The folders and the first start are described
in [docs/setup-and-quickstart.md](docs/setup-and-quickstart.md), how the pieces fit together in
[docs/architecture.md](docs/architecture.md), and the index of the documentation is [docs/README.md](docs/README.md).

## Known problems

- **The frame rate** is below the goal of a steady 30 frames a second ([above](#where-it-stands)).
- **The first start is long**, and it comes back after a graphics driver update or a Mandy update that changes the
  shaders. A pipeline the shipped list does not hold is made in the game the first time it is met, which can stutter
  once; it is made before the game at the next start
  ([troubleshooting](docs/troubleshooting-and-crashes.md), [pipeline list](docs/pipeline-recipes.md)).
- **Button prompts are chosen once, at start**: a pad connected after that can leave keyboard prompts on screen.
  `LEONIDA_PROMPTS` forces a style ([controls](docs/controls-and-input.md)).
- **NVIDIA cards are reset (`0x887A0005`) when the driver's shader heap for `leonida.exe` is left at its default**
  512 MiB: PC Setup raises it when you click its fix (an administrator prompt) ([troubleshooting](docs/troubleshooting-and-crashes.md)).
- **Cards under 10 GB**: green or red fringes along water edges, or coloured blocks in Focus on the Series S profile,
  can come from the memory shared between the title's render targets there; `LEONIDA_ALIAS_SHARE=0` turns that
  sharing off, at the cost of video memory ([troubleshooting](docs/troubleshooting-and-crashes.md)).
- **DLSS 5 (Neural Rendering)** has not been tested with frame generation. Turning it on in the middle of a game
  freezes the picture once, for 0.15 to 1.9 s (measured on an RTX 5090).
- **Cards other than NVIDIA GeForce RTX** are not what Mandy is tuned and tested on; the launcher's PC Setup page
  warns on them.

## How it fits together

| Piece | What it does | Where |
|---|---|---|
| Mandy launcher | installs, sets up, updates and starts the game: the Play, PC Setup, Settings, Mods and Console pages (Tauri 2, Svelte front end, Rust back end) | [`launcher/`](launcher/) |
| `leonida.exe` | the command-line front end: `first-start`, `run`, `warm`, `config`, `nv-profile`, `zip-logs` and the others | [`apps/leonida`](apps/leonida) |
| Loader | maps the game's executable, runs its code natively and emulates the console processor's instructions a PC may lack | [`crates/leonida-loader`](crates/leonida-loader) |
| Shader translator | turns the game's Xbox Series shader containers into DXIL for the PC's graphics card | [`crates/leonida-shader`](crates/leonida-shader) |
| Direct3D 12 renderer | the console's graphics objects, command lists and GPU memory on Direct3D 12; pipelines and their cache, upscalers and frame generation, the overlays | [`crates/leonida-gpu`](crates/leonida-gpu) |
| System layer | the console's system software reimplemented, the F1 settings menu and its files | [`crates/leonida-hle`](crates/leonida-hle) |

[docs/architecture.md](docs/architecture.md) describes each piece and how they talk to each other.

## Want to help?

The biggest open piece is **the frame rate**: a steady 30 frames a second is the goal ([above](#where-it-stands)),
then the [known problems](#known-problems).

Read [CONTRIBUTING.md](CONTRIBUTING.md) first (the rules, the claim before a pull request, the tests to run), and
[AGENTS.md](AGENTS.md) before letting a coding agent work on the repository. Never attach game files, extracted
assets, generated shaders, or logs and screenshots that quote them to issues or pull requests.

## The people behind Mandy

Mandy 2 was made by a small team, on their own PCs and in their own time:

- **OreoFR**: maintainer, the releases, the launcher and the Direct3D 12 work.
- **MoonEyes**: maintainer, the translator and the runtime, and the reviews that keep both honest.
- **Enlighted** (underlight3d): tests and measurements on RTX 3090 and RTX 5070 Ti, first starts and pipeline lists.
- **Tweek**: reviews, the release checks, tests on RTX 5090 and launcher work.
- **TheGeogeo**: Direct3D 12 performance work.
- **Vayko**: reviews.

Thank you as well to everyone who contributed to Leonida and to Mandy 1, whose work this version stands on, to the
players who tested it and sent us their reports, and to the projects listed below.

## Credits

- **[larpcity/larp](https://github.com/larpcity/larp)** (formerly `gamingwithhomie/larp`, GPL-3.0-or-later), by
  gamingwithhomie and the people its own credits name, itself based on CNF's original source (commit
  `1c2a608`) and on [VIctory](https://github.com/Marvisak/VIctory): the whole layer of this branch comes from
  its `v1.3.0` release (`f2d29fe`), renamed. Used with its maintainer's written agreement.
  Its `a23390a7` (its #3635, work of byburak3525) is the source of the large detiles split into bands of macro-tile
  rows on up to four threads, with one budget of three helper threads for the whole process (`Bands`, `Helpers`,
  `LEONIDA_DETILE_THREADS`, on by default, `crates/leonida-formats/src/texture.rs`), and of its 16 MiB threshold. Written here: the
  switches (with `LEONIDA_DETILE_MIN_MB`) and the tests against the one-thread bytes. Its `fad4e5d2` (its #6555, work of vanya890
  and ows) is the source of the unsent mip levels read from upload memory with aligned streaming loads
  (`tight_upload`, `LEONIDA_MIPS_STREAM_READ`, on by default, `crates/leonida-gpu/src/mips.rs`). Written here: the
  SSE4.1 path, the unaligned row ends, the switch and the tests against the plain copy.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: the desktop launcher in
  `launcher/` comes from its `v0.4.13` launcher, renamed and put in Mandy's look. Its fonts (Archivo) are under
  the SIL Open Font License, kept beside them (`launcher/src/assets/fonts/OFL.txt`). The launcher's monospace font,
  JetBrains Mono, is under the same license (`launcher/src/assets/fonts/OFL-JetBrainsMono.txt`). Its `v0.6.1`
  (`a3afc7a`, itself adapting work by iPixzl, `ba78cbc` and `a0267cf`) is the source of four switches, adapted:
  the narrowed heap search and the allocation-info cache of the placed textures' allocator
  (`LEONIDA_TEXHEAP_NARROW_SEARCH`, `LEONIDA_TEXHEAP_INFO_CACHE`), the asynchronous residency of read-only textures
  (`LEONIDA_ASYNC_RESIDENT`, `crates/leonida-gpu/src/pagein.rs`) and the kept mip read buffers with their storage
  queue change (`LEONIDA_MIPS_READ_POOL`); the first three are on by default since 2.0.3, the last is off. Its `v0.6.2` (`bc10254`, GPL-3.0-or-later, itself adapting work by
  s3lverd and qwe4559999) is the source of three more, on by default since 2.0.3: the longer logs of ended views and copy
  changes (`LEONIDA_STREAM_HISTORY`), the small host copies placed in shared heaps (`LEONIDA_SHADOW_SLABS`,
  `crates/leonida-gpu/src/ownedslab.rs`) and the descriptor readers' 4,096 stripes with parking
  (`LEONIDA_DESCRIPTOR_READ_PARK`). Taken nearly as written there: the logs' index window (`history_window`), the
  bounded look back of one view (`met_in_long`, its `met_in`), the stripe constants and hashing, the last writer's
  wake (`Writing::drop`), `wait_for_writer` and most of these switches' tests. Written here: the switch gate of
  each, the three sets of shared heaps (one per kind of copy, with their bounds and residency priority), the
  ranges of copies let go placed again (`LEONIDA_SHADOW_SLAB_REUSE`, on by default since 2.0.3) and the
  CPU-time line (`crates/leonida-gpu/src/stallcost.rs`). Its `v0.2.1` (`6ac2444`, GPL-3.0-or-later) is the
  source of the asynchronous geometry pipelines in play (`is_depth_tested_geometry`, `is_async_geometry`): a
  draw of depth-tested geometry into colour targets whose pipeline is not made yet is dropped until a worker
  has made it, not waited for (shadow, full-screen and compute passes still wait; `LEONIDA_WAIT_PIPELINES=1`
  waits for all), and of the queueing of the title's creations (`created`, here in play only,
  `LEONIDA_PIPELINE_QUEUE_IN_PLAY`). Written here: the colour write mask, the render-size test, the in-play
  test by the game's tick and the counts of objects drawn late. Its `a89d025` (GPL-3.0-or-later) is the source of the
  in-play cap on the pipeline workers, a sixth of the logical processors from 1 to 3
  (`in_world_worker_cap`, `Work::for_worker`, `LEONIDA_IN_GAME_PIPELINE_WORKERS`; here the cap holds only for
  the pipelines no draw asks for), and its `aa9281b` (GPL-3.0-or-later) of the workers' priority, normal while the game
  loads and below normal in play, and of their placement on a hybrid processor's efficiency cores in play
  (`sync_worker_priority`, `spare_cores`, `LEONIDA_PIPELINE_ECORES`) (`crates/leonida-gpu/src/pipeline/make.rs`,
  `crates/leonida-hle/src/modules/placement.rs`). Its `3fa131b` (v0.6.0) and `0585b40` (v0.7.1), GPL-3.0-or-later, are
  the source of the elastic streamed pool budget of small cards (`LEONIDA_STREAM_BUDGET_ELASTIC`, on by default since
  2.0.3, `crates/leonida-gpu/src/pager.rs`): the 32 MB step a frame while loads are refused and the card has room,
  the 300 calm frames before a step down, the floor at the pool's use, the textures' heaps' room and the check again
  under the title's lock. Written here: the bounds (the automatic third up to the title's own budget), the step down
  while the card is past its target, the switch and the log line.
  Its `0585b40` (v0.7.1, GPL-3.0-or-later) is also the source of stability fixes, on by default since 2.0.5, their
  switches (`crates/leonida-gpu/src/perf_flags.rs`) and log lines written here:
  the ray tracing build's bytes checked again against its range when recorded, in a committed block too
  (`build_write_size`, `LEONIDA_RT_WRITE_RECHECK`, `crates/leonida-gpu/src/rt.rs`).
  The heap of placed buffers tried again a second after a refusal for want of memory, and the heaps' names with a
  number of their own for DRED (`Growth`, `heap_name`, `LEONIDA_HEAP_RETRY`, `crates/leonida-gpu/src/heaps.rs`).
  An incomplete change of mip levels never replacing a complete texture, only that rule of its change of `complete`
  (`keeps_shown`, `LEONIDA_MIPS_KEEP_COMPLETE`, `crates/leonida-gpu/src/mips.rs`).
  The submission passing its turn to trim the kept mip textures while their lock is held, after its #947
  (`trim_store_for_submission`, `LEONIDA_MIPS_TRIM_TRY`, `crates/leonida-gpu/src/mips.rs`).
  Its `f66e98a` (v0.6.0), `ad61e45` (v0.7.0) and
  `0585b40` (v0.7.1), GPL-3.0-or-later, are the source of the alias pool's formats kept apart (on by default since
  2.0.5, `crates/leonida-gpu/src/poolheap.rs`): the shoreline's RGBA32F and R11G11B10 pair kept apart where it
  overlaps in part (rison1337, its #443), the HDR textures of different formats kept apart in tiles (adwen-007, its
  #729), and the formats kept on their own (`LEONIDA_ALIAS_OWN`, off by default here) with the layout made again
  without them where that leaves no heap or no room (its `AliasPolicy`, after clancy-larp `adae0edb`). Written here:
  the rules over our page spans and `shares`, the room check on what the list costs, the log line with each rule's
  heap, and the tests.
  Its `v0.7.2` (GPL-3.0-or-later, itself adapting work by borxR, JamesCicada, hodenbaer and HailLucifer666) is the
  source of four memory changes, written here in our own code: a streamed block given back takes off the counts what it
  was charged and the title's count never wraps below zero (`LEONIDA_PAGER_CHARGED`, on,
  `crates/leonida-gpu/src/pager.rs`); the placed buffers' empty spare heaps given back under card or RAM pressure
  (`LEONIDA_HEAP_SPARE_TRIM`, off, `crates/leonida-gpu/src/heaps.rs`); the textures' compaction listing a sparse heap
  only where its own pool has room, and passing over a texture refused lately (`d3d12ma/shim.cpp`,
  `LEONIDA_TEX_COMPACT_SKIP_REFUSED`, with `LEONIDA_TEX_COMPACT`); and the NVIDIA driver's shader cache views taken out
  of the working set (`LEONIDA_DRIVER_CACHE_TRIM`, off, `crates/leonida-gpu/src/drivercache.rs`).
  Its `8ae22b0` (v0.7.3, GPL-3.0-or-later, its #416) is the source of the audio fixes for processors with two
  threads a core (`crates/leonida-hle/src/modules/audio.rs`): the context's fields merged by compare-exchange
  (`LEONIDA_XMA_ATOMIC_CONTEXT`), the XMA bytes being read registered each on its own, here only the frame being
  copied, against the coprocessor's notification words (`LEONIDA_AUDIO_NOTIFY_WAIT`; there such a word is refused,
  here it waits up to 1 ms and is written), the APU heap's blocks zeroed without its lock
  (`LEONIDA_APU_ALLOC_UNLOCKED`) and the output ring checked against its own allocation (`LEONIDA_XMA_RING_BOUNDS`,
  counted only by default here). Its `0585b40` (v0.7.1) is the source of the DSP input read whole when it overlaps
  its output (`LEONIDA_DSP_INPUT_COPY`, `crates/leonida-hle/src/modules/dsp.rs`). Written here: the wait, the frame's
  extent (`xma::frame_end`), the cap reservation of `LEONIDA_AUDIO_LOCK`, the switches, the counted log lines and the
  tests. All on by default since 2.0.5 except the ring's refusal.
  Its `0585b40` (v0.7.1, GPL-3.0-or-later) is the source of the guard and the bound a pass of the guarded texture
  heap compaction (`LEONIDA_TEX_COMPACT_GUARDED`, on by default since 2.0.5, `crates/leonida-gpu/src/mips.rs`): no pass under
  three heaps' worth of free space in the pools textures move in, a quarter free asked for until the card is past its
  target, at most 32 MB, 48 textures or 4 refusals a pass. Its v0.7.1 `mips/maintenance.rs` is the source of the
  compaction's three steps, for both switches: the textures chosen under the handles' lock (a group whose handles
  show it under different names left), their new places made out of it, and each move shown under the lock again
  only where its handles are as chosen, let go otherwise (`choose`, `place_moves`, `publish_ready`). Written here: the
  switch and its default, `LEONIDA_TEX_COMPACT=0` over it, the placing stopped once past 1 ms, the placements let go after 120 frames waiting, the size checked again once
  placed, the 5 s log line and the tests.
  Its `v0.7.2` (`60e4ffd`, GPL-3.0-or-later) is the source of the two banks of exchange dwords
  of a console wave64 program in two host waves of 32, taken in turn with one group barrier an exchange
  (`LEONIDA_PINGPONG_EXCHANGE`, on by default, `Module::ping_pong_exchanges` in
  `crates/leonida-shader/src/emit/bitcode.rs`). Written here: the second bank placed last within the host's 32 KiB,
  the bank of the lane read's exchange, no bank join past the last exchange, and the tests.
  Its `48588e4` and `1261f8f` (v0.7.1, GPL-3.0-or-later, work of VGLALALA) are the source of the
  breakable-glass prepass left out by default on RX 6000 (RDNA 2) cards, where AMD's driver faults on it and the
  precompile never ends, Navi 33's `0x73F0` kept on the list (`glass_known_good`, `LEONIDA_AMD_GLASS_PREPASS=1`
  puts it back, `crates/leonida-gpu/src/pipeline/make.rs`).
- **[GTA VI NativeDB from ScriptHook VI](https://github.com/modpapi/scripthook-vi)**
  ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), by modpapi: the vehicle names, models and keys of
  the F4 menu (`crates/leonida-menu/src/vehicles.rs`), from its `vehicles.tsv` for build 1.0.2.1, converted to a
  table; the weather names of the F4 menu come from its lists, and the natives it calls follow the forms its
  trainer uses.
- **[MrEikka/jaxe](https://github.com/MrEikka/jaxe)** (GPL-3.0), by MrEikka: the native Intel XeSS frame
  generation (XeFG with XeLL, `crates/leonida-gpu/src/xefg.rs`) is ported from its `crates/jaxe-gpu/src/xefg.rs`.
  Intel's XeSS SDK DLLs are not part of this repository: the launcher downloads them from Intel's release, under
  Intel's own licence.
- The third-party notices inside the files (forks, ports and authors they name) are kept, with that port's own
  name replaced by this one's throughout the code.
- Leonida (`ItsNotRexed/Leonida`, now private) by NotRexed and contributors: the original project, which this
  repository continues.
- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and its contributors, and the forks whose commits the
  code names where it takes them: [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA),
  [DexNom/VIctory](https://github.com/DexNom/VIctory),
  [Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD) and the cool_fox renderer.
- [Darner](https://git.gtahub.st/TrustNo1/Darner) by TrustNo1 (GPL-3.0-or-later): among others the `nv-profile`
  command (`crates/leonida-gpu/src/nvprofile.rs`) and the low-commit warning (`crates/leonida-gpu/src/low_commit.rs`);
  the files name the Darner commits they follow.
- [Mesa](https://gitlab.freedesktop.org/mesa/mesa) (MIT): AMD's address library as Mesa ships it, followed by the
  texture layouts (`crates/leonida-formats/src/texture.rs`), and the GFX10 opcode names
  (`crates/leonida-shader/src/gfx10/opcodes.rs`, generated from ACO's `aco_opcodes.py`).
- [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator) (MIT) by AMD, vendored
  in `crates/leonida-gpu/d3d12ma/` with its licence and notices.
- The files the launcher downloads when a setting needs them come from their publishers' own releases, under their
  own licences, and are not in this repository: Microsoft's Direct3D 12 Agility SDK, NVIDIA's DLSS, Streamline and
  `nvngx_dlssnr.dll` (from NVIDIA's RTX Remix release), AMD's FidelityFX, Intel's XeSS and SDL3. Two community tools
  come from their authors' own GitHub releases, not from NVIDIA: MFG Unlocker (`dashdogy/MFG-Unlocker`) and the DLSS
  INT8 accelerator (`sdli1995/dlssg_for_sm86`).

Grand Theft Auto and all related names are trademarks of their owners. This project is not affiliated with or
endorsed by them.

## License

GPL-3.0-or-later, as the source it is based on: see [LICENSE](LICENSE).
