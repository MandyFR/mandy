# Recommended settings for this PC

`leonida recommend` and the F1 menu's **Recommended settings** row (Display tab, Menu section) read this PC and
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
| `console` (menu / launcher `--console`) | `series-s` | `series-s` | `series-s` | `series-s` under 11 GB (11264 MiB), left alone from it | (left alone) |
| `resolution` (settings.ini) | `1920x1080` only while `3840x2160` is set | same | same | `2560x1440` on a 16:9 1440p display | `2560x1440` on a 16:9 1440p display |
| `upscaler_mode` | (left alone) | (left alone) | `balanced` | `quality` | `quality` |
| `texture_detail` | `2 levels down` | `2 levels down` | `1 level down` | (left alone) | (left alone) |
| `frame_generation` | - | - | - | `2x` on RTX 40/50 and RX 6000/7000/9000, only while at `default` | same |
| `stream_budget` (menu / launcher `--stream-budget`) | `default` | `default` | `default` | `default` while above half the card's memory | same |
| `card_budget` (menu / launcher `--card-budget`) | `default` while above the card's memory | same | same | same | same |
| `global_illumination_quality` | `high` only while `ultra` is set on an RX 9000 | | | | |

A guarded line ("only while") keeps a choice the player made: frame generation turned off stays off, a stream budget
under half the card's memory stays.

Cards the release builds do not run on (GTX, Radeon before the RX 6000, Arc A, a processor's graphics) and a Steam
Deck get advice and no settings.

## Advice

Said, never done: NVIDIA's shader heap at the driver's default (`leonida nv-profile --mb 1024` up to 8 GB cards,
2048 above, as Administrator), third-party frame generation tools on RTX 20/30, OptiScaler on Radeon, Radeon menus
that close by themselves (10 GB and more), Arc B without reports, 16 GB of system memory or less, 8 logical
processors or fewer.

## Sources

Player reports per hardware class (each line's `source` in the JSON says how many and on which cards) and our own
measurements of the stream and VRAM budgets. The launcher's older `recommended_preset` (Series S under 11 GB,
textures two levels down under 7 GB, Series X from 11 GB; also the console profile of a first start) is a subset of
this table, except that the table also proposes one level down on 8 GB cards. Both put the console's bound at 11 GB
(`SERIES_X_FROM_MB`): Series S under it; from it the launcher recommends Series X and the table leaves the console
alone.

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
