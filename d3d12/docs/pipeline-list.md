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
