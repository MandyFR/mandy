<h1 align="center">
  <br>
  <a>
  <img src="launcher/src/assets/logo/mandy-logo-full.svg" alt="Mandy" width="200">
</a>

  <br>
  <b>Mandy</b>
  <br>
</h1>

<h4 align="center">An Xbox Series game running on Windows, from your own copy.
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
  <a href="https://discord.gg/GrandTheftPC">Discord</a>
</p>

> [!IMPORTANT]
> **Want to contribute? Only at [git.getmandy.ch/Mandy/Mandy](https://git.getmandy.ch/Mandy/Mandy).** Pull requests are
> taken there and nowhere else: the repositories on GitHub and git.gtahub.st are copies. You can sign in there with your
> GitHub account.

**Mandy** runs the Xbox Series build of one game natively on Windows, on Direct3D 12, from a copy the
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

Discord: https://discord.gg/GrandTheftPC

## Where it stands

**Playable in the open world, below the goal of a steady 30 frames a second.** Version 2.0.0, as the project's
testers found it on 2026-12-13.

| | |
|---|---|
| First start | the shader preparation with an empty cache can take about 30 minutes on a mid-range card. Measured on 2026-12-13: about 22 minutes on an RTX 3090 with an i9-13900K, about 92 minutes on an RTX 4060 with a 6-core Ryzen 5 3600 ([details](docs/pipeline-recipes.md)). Later starts take seconds |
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
- **A graphics card with hardware ray tracing: DirectX Raytracing (DXR) tier 1.1**, shader model 6.6 with
  barycentrics, and mesh shaders: an NVIDIA RTX 20, an AMD RX 6000, an Intel Arc B or a newer one. (An Arc A has no
  barycentrics.) A card or a driver without them stops at start with exit code 78 and a line that says which one is
  missing. A DXR 1.0 card (GTX 1660) starts too, without ray tracing and with an estimate of its light: few
  players have tried it
  ([docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md)). Mandy is tuned and tested on
  **NVIDIA GeForce RTX** cards; the launcher's PC Setup page warns on other cards.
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
- **Disk space** for the shader cache and the compiled pipelines, which the first start writes: about 5 GB on the
  drive of the shader cache. With less, the game says how much is missing and starts without them, with stutters.

### Installing with the Mandy launcher

The repository's releases page offers two ways to the same
install. The release lists the SHA-256 of its files (`SHA256SUMS.txt`): in PowerShell, for example,
`Get-FileHash .\mandy-win64.zip -Algorithm SHA256`. The launcher is not signed: if Windows SmartScreen stops it,
choose **More info**, then **Run anyway**.

- **`Mandy.exe` alone.** Download it and run it. It is the launcher by itself: on its first start it offers to
  install Mandy into `C:\Mandy` (or a `Mandy` folder where you choose, on another drive for example), then downloads the release's
  `mandy-win64.zip`, checks it against the release's SHA-256, extracts it there and starts again from there.
- **Or `mandy-win64.zip`.** Download it and **extract the whole archive** into a folder of its own (not into the
  game's folder): `mandy-launcher.exe`, `leonida.exe` and the other files must stay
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
  progress bar under PLAY. It can take about 30 minutes on a mid-range card. Measured with an empty cache: about 22 minutes on an RTX 3090 with an
  i9-13900K, about 92 minutes on an RTX 4060 with a 6-core Ryzen 5 3600. The time depends mostly on the processor: let it finish, it
  is not stuck. It is
  done once, and again after a graphics driver update (compiled pipelines are kept per driver) or a Mandy update
  that changes the shaders; later starts take seconds. What the game meets while playing that the list did not hold
  is made at the next start. How the list works: [docs/pipeline-recipes.md](docs/pipeline-recipes.md);

and then **keeps itself up to date**: at each start it looks for a newer version and offers it; one click downloads
`mandy-win64.zip`, checks it against the release's SHA-256 and installs it, `leonida.exe` and the launcher together.
Your saves, settings and caches are kept. Releases come from [git.getmandy.ch](https://git.getmandy.ch/Mandy/Mandy/releases)
first and from [github.com/MandyFR/mandy](https://github.com/MandyFR/mandy/releases) as the backup, and nowhere else. A
version is offered only when both have it with the same SHA-256; when one of them cannot be reached, the other is enough.

### The launcher

Six pages, in the order of the top bar:

- **Play.** PLAY starts the game, after the shader preparation when one is due. The page shows that preparation's
  progress and a quick choice of the main settings, with a button for those recommended for this PC (applied only when
  you click it); *Settings* says beside the rows what is advised.
- **Benchmark.** Drives the same course in the game and compares the frame rates and frame times of your runs
  ([launcher/README.md](launcher/README.md)).
- **PC Setup.** Checks this PC and says what to change: the graphics card and its driver, the preset recommended for
  its video memory (the table above), NVIDIA's shader heap for `leonida.exe` (at the driver's default 512 MiB the
  game fills it and the card is reset, `0x887A0005`; raising it needs an administrator prompt), the card Windows
  gives `leonida.exe` on a PC with two, hardware-accelerated GPU scheduling, the page file, free memory and disk,
  overlays and controller tools that get in the way, and the game's files. A fix is applied when you click it (or
  *Fix all*); nothing is changed without that click. The page also shows the state of the shaders (*Compile now*),
  installs the runtime files the chosen settings need, copies your story saves over from another Mandy install on
  this PC or from the copy the game makes before an online game (your current saves are backed up first, never
  deleted), and exports the logs for a bug report.
- **Settings.** The game's options and the launcher's own:
  - **Upscaling:** DLSS (NVIDIA RTX), FSR (every card) or DittoSR, its quality mode and sharpening, and for DLSS
    its model preset;
  - **Frame generation:** off or 2x to 6x, with DLSS, FSR, MVFG, DittoSR or XeFG making the frames (XeFG 2x only
    off Intel Arc cards), MFG Unlocker for DLSS frame generation on RTX 20 and 30 cards, and NVIDIA Reflex;
  - **DLSS 5 (Neural Rendering)**, GeForce RTX 50 only, **off by default**: it needs NVIDIA's `nvngx_dlssnr.dll`,
    which the launcher downloads only when you click *Download*, from NVIDIA's RTX Remix 1.6.1 release (188 MB
    downloaded, 254 MB kept), and checks by size, SHA-256 and NVIDIA's signature. It has not been tested with frame
    generation yet;
  - graphics, display and ray tracing options, the language (English, French, Spanish, Portuguese, German,
    Russian), the folders (game, `leonida.exe`, data, cache), *Skip the opening film*, the look of the launcher, and
    *Clear shader cache*.

  The NVIDIA, AMD and Intel files these options need (DLSS, FidelityFX, XeSS, Streamline...) are not in the
  repository: the launcher downloads each from its publisher's own release when it is needed, and checks every file
  against a SHA-256 pinned in the launcher before it is kept.
- **Mods.** A catalogue of third-party mods kept by the project: install, update and remove each with a click. Every
  file comes from the mod's official release and is checked against the SHA-256 in Mandy's list before anything is
  written; a mod whose files have not been checked yet is listed as *not installable yet*, with the reason, and one that
  nobody of the project has tried says so before it is installed. *Remove* deletes only the files the
  launcher wrote. An update shows which files it changes before it does, *Undo* takes the last changes back, and a mod's
  version before its update can be brought back. A mod's own `.ini` settings are changed on the page. *Recovery* plays
  without mods, or goes back to those of the last game that ended well. *Load order* says which file the game loads
  first. You can add sources of your own by their address ([docs/mod-sources.md](docs/mod-sources.md)); the launcher
  comes with none, and nobody of the project checks what they offer. Mods are other people's programs and run inside the game with your rights: install only those you
  trust. `leonida.exe` loads every `.dll` and `.asi` of its mods folder at start (`LEONIDA_NO_MODS=1` turns that
  off); Lua mods are described in [docs/lua-modding.md](docs/lua-modding.md).
- **Log.** The output of the game and of the shader preparation as it comes, filtered by errors, game or
  shaders, and copied in one click for a bug report.

### In the game

- **F1** (or on a pad View + Menu, or LB + RB + View; on a PlayStation pad Create + Options, or L1 + R1 + Create, Create
  being Share on a DualShock 4): the settings menu, over the game. Its *Colours* tab has ready-made styles for the
  picture; **C** held there (LT on a pad) shows it without them. Its *Keys* tab lists every key, and a key is changed
  there. View is kept from the game for 0.1 s, the time for Menu (or LB + RB) to join it: View first, then Menu
  within 0.1 s, opens F1 without the map behind it. Otherwise View reaches the game 0.1 s late and stays down for as
  long as it is held; a short press is handed back for about 0.15 s. On a PlayStation pad the same goes for Create
  and for the touchpad click (which is View too). Menu first, then View: the game gets Menu at once, as before, and
  may open its pause menu behind F1.
- **F3**: under the game's own bars, the frame rate, then the panel (what holds the frame rate, frame times, memory,
  the upscaler and frame generation in use), then nothing. The next start shows what it was left at.
- **F4** (or on a pad LB + RB held, then Menu held about 0.4 s; L1 + R1, then Options held on a PlayStation pad):
  the trainer menu, single player only ([docs/mod-menu.md](docs/mod-menu.md)). A short press of Menu stays the
  game's pause. It is off by default: turn on *Trainer menu (F4)* in F1 (*Display*) or in the launcher
  (*Game & Paths*).
- A mod that uses F4, or F7 (the first-person view), can have it: F1 → *Keys* → *Function keys* gives ours another key
  from F2 to F12, or none.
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

- your story saves: the new launcher looks for them the first time it opens, and lists what it finds with its folder
  (or pick the earlier install's folder). Later, the line about your save under *PLAY* opens the same list. They are
  copied over, your current ones kept apart first;
- expect the shader preparation on the first start of version 2, as on any new install;
- remove the earlier launcher from Windows' installed apps when you no longer need it.

### Without the launcher

`leonida.exe` runs without the launcher. Without it you choose the folders yourself, nothing updates itself, and the
NVIDIA, AMD and Intel files the launcher downloads (DLSS, FidelityFX, XeSS...) are not there unless you put them in
place yourself ([docs/environment-variables.md](docs/environment-variables.md) names the folders, for example
`LEONIDA_DLSS_PATH`).

#### Already built: the release archive

1. Download **`mandy-win64.zip`** from the
   repository's releases page and extract it into a folder of its
   own. Besides the launcher it holds `leonida.exe`, `pipeline-recipes.bin` (the shipped pipeline list)
   and Microsoft's Visual C++ runtime DLLs (`vcruntime140.dll`, `vcruntime140_1.dll`,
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
git clone <address of this repository> mandy
cd mandy
cargo build --release --locked -p leonida          # target\release\leonida.exe
```

The build also compiles the replacement shaders of [`shaders/replace`](shaders/replace) into
`target\shader-replace` (which `target\release\leonida.exe` reads, as a release's reads the `shader-replace` beside it;
`LEONIDA_SHADER_REPLACE=0` reads none), and the first start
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
| Mandy launcher | installs, sets up, updates and starts the game: the Play, PC Setup, Settings, Mods, Benchmark and Log pages (Tauri 2, Svelte front end, Rust back end) | [`launcher/`](launcher/) |
| `leonida.exe` | the command-line front end: `first-start`, `run`, `warm`, `config`, `nv-profile`, `zip-logs` and the others | [`apps/leonida`](apps/leonida) |
| Loader | maps the game's executable, runs its code natively and emulates the console processor's instructions a PC may lack | [`crates/leonida-loader`](crates/leonida-loader) |
| Shader translator | turns the game's Xbox Series shader containers into DXIL for the PC's graphics card | [`crates/leonida-shader`](crates/leonida-shader) |
| Direct3D 12 renderer | the console's graphics objects, command lists and GPU memory on Direct3D 12; pipelines and their cache, upscalers and frame generation, the overlays | [`crates/leonida-gpu`](crates/leonida-gpu) |
| System layer | the console's system software reimplemented, the F1 settings menu and its files | [`crates/leonida-hle`](crates/leonida-hle) |

[docs/architecture.md](docs/architecture.md) describes each piece and how they talk to each other.

## Want to help?

The biggest open piece is **the frame rate**: a steady 30 frames a second is the goal ([above](#where-it-stands)),
then the [known problems](#known-problems).

Pull requests go to [git.getmandy.ch/Mandy/Mandy](https://git.getmandy.ch/Mandy/Mandy) only, on `main`.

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

- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later), by gamingwithhomie and contributors: the base of Mandy's layer, used with its maintainer's written agreement.
- **[XCL](https://github.com/xcl-dev/xcl)** (GPL-2.0-only), by ivall and the XCL team: the console CPU's instruction decoder and emulation, and its Direct3D 12 work.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), many fixes and improvements.
- **[NativeDB from ScriptHook VI](https://github.com/modpapi/scripthook-vi)** (CC BY 4.0), by modpapi: names and natives of the F4 menu.
- [ViceHook](https://github.com/0x000NULL/vicehook) (MIT), by Ethan Aldrich: places, free flight and super jump of the F4 menu.
- **[MrEikka/jaxe](https://github.com/MrEikka/jaxe)** (GPL-3.0), by MrEikka: Intel XeSS frame generation.
- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and contributors, and its forks.
- [Darner](https://git.gtahub.st/TrustNo1/Darner) by TrustNo1 (GPL-3.0-or-later).
- **[WinMac](https://github.com/sahib453/WinMac)** (GPL-3.0-or-later), by sahib453 and its contributors: the way to run on a Mac ([what comes from it](docs/macos.md#what-comes-from-winmac)).
- Suspect (GPL-3.0), by DKSuspect.
- clancy-larp (GPL-3.0-or-later), by ka1qux.
- [EngineHook](https://git.gtahub.st/system/EngineHook-archive) (GPL-3.0-or-later), by the EngineHook authors: repairs of the title's scripts.
- **[Vodka Continued](https://git.gtahub.st/ClemEsBot1/vodka-continued)** (GPL-3.0-or-later), by ClemEsBot1 and contributors.
- [Tequila](https://github.com/recompdev/tequila) by recompdev, [larp-more-better](https://github.com/larp-more-better/larp-more-better), [Coroq](https://git.gtahub.st/InternalEXE/coroq), [Ravana](https://github.com/iamsandakelum/ravana), [yotikz](https://github.com/Kosko4578/yotikz), PengVIn, WingVIn, KittenSX and Hustler (GPL-3.0-or-later).
- [Menyoo DX12](https://github.com/joeplenty/menyoo-dx12) (MIT), by joeplenty: the base of the online play.
- [Mesa](https://gitlab.freedesktop.org/mesa/mesa) (MIT) and AMD's [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator) (MIT).
- [DirectMesh](https://github.com/lonewolf0622/Mesh-Shaders-for-Rdna-1-) by lonewolf0622 (MIT): the driver the Linux launcher offers on an ASRock BC-250.
- The files the launcher downloads (Agility SDK, DLSS, Streamline, FidelityFX, XeSS, SDL3…) come from their publishers' own releases, under their own licences.

The third-party notices inside the files are kept. What each project contributed, file by file: [docs/credits.md](docs/credits.md).

All names and trademarks belong to their owners. This project is not affiliated with or endorsed by them.

## License

GPL-3.0-or-later, as the source it is based on: see [LICENSE](LICENSE).

<!-- PortWatch verification: portwatch-verify-z0oystngcqao -->
