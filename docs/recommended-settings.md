# Recommended settings for this PC

`leonida recommend` and the F1 menu's **Recommended for your PC** row (the first of the Picture tab) read this PC and
propose the settings that players with the same hardware report as working best. Nothing changes unless the player
says yes: the command prints JSON and writes only with `--apply`; the menu shows the review (current value, proposed
value, reason) and writes only on **Apply**, the cursor starting on **Cancel**.

The table is `crates/leonida-hle/src/settings/recommend.rs` (`propose`), its tests sit beside it. The hardware is
read by `crates/leonida-gpu/src/hwinfo.rs` (DXGI's high-performance adapter, its dedicated memory, the desktop's
display mode and HDR, `GlobalMemoryStatusEx`, the logical processors, `RtlGetVersion`, Wine/Proton and Steam Deck).

## Classes

The card's **family** comes from its name and PCI vendor: `rtx20`, `rtx30`, `rtx40`, `rtx50`, `nvidia-no-rt` (GTX),
`rdna2` (RX 6000), `rdna3` (RX 7000), `rdna4` (RX 9000), `amd-no-rt` (older Radeon or a processor's graphics),
`arc-b`, `arc-a`, `intel-other`, `unknown`. Its memory **tier** (driver-reported MiB, bounds under the nominal sizes):
`under-6gb` (< 5500), `6gb` (< 7000), `8gb` (< 9000), `10-12gb` (< 13500), `16gb-plus`.

| Key (file) | Under 6 GB | 6 GB | 8 GB | 10-12 GB | 16 GB and more |
| --- | --- | --- | --- | --- | --- |
| `console` (menu / launcher `--console`) | `series-s` | `series-s` | `series-s` | `series-s` under 11 GB (11264 MiB), `series-x` from it | `series-x` |
| `resolution` (settings.ini) | `1920x1080` only while `3840x2160` is set | same | same | `2560x1440` on a 16:9 display of 1440p or more | same, but an RTX 5090 (30 GB and more) keeps a 4K display's own size |
| `upscaler_mode` | (left alone) | (left alone) | `quality` | `quality` | `quality` |
| `texture_detail` | `2 levels down` | `2 levels down` | (left alone) | (left alone) | (left alone) |
| `frame_generation` | - | - | - | `2x` on RTX 40/50 and RX 6000/7000/9000, only while at `default`, and never while OptiScaler next to `leonida.exe` generates frames by itself | same |
| `stream_budget` (menu / launcher `--stream-budget`) | `default` | `default` | `default` | `default` while above half the card's memory | same |
| `card_budget` (menu / launcher `--card-budget`) | `default` while above the card's memory | same | same | same | same |
| `global_illumination_quality` | `high` only while `ultra` is set on an RX 9000 | | | | |

A card of 4 GB or less (up to 4,300 MB as the driver says it; a GTX 16 too) is offered `ray_tracing` off (the menu's
*Ray tracing*) while the player has chosen neither: it gives back most of what such a card lacks. No larger card is.

A guarded line ("only while") keeps a choice the player made: frame generation turned off stays off, a stream budget
under half the card's memory stays.

Cards the release builds do not run on (GTX, Radeon before the RX 6000, Arc A, a processor's graphics) and a Steam
Deck get advice and no settings. A GTX 16 is told that the game starts on it without ray tracing, little tried.

## Advice

Said, never done: NVIDIA's shader heap at the driver's default (`leonida nv-profile --mb 1024` up to 8 GB cards,
2048 above, as Administrator), third-party frame generation tools on RTX 20/30, OptiScaler on Radeon, Radeon menus
that close by themselves (10 GB and more), Arc B without reports, 16 GB of system memory or less, 8 logical
processors or fewer.

## Sources

Player reports per hardware class (each line's `source` in the JSON says how many and on which cards) and our own
measurements of the stream and VRAM budgets. The launcher's older `recommended_preset` (Series S under 11 GB,
textures two levels down under 7 GB, Series X from 11 GB; also the console profile of a first start) is a subset of
this table. Both put the console's bound at 11 GB
(`SERIES_X_FROM_MB`): Series S under it, Series X from it.

## Measured in the game

**Measure**, in the same review in F1 (both engines), has the game try a few settings by itself for some three to four
minutes while the player stands still (`crates/leonida-game/src/tune.rs`, whose tests play it on made-up PCs):

- Tried are the upscaling mode, the object detail distance, the global illumination and the sun's shadows, each only
  where the run can change it at once: on Radeon cards, where a frame reset in play waits for the next start, that is the
  object detail distance alone. Ray tracing is never turned off, the light of its rays never put at its lowest, and Ultra
  performance never proposed.
- The aim is 60 of the game's own frames a second, or the player's frame-rate cap where that is lower. Below it the best
  picture that reaches it is proposed; with room to spare, a finer picture that still holds it. Frame generation is named
  where the aim stays out of reach, and never turned on.
- The player's own settings are measured again after every two others, and what is proposed is measured twice more. A
  measure in which shaders were made or the scene changed does not count. More frames that come less evenly, and a gain
  under a tenth that does not reach the aim, are not proposed.
- Nothing tried is written to a file. The answer shows the figures, and only **Apply** changes something; **Undo** then
  brings back what was before the last **Apply**, of a measuring or of the table.
- The settings menu's key, a menu, a cutscene or another window in front end it. Between two measures the player takes a
  tiny step, or the game's idle camera would come after half a minute.

`LEONIDA_TUNE=0` leaves it out.

## `leonida recommend`

```text
leonida recommend [<game exe or folder>] [--apply | --decline] [--lang <tag>]
```

Prints one JSON object and starts no game. Fields: `version`; `hardware` (`gpu`, `vendor`, `vram_mb`, `ram_gb`,
`threads`, `os`, `display` {`width`, `height`, `refresh_hz`, `hdr`} or null, `summary`); `class` (`family`,
`tier`); `settings_file` (null when no title was found: then compared with a new install); `new_install` (no
`settings.ini` yet); `answer` (the menu file's `recommend_prompt`: `done`, `never` or null); `settings`, one per
line of the table for this PC: `key`, `file` (`settings.ini` or `menu_style.ini`), `launcher_option` (`console`,
`stream_budget`, `card_budget` or null), `current`, `proposed`, `change` (it would change something), `reason_key`,
`reason` (in the `--lang` language), `source`; `changes` (how many lines change something); `advice` [{`key`,
`text`}]; `applied` (lines written by `--apply`, else null).

`--apply` writes the lines with `change: true` to `settings.ini` and `menu_style.ini` beside it (every other line
kept) and notes `recommend_prompt = done`; `--decline` only notes `recommend_prompt = never`.

## The PS5 Pro preset

"PS5 Pro" in the launcher (beside Series S and Series X) and in F1 (Picture, *Graphics preset*) is the Series X console
with `picture_preset = ps5-pro` in `settings.ini`. It is **not measured on a PS5 Pro and not read from the title's
data**: its values are another project's preset of that name, all but one ([credits.md](credits.md)). The table is `PS5_PRO` in
`crates/leonida-game/src/settings.rs`.

- It fills the options left at `default` and writes none of them, so a value of the player's always wins and leaving
  the preset gives everything back.
- It is read at the start, and only on the Series X console.
- Its value takes the place of the title's own, a higher one too. `play.log` lists every value it put in with the
  title's own beside it (`ours put in: ...`).
- The title saves some of the switches and numbers in a file of its own (`storage\settings\settings.xml`). After a run
  with the preset (`picture_preset_ran` in `menu_style.ini`), a run without it puts the consoles' own values back
  (`PS5_PRO_KEPT_BY_TITLE`).

Chosen in the launcher, it also writes these settings, which show there and stay the player's to change: DLSS at
*Quality* with its model at the default (FSR at *Quality* on a card without DLSS), frame generation 2x (DLSS's on an RTX
40 or 50, FSR's on any other card), Reflex *Boost* (NVIDIA), reflections in full detail (since 2.2.7) and no frame-rate cap (the frame clock still paces by 240 a second at most).
Series X or Series S chosen again puts back what each of them was, except one changed since. Chosen in F1, it sets the
picture alone.

| Option | Value | Series X's own, where it is known |
| --- | --- | --- |
| `bvh_quality` | ultra | high |
| `rt_directional_shadows` | high (low before 2.2.7); low on a Radeon, since three of them were lost in these shadows. With the native engine a Radeon RX 6000 stays at low whatever is chosen | |
| `reflection_quality` | ultra (high before 2.2.7): the one that costs, about 1.3 ms a frame in rain on an RTX 4070 laptop at 1440p, DLSS Quality | |
| `people_texture_limit`, `people_props_texture_limit` | ultra (high before 2.2.7) | people's: ultra |
| `rt_lod_light_shadows`, `shadow_long_shadows` | on | off |
| `volumetrics_raymarch_resolution_unclamped` | not set: the console's own (on in the other project's preset) | off |
| `map_msaa` | on | off; never checked in a run on this layer |
| `directional_screen_space_shadow_quality` | 2 | 0; reported to break the picture above it |
| `async_compute_enabled` | on | on |
| `water_quality` | high | 4, above high |
| `volumetrics_quality` | medium | 4, above medium |
| `directional_shadow_quality`, `local_shadow_quality`, `shadow_alpha_shadow_quality`, `shadow_grass_shadows`, `shadow_soft_shadows` | high | |
| `global_illumination_quality`, `mirror_quality`, `lighting_quality`, `subsurface_scatter_quality` | high | |
| `particle_quality`, `pom_quality`, `tessellation`, `fur_display_quality`, `decal_quality`, `deepsurface_quality` | high | |
| `hair_gpu_memory_budget`, `hair_simulation_quality` | high | |
| `water_lighting_quality`, `water_simulation_quality`, `water_surface_wave_sim_quality` | high | |
| `texture_quality` | high | no reader of it was found in the title |
| `vehicle_texture_limit` | ultra | |
| `weapon_texture_limit`, `texture_streaming_quality`, `timecycle_quality`, `volumetrics_lighting_quality` | medium | |
| `rt_dynamic_shadows` on, `shadow_alpha_tinted_shadows` on, `shadow_particle_shadows` on, `vehicle_hd_count` 2, `damage_models_enabled` on, `decoration_texture_shift` 0, `tree_tessellation_enabled` off | as written | the same |
| `vrs_enabled` | on | off |

What the whole of it costs has not been measured. On a card under 12 GB the launcher and F1 say it may be too
heavy; it is still offered.
