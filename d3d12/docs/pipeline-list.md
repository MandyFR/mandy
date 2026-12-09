# Filling the shipped pipeline list

The release ships a list of pipeline **keys** (`pipeline-list.txt`): which pipelines the game draws with, under
which settings, how often, and which ones are slow or stutter. `leonida warm` (the warm-up `play-nvidia.ps1` runs
before the game) uses it to leave out the pipelines of settings the player does not use and to make the slow and
most used ones first. The game still starts once the warm-up is done, as before. Design and file format:
`crates/leonida-gpu/src/pipeline/tags.rs` (module documentation).

**Only keys are shared.** A key is a 32-digit fingerprint; a line of the list is a key and four numbers. Never
share `known-pipelines.bin`, `known-shaders.bin`, `learned-pipelines.bin`, the pipeline blobs or library, the
driver's cache, logs that quote shaders, or anything else from the cache folder. The export below reads only
`pipeline-tags.txt` and `slow-pipelines.txt`; check what you send with
`python -I scripts/check_no_game_data.py <file>` (repository root).

## 1. Turn it on

`LEONIDA_PIPELINE_TAGS=1` (off by default). With the launcher:

```powershell
.\d3d12\scripts\play-nvidia.ps1 -More @{LEONIDA_PIPELINE_TAGS='1'}
```

Each run then keeps `pipeline-tags.txt` in the pipeline cache folder (`<cache>\pipelines`, beside
`early-pipelines.txt`; the launcher's cache root is `LEONIDA_CACHE_DIR` or the one `leonida.toml` names). Keep
`LEONIDA_PIPELINE_BOOK` and `LEONIDA_PIPELINE_LEARN` at their defaults (on): our own variants of the title's
pipelines (formats bound at a draw, masked twins) are learned in the game and listed like the others.

## 2. The settings that make different pipelines

Every combination below draws with a partly different set of pipelines. The first five are the list's tags; the
others are not tags yet, but change what is drawn, so cover them too.

| Setting | Launcher | Variable | Tag |
|---|---|---|---|
| Console preset | default Series S, `-SeriesX` | (`leonida run --console`) | `0001` X, `0002` S |
| Hardware ray tracing | `-HardwareRT` | `LEONIDA_HW_RT=1` | `0004` off, `0008` on |
| HDR | F1 menu, Display | `LEONIDA_HDR=1` | `0010` off, `0020` on |
| Upscaler | `-Dlss <mode>`, `-NoDlss`, `-Resolution`, `-Lowest` | `LEONIDA_UPSCALE=dlss/stretch`, `LEONIDA_FSR_UPSCALER=1` | `0040` game's own, `0080` DLSS, `0100` stretch, `0200` FSR |
| Frame generation | `-FrameGen <2..6>`, `-FsrFrameGen` | `LEONIDA_FRAME_GEN`, `LEONIDA_FSR_FRAMEGEN` | `0400` off, `0800` DLSS, `1000` FSR |
| The title's own ray tracing | `-RayTracing` | `LEONIDA_BVH_BUILDER=1` | (not a tag) |
| Series S output | `-SeriesSOutput 1440/2160` | `LEONIDA_SERIES_S_OUTPUT` | (not a tag) |
| Render scale | `-Resolution`, `-Lowest`, `-Dlss` mode | `LEONIDA_RENDER_SCALE(_MIN)` | (not a tag) |
| Motion blur | `-MotionBlur` | | (not a tag) |
| Quality relay | `-Quality` | | (not a tag) |

A full matrix is 2 presets x 2 RT x 2 HDR x 4 upscalers x 3 frame generations; many are not valid together (frame
generation is not offered with ray tracing, DLSS needs an RTX card, FSR 4 needs RDNA 4). Cover at least, on each
preset: the default start, `-HardwareRT`, HDR on, each upscaler your card runs, and each frame generation your card
runs. Say in your report which combinations you covered.

## 3. Where to go in the game

The list's frequency counts runs, so many short runs over different places beat one long one. Per settings
combination, visit:

- the opening sequence and the menus (title menu, pause menu, map, phone, settings, loading screens);
- the city: downtown streets, highways, the beach and the boardwalk, the port, the airport;
- the countryside: swamps, fields, small towns, roads at speed;
- interiors: shops, houses, garages, any mission interior;
- time and weather: day, dusk, night (street lights, neon), rain and storm, fog;
- water: swimming, boats, under water;
- vehicles: car, bike, boat, aircraft if available, at speed (streaming);
- cutscenes, combat (muzzle flashes, explosions, fire, smoke), crowds and traffic.

The autopilot mod (`mods/autopilot`, off as shipped; see its `config.txt`) can skip the menus, spawn a vehicle and
drive a circuit, so a run needs no person at the keys. `LEONIDA_TELEPORT=<delay s>,<x>,<y>,<z>[,<hold ms>]`
(`apps/leonida/src/player.rs`) moves the player once after a delay, which helps to reach a place quickly; the rest
can also be played by hand.

## 4. Checking that a run added keys

In the run's log:

- `pipeline tags noted (LEONIDA_PIPELINE_TAGS=1)` with `local=` (keys this PC knew at the start) and `settings=`
  (the tags of this run, in hex): check that the settings are the ones you meant;
- `pipelines learned in the game written down for the next precompile (LEONIDA_PIPELINE_LEARN)` with `written=`,
  `learned_this_run=` and `in_the_list=`: our variants learned this run, and how many the list now holds;
- `title pipelines to start early` at the next start: the early list's size.

Then count the lines of `pipeline-tags.txt` before and after the run (the first line is the header). A run in a
place already covered adds few keys but raises their `runs`; a new place or new settings adds keys.

## 5. Export and merge

```powershell
leonida pipeline-list pipeline-list.txt <cache>\pipelines
```

writes the shippable file from one PC. Several folders (copies of other PCs' `pipeline-tags.txt` and
`slow-pipelines.txt`, one folder each) are merged in one call: tags are combined, runs added, the longest compile
and all flags kept.

```powershell
leonida pipeline-list pipeline-list.txt D:\lists\pc-a D:\lists\pc-b D:\lists\pc-c
```

To share your part, send only those two text files of your cache folder, or your exported `pipeline-list.txt`. The
output is sorted by key, so the same inputs give the same bytes on every PC.

## 6. Using a list

`pipeline-list.txt` beside `leonida.exe`, or `LEONIDA_PIPELINE_LIST=<file>`, with `LEONIDA_PIPELINE_TAGS=1`. The
warm-up's log then says how many keys the list holds, the settings it filtered with and how many pipelines of
other settings it put last. No key is left out: a tag says where a key was seen, not that other settings never
draw it, so keys of other settings are still made before the game starts, only after the others. Without the switch, nothing reads the list.

## 7. Pipeline recipes: a new player's first start

The list above only sorts the pipelines a player's own book holds, and a new player's book is empty until the
title has created pipelines in a session: the first session is nearly cold. `pipeline-recipes.bin` carries the
*descriptions* of the pipelines our tours made, so that the first `leonida warm` makes them before the game starts,
from the player's own copy, on the player's card. Design and format: `crates/leonida-gpu/src/pipeline/known/recipes.rs`.

**Where the shaders come from.** The book names each shader by the BLAKE3 of the container the title passes at
creation (`known.rs`, `encode`). The launcher already runs `leonida shaders <shaders.rpf>` before the warm-up
(`play-nvidia.ps1`, the precompile block): it walks every container of the player's archive, unpacked as the title
gets it, and the translator's cache and logs name each by the same BLAKE3 (`apps/leonida/src/translate.rs`,
`translate`). The start looks up each recipe's containers by that hash in the player's `shaders.rpf`, writes them
into the player's `known-shaders.bin` and the recipe into the book; the warm-up then makes them like any book entry.
A container the title builds or changes at run time is not in the archive: those recipes are counted as left out
(`leonida pipeline-recipes check` gives the share before a release).

### What ships: the exact fields

A file starting with `LNPRCP01`, then per pipeline, sorted by key, one per key:

| Field | Size |
|---|---|
| length of what follows | u32 |
| origin: 0 created by the title, 1 learned in the game | u8 |
| tags (section 2; 0 for none), from the folders' `pipeline-tags.txt`, merged | u16 |
| key | 16 bytes |
| number of shaders (1 to 8) | u8 |
| per shader: stage number (0 to 7; bit 7 a masked twin) | u8 |
| per shader: BLAKE3 of the title's container | 32 bytes |
| per masked shader: the row of its form (`u32::MAX` for none) | u32 |
| graphics state follows (0 or 1) | u8 |
| graphics state: depth bounds (0/1), depth bias clamp, slope-scaled depth bias, then as u32: blend (alpha to coverage, independent blend, 8 targets x 10 values), sample mask, rasterizer (9 values), depth-stencil (6 values and 2 faces x 4), strip cut, topology, number of targets, 8 target formats, depth format, sample count and quality | fixed |
| input layout: count, then per element its semantic name (1 to 64 letters, digits or `_`), semantic index, format, slot, offset, class, step rate | variable |

The exporter checks every record against this list (`check_record`): one with a byte more, a value the book would
not write back the same, or a name that is not an identifier is refused; the whole file is read back as a player's
start reads it and refused if it holds the start of a `DXBC`, `XBCH`, `FSSM` or SPIR-V file anywhere.

**Never ships:** `known-shaders.bin` (it holds the title's containers), translations, the pipeline library or blobs,
the driver's cache, logs. The export reads `known-pipelines.bin`, `learned-pipelines.bin` and `pipeline-tags.txt`
and nothing else. Check what you send with `python -I scripts/check_no_game_data.py pipeline-recipes.bin`.

### Making the file

```powershell
leonida pipeline-recipes export <cache>\pipelines <other PC's cache>\pipelines -o pipeline-recipes.bin
leonida pipeline-recipes check pipeline-recipes.bin "<game>\shaders.rpf"   # how many a copy can describe
```

### A new player's first start

`LEONIDA_PIPELINE_RECIPES=1` (the file beside `leonida.exe`) or `=<file>`; off by default. With the launcher:
`-More @{LEONIDA_PIPELINE_RECIPES='1'}`, which also passes the archive to the warm-up (`warm --shaders`).

1. `leonida shaders` translates the archive, as before.
2. `leonida warm` reads the recipes, keeps those its book lacks under the player's settings (tags, section 2) and,
   with `LEONIDA_PIPELINE_LEARN=0`, leaves the learned ones out; finds their containers in the archive; appends
   them to the book, and logs one line: `LEONIDA_PIPELINE_RECIPES: <n> recipes: <a> put into the book (<c>
   containers found in the player's files), <m> left out (a container not found), <k> known already, <o> of other
   settings, <l> learned ones left out`.
3. The warm-up makes them with the rest of the book (longer the first time), then the game starts.

A later start finds them in the book (`known already`) and does not read the archive again; a change of settings
adds the recipes of the new settings.
