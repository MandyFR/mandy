# The native engine

`native/` is a second engine beside the usual one. The usual engine answers the game as the console's Direct3D would, call by call.
This one takes the place of the game's own drawing functions and records Direct3D 12 itself, from the state the game keeps in
memory. It is a workspace of its own: nothing in `crates/` or `apps/` depends on it, and `cargo` at the top does not build it. It takes Mandy's menus from there
(`crates/leonida-menu`, `leonida-core`, `leonida-game`) the trainer's actions (`apps/leonida/src/game_actions`) and the session with friends
(`crates/leonida-hle/src/online.rs`).

`LEONIDA_NATIVE=1` asks for it. Whenever something is missing, `leonida.exe` says why in one line and the usual engine starts.

## In the launcher

PLAY has the choice "Engine: Stable / Native", and SETTINGS › Game and folders the same row, wherever `native\leonida-native.exe`
lies beside `leonida.exe`. Until the player chooses, it is picked on Windows for an RTX, or a Radeon RX 6000 or newer, with 8 GB or more (`nativeByDefault` in
`launcher/src/lib/settings/rules.ts`), and the usual one for every other card. Turned on by hand, it goes through a box that says what is missing, what the first start costs and where the
copies of the saves are. The launcher then sets `LEONIDA_NATIVE=1` for PLAY and "Compile only" (never for the questions it asks or the
benchmark). A `LEONIDA_NATIVE` typed in the advanced options goes over it.

What it reads of `leonida.exe` (`launcher/src-tauri/src/native_engine.rs`; a test compares both sides):

| Line | Means |
|---|---|
| `native engine  asked for (LEONIDA_NATIVE=1)` | it is started |
| `native: the game's shaders are made ready for this card…` | `render.pack` is made |
| `@progress shaders <done> <all> <seconds left>`, `@progress pipelines …` | the bar under PLAY, the one form there is. `make-pack.exe` and the game's process say it with `MANDY_LAUNCHER=1`; `leonida-native.exe play` hands the first one's lines on with the time of all steps, from ten seconds after the first line on, at a PC's first start too: how fast it makes the programs tells how long the pipelines take it (`Measured` in `crates/leonida-time-left`), and behind an update as many are counted as there are programs that came out otherwise. What the steps took is kept in `preparation-times.txt` in this engine's cache folder, which goes with it when that is cleared |
| `native: the game begins` | play counts from here |
| `native: the game ended with exit code: <code>[: <why>]` | a crash of this engine: its report is titled "Native engine: …" |
| `native engine  not used: <why>. The usual engine starts (LEONIDA_NATIVE)` | a notice with the reason, and a button back to the usual engine |

STOP asks the game's window to close, wherever it is among the programs that came of `leonida.exe`, and gives it 14 seconds. Everything this
engine starts ends with `leonida.exe`, however that one ends.

## What is there

| Folder | What |
|---|---|
| `native/apps/game` | `leonida-native.exe` (`play`, `card`, `pc-program`) and `leonida_native.dll`, the library the game's program begins in |
| `native/crates` | the engine: `-pc` (drawing, system, settings), `-input`, `-sound`, `-loader`, `-game` (the tables of 1.0.2.1), `-recipes` (our list of pipelines as its own), and small ones |
| `native/pack` | what turns the game's shaders into programs for the player's card (`make-pack.exe`). **Nothing else depends on it** but the build of `-pc`, which compiles the seven programs of the lamps' shadows from its `shaders/replace`: it is a program that is run, and `render.pack` is what it leaves. With those sources in place the folder can be replaced |
| `native/docs` | how it works: `PC_RENDER.md`, `PC_SYSTEM.md` |
| `native/NOTICE.md` | where the source comes from, and the licences |

## Building it

Rust as in `rust-toolchain.toml`, a C compiler (Visual Studio's), and `dxc.exe` of the Windows SDK (or `DXC=<path>`).

```powershell
cd native
cargo build --release
```

For a release, `scripts\build_native.ps1 -Release` builds them without a path of whoever built them, and `launcher\scripts\make-release.ps1 -Native <folder>` takes them.

Then put these beside `leonida.exe`, in a folder `native`: `leonida-native.exe`, `leonida_native.dll`, `make-pack.exe`, and
`D3D12\D3D12Core.dll` (the same file as in `leonida.exe`'s own `D3D12\`; version 1.620). `LEONIDA_NATIVE_FOLDER` names another folder.

## A start

`leonida.exe run <game> --execute` with `LEONIDA_NATIVE=1` runs `leonida-native.exe play <game>`, which looks at each of these in turn:

1. its files are there; 2. the game is version 1.0.2.1; 3. nobody plays with these saves; 4. the card has shader model 6.6, resource
binding tier 3, tiled resources tier 2, mesh shaders and enhanced barriers; 5. the disk has room (11 GB the first time);
6. `render.pack` is made once for this kind of card; 7. the game's program is made into one Windows starts; 8. it runs.

What pipelines to make before play comes from `pipeline-recipes.bin` beside `leonida.exe`, turned into this engine's own list
(`native/crates/leonida-native-recipes`) at every start. The launcher says how far they are, and the game begins when all are made. (Started without the launcher, a window says so.) Without
that file the game plays, stutters at first, and knows more at the next start.

| Where | What |
|---|---|
| `<cache>\native\program` | `leonida-native-game.exe`, `render.pack`: **made of the player's own game. Never to be shared, zipped or uploaded** (`leonida zip-logs` leaves out anything that begins like them) |
| `<cache>\native\pipelines`, `dstorage`, `images` | what can be made again |
| `<cache>\native\logs\native.log` | the log |
| `<data>\7952987A\settings.ini`, `menu_style.ini`, `controls.ini` | the player's settings and keys, for both engines: the launcher and the F1 menu of whichever plays write them, in Mandy's words, and both read them at every start. There is no copy that could go over them |
| `<data>\7952987A\native-settings.ini` | what only this engine has an option for. What it says of anything Mandy's files have does not count |
| `<data>\7952987A\saves`, `storage` | the same saves as the usual engine. Only one of the two can have them open |
| `<data>\7952987A\saves-before-native\saves-<date>` | the saves as they were before a start with this engine, copied when they are not those of the newest copy: the very first copy, and the five newest. Without a copy this engine does not start. The launcher lists them with the others, to put one back |

## The game itself, mods

What the usual engine does to the game itself, picture aside, is done here too, from the same source (`native/crates/leonida-native-usual`, whose `build.rs` takes the
files of `apps/leonida/src` and `crates/leonida-hle/src`): its fixes of the game's crashes and faults, each with the switch it has there (`LEONIDA_USUAL_FIXES=0`
leaves all out), « Save & quit » in the pause menu (`LEONIDA_QUIT_ENTRY`), and where the photos of the game's camera go (`LEONIDA_PHOTO_DIR`, `LEONIDA_PHOTOS`).

Further changes of this engine's own to the game, each with a switch that leaves the game as it was:

| Switch | Without it |
|---|---|
| `LEONIDA_NATIVE_PHASE_QUEUE_WAIT=0` | a recording job waits for room when 128 of them wait already; the game itself loses it and ends half a minute later |
| `LEONIDA_NATIVE_QUEUE_PUT_YIELD=0` | a thread that waits for its turn at one of the game's queues lets others go first instead of keeping its processor busy |
| `LEONIDA_NATIVE_STEADY_PLACES=0` | a place far from the player that the game's scripts name every now and then stays loaded in between, instead of coming and going in that beat |
| `LEONIDA_NATIVE_ONE_HAND=0` | one thread at a time brings an animated object up to date |
| `LEONIDA_NATIVE_RENDER_AMD_FIRST=0` | with one of AMD's cards what is missing is compiled before the game opens the card: AMD's driver keeps nothing of it otherwise |
| `LEONIDA_NATIVE_OBJECT_ROOM=0` | room for 3,000 of the world's objects in full, for 60,000 things by name and for 1,100 entries of a third kind; the game has 1,500, 40,000 and 550, and ends itself when they are used up. The log says how many are in use, and how many of the game's models, whose pool `LEONIDA_CROWD_ROOM` is for |
| `LEONIDA_NATIVE_DETAIL_TURNS=0` | the log no longer says how often textures changed their detail while the card is full, and how often for nothing |
| `LEONIDA_NATIVE_LIST_ROOM=0` | room for 50,000 places in the lists of what stands in the world and in its rooms; the game has 25,000, and ends itself when a list finds no room. The log says how many were taken at the most, and what was wanted when there was no room |
| `LEONIDA_NATIVE_CARD_RECORDS=0` | the log says how full the game's 24 small pools of records for the card get, and how often one had no place left. It is only looked at: the pools stay as they are |
| `LEONIDA_NATIVE_HOST_CACHE=0`, `=<MiB>` | textures that leave a full card wait half a minute in the PC's memory, a quarter of it at the most |
| `LEONIDA_NATIVE_FETCH_BACK=0` | textures Windows moved out of the card's memory are laid into it again when there is room (not on Intel's cards, unless it is `1`) |
| `LEONIDA_NATIVE_OVER_GOES_FIRST=0` | pictures a frame no longer uses leave a full card before its textures do |
| `LEONIDA_NATIVE_DRAW_AT_ONCE=0` | what is drawn for the first time is there at once, not a frame or a few later |
| `LEONIDA_NATIVE_PIECES_STAY=0`, `=1`, `=<MiB>` | with one of AMD's cards up to 3 GiB of the game's memory stay in reach of the card from when they are new; 1: all, 0: none. (Not under Linux where the next row is on) |
| `LEONIDA_NATIVE_PIECES_LATER=0`, `=1` | with one of AMD's cards under Linux the card has only those portions of the game's memory open that somebody uses: each list that goes out costs by what is open. On by itself where `radv_wait_for_vm_map_updates=true` is set, which the launcher does. Not tried on such a card in this tree yet |
| `LEONIDA_NATIVE_RENDER_RAYS_WAIT=0`, `=1` | with one of AMD's cards work whose structure for rays is not built yet is left out until it is |
| `LEONIDA_NATIVE_RENDER_RAYS_UNNAMED=0`, `=1` | with one of the RX 6000 cards work that names no structure for rays is left out, too |
| `LEONIDA_NATIVE_FAST_SIM=1` | a trial, off by itself: what is far or unseen is simulated less often |

Mods are looked for in the same folders. Lua mods have all they have with the usual engine ([lua-modding.md](lua-modding.md)).
`.dll` and `.asi` files are loaded once this engine is in place. One that changes a function of the game's which this engine does itself has no effect there: the log
names the mod and the function. Of the loaders beside `leonida.exe` only `winmm.dll` is loaded too, and not when it is
MFG Unlocker or OptiScaler. A `dxgi.dll`, `version.dll`, `d3d12.dll`, `dinput8.dll`… there (OptiScaler, ReShade, an ASI loader) acts with the usual engine only: the log says so at the start, and names the files.
(On an RTX 20 or 30 the launcher's option **MFG Unlocker** has this engine load that mod itself, before NVIDIA's Streamline: `native/docs/PC_RENDER.md`.)

## Measuring

The log has, every five seconds: `… fps, … ms a frame, the longest … ms`, with what the game has of the card's memory, what Windows
gives it, and what lies beside it in ordinary memory; the long frames and why; and, whenever it is so, `OVER THE CARD'S BUDGET by …`
with what takes it. Once a minute, and whenever it changes, `runs as: …` says what it **really** runs with: the console's settings, the
output, the upscaler with its preset and the size drawn, rays, ray reconstruction, generated pictures, and how much is streamed.

The same conditions as our other measurements:

```powershell
$env:LEONIDA_NATIVE = "1"
$env:LEONIDA_NATIVE_CONSOLE = "series-x"
$env:LEONIDA_NATIVE_RESOLUTION = "2560x1440"
$env:LEONIDA_NATIVE_UPSCALER = "dlss"
$env:LEONIDA_NATIVE_UPSCALER_SCALE = "quality"
$env:LEONIDA_NATIVE_DLSS_PRESET = "K"          # its own choice goes by the quality and the card
$env:LEONIDA_NATIVE_RAY_TRACING = "hardware"
$env:LEONIDA_NATIVE_RR = "off"
$env:LEONIDA_NATIVE_FRAME_GENERATION = "off"
```

F3 shows how the game runs, as with the usual engine. `LEONIDA_NATIVE_SCENE=<file>` plays a script (`native/docs/scenes`).

## Rows of the F1 menu with another default here

The same `settings.ini` gives the same picture with both engines, but for one row nobody has touched
(`USUAL_DEFAULTS_HERE` in `leonida-native-game/src/settings.rs`): **Sharpening** (`upscaler_sharpening`) is 0.2 here and off there. **Texture
sharpness** (`texture_sharpness`) is *full* with both, and stands in that list for what follows. The launcher shows the default of the engine chosen.

One exception: with DLSS' models J and K (K is what RTX 20 and 30 cards get by themselves) textures nobody chose are *soft* here. Those models keep the
grain of a road under headlights, which model M averages. F1 and the launcher say *Auto* where
nothing is chosen; *Full*, chosen there, is full with every model. The level is taken when the game starts: another model chosen in play
changes it at the next start.

## Rows of the F1 menu that only this engine has

| row | where | values, the first by itself | variable |
|---|---|---|---|
| Smoother fog and smoke | Quality, Water and fog | off, on | `LEONIDA_NATIVE_FOG_FILTER=0/1` |
| Smoother water reflections (nothing with Ray Reconstruction) | Quality, Water and fog | off, on | `LEONIDA_NATIVE_WATER_FILTER=0/1` |
| Path tracing, an experiment (only with DLSS Ray Reconstruction; one start of the game to turn it on) | Quality, Shadows, light and reflections | off, partial, full | `LEONIDA_NATIVE_PATH_TRACING=off/lite/full` |
| Processor cores (grey without two parts of six cores or more, and on Wine) | Advanced, If something goes wrong | Windows decides, one part | `LEONIDA_NATIVE_CORES=free/ccd` |
| Frame rate line (grey: nothing draws it yet) | Display, the menu's section | none yet | none yet |

A change counts at once and is kept in `menu_style.ini` under the row's key (`fog_filter`, `water_filter`, `path_tracing`, `cores`); what is kept there goes before the
variable. A row left at its default shows that default, whatever the variable says. Choosing the default again removes the key: the
variable counts again at the next start.

## What it does not have

Achievements, and any version of the game but 1.0.2.1. Playing with friends is there (F1 > Online, [online.md](online.md)), with
players of either engine; nobody has played so yet. What the F1 menu cannot do here yet is grey and says so, and the launcher's rows say the same
(`native/crates/leonida-native-menu/src/does.rs` has the list, with what is missing).
Add-ons the player owns on a console are not recognised: the game is told there are none.
