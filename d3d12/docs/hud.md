# The tracking panel (`hud`)

A panel over the presented picture: the frame rate and frame times, the upscaler and frame generation that made
the last picture, the build, and how far the pipelines (the shaders' compilation) have got. It is the ported
overlay of `d3d12/crates/leonida-gpu/src/overlay.rs` (`overlay/perf.rs`) wired into the layer's present, behind a
Cargo feature so a build without it compiles nothing of it.

## Turning it on

| | |
|---|---|
| Feature | `hud` on `leonida-gpu` (`leonida`'s `hud` feature passes it on) |
| Switch | `LEONIDA_HUD=1`, off by default; the earlier port's `LEONIDA_PERF_OVERLAY=1` is the same panel |
| Key | **F7** shows and hides it while the title runs (only while one of our windows has the focus) |
| F9 | left alone: with `LEONIDA_CAPTURE` set it captures the next frame |
| Theme | `LEONIDA_OVERLAY_THEME` (`ember`, `obsidian`, `paper`, `zinc`, `chalk`, `ink`, or `key=#rrggbb;...`) |

Both switches are in [switches.md](switches.md), made from the sources.

```powershell
cargo build --locked -p leonida --features hud,diagnostics
$env:LEONIDA_HUD = "1"
```

Off, a present reads one flag: no worker thread, no rasterization, no upload, no copy. With the feature off at
compile time, none of `overlay.rs`, `overlay/font.rs` or `overlay/perf.rs` is compiled, and the settings layer's
`leonida_gpu::overlay` is the placeholder in `pending.rs` as before.

## What the panel shows

In the top left corner, four times a second (rasterized and uploaded by its own worker, so a present only records
the copy):

- the title's frame rate over the last second, large, and its frame time; after the rate, in brackets, the rate
  the swap chain was given while frame generation runs;
- a bar per frame of the last few seconds (a hitch, one and a half times the median or more, in the warning
  colour);
- the 1 % low, 0.1 % low and longest frame of the last minute;
- the process's private memory (RAM), and the card's memory in use / the target the layer aims at / the budget,
  with a bar per pool of `hostmem` and a row for each pool of 64 MB or more;
- **upscaler**: the upscaler that made the last picture and frame generation, as `leonida_menu::hud::badges`
  writes them for F3's pill (`DLSS 4 · FG 2x`, `FSR 4`, `FG off: RT`, …); empty when the title upscales on its
  own and nothing was asked for;
- **build**: the commit `build.rs` hashed (`LEONIDA_BUILD_COMMIT`), else `v0.1.0`;
- **pipelines**: host pipelines made or loaded since the start;
- **precompiling** `made / of` while the book's pipelines are being made at the title's menu
  (`leonida-gpu/src/pipeline.rs`, `precompile_progress`), else **compiling** `n now, m queued` — the driver's real
  compiles of the last two seconds (`compiling`) and the queue behind them (`making`).

In the middle of the top, while the panel shows and there is something to say: a banner of the same figures, with
a bar from 0 to the book's size during the precompilation (`overlay::progress`).

## Where it is drawn

`host.rs`'s present, after the picture is copied into the back buffer (or the frame generation layer) and before
the F1 menu and F3's panels, so those stand over it:

```rust
#[cfg(feature = "hud")]
crate::overlay::frame(self, copy, target, shown, format);
```

`overlay::frame` reads F7, takes the panel's figures for this frame, updates the top banner, and records the copy
of each panel shown (`CopyTextureRegion` from its upload buffer), keeping those buffers on the list until it has
run. The panel is drawn at the picture's size (`shown`, the area between the bars), in the back buffer's format
(RGBA8, BGRA8, RGB10A2 or RGBA16F).

## What was missing, and what was done

Declaring `overlay` and `overlay/perf` behind the feature first gave exactly five errors, each a name this tree
renamed or has not wired yet:

| Error | Where | Fixed by |
|---|---|---|
| `crate::dlssfg::generated_each` not found | `overlay/perf.rs:466` | `crate::fg::shown_per_frame()`, which folds in `crate::fsr` and returns 1 when generation is off (`each > 1`) |
| `crate::host::private_resident` not found | `overlay/perf.rs:541` | `host.rs`'s `private_bytes` (`diagnostics` only) became `private_resident`, compiled for `diagnostics` or `hud` |
| `crate::pipeline::host_counts` not found | `overlay/perf.rs:554` | the panel is built from `pipeline::made`, `compiling`, `making` and `precompile_progress`, which exist; `compiling` is the figure the F3 panel and pill already show, so no new counter on the making's hot path |
| `crate::host::shown_dpi` not found | `overlay.rs:780` | `host::menu::shown_dpi`, from the same read as `shown_size` (the monitor's physical size against the window's, once a second) |
| `Host::upload_buffer` takes 1 argument | `overlay.rs:812` | `Host::upload_buffer_in(Pool::Upload, size)`, the pool-tagged entry point that exists (`host.rs:15921`) |

What was not missing, against the list one would guess from the port:

- **`copy`** is inside `overlay.rs` (the D3D12 `CopyTextureRegion` path, `mod copy`); it only needed the pool-tagged
  upload buffer above.
- **`host::present`** had no hook at all: nothing called `overlay::record`, `perf::frame` or `perf::presented`
  (`dlssfg.rs`, which did, is not compiled). The call site is the one in "Where it is drawn", and the present
  counts are taken next to `crate::smooth::presented`.
- **`pipeline`** exists (`made`, `making`, `compiling`, `precompile_progress`); only `host_counts` was missing.
- **`fresh_stats`** is the descriptor-table counters (`LEONIDA_FRESH_TABLE_STATS`) and this overlay never read it.
- **`dlss` / `rr`** are untouched: the upscaler row reads the facts the F3 panel already collects, and the
  bracket rate uses `fg::shown_per_frame`.

And two dead figures, not errors:

- **GPU busy / MB copied per frame**: `overlay/perf.rs`'s `second()` read a meter that kept the card's busy share
  and the bytes a frame copied. This tree's `host::Meter` keeps the frame rate, the frame time and the draws only
  (`host.rs:16610`), and `copystat`'s copy figures are `diagnostics` only. The row is gone rather than shown
  wrong; a meter that keeps those two numbers would bring it back with one call per second.
- **`dlssfg::generated_each`**: `dlssfg.rs`, `fsrfg.rs` and `ffx.rs` are in the tree but not declared
  (`lib.rs` has `mod fg` instead), so they are not compiled. `overlay/perf.rs`'s bracket rate now counts what
  `fg::shown_per_frame` says each present shows.

## What is still not wired

The middle panel (`overlay::show` / `hide`) is the settings menu `leonida_hle::settings` draws; that module is in
the tree but not called by the app (`leonida-hle/src/lib.rs:36`, `#[allow(dead_code)]`), so nothing shows it. The
real `overlay` now compiles and draws it, so wiring that menu is a call away, but the port's own menu
(`host/menu.rs`, F1) is the one players have, and it paints itself. That is a separate lot.

## To check in game

None of this was run on a card here:

- that the panel appears with `LEONIDA_HUD=1` and F7, at the right size at 100 %, 125 % and 150 % DPI (the
  corner's scale is the monitor's DPI against the window's size);
- that its copy lands in the right place with bars (`LEONIDA_ASPECT`) and with `LEONIDA_HUD_AFTER_FG` (the
  frame generation layer) — the record path is the F1 menu's and F3's, which do work, but it has not been seen
  through frame generation;
- the first frame of a resize, and a present refused by the swap chain, with the panel shown;
- the cost: hidden, one key query and one atomic a present; shown, the worker rasterizes and uploads four times a
  second (the F1 menu's painter logs its own cost: `paint_ms`);
- that `LEONIDA_HUD=0` (or unset) draws nothing at all, including the top banner while pipelines compile.
