# Ultrawide (21:9, 32:9)

How the output size goes from the window to the title and back to the screen, and what the opt-in ultrawide settings
change. **Measured** means a run, a test or the code shows it (file:line quoted, line numbers as of this note);
**hypothesis** means nobody has checked it yet.

> **Status on `main`:** The C++ `runtime/` changes described in the first two sections below were written against an
> unmerged `runtime/` branch (`aspect_fit.h`, `display_mode.h`, `display_profile.h` are not in `runtime/` on `main`).
> The Rust `d3d12/` implementation in [The D3D12 runtime (`d3d12/`)](#the-d3d12-runtime-d3d12) below is on `main`.

## Settings

| variable | default | what it changes |
|---|---|---|
| `LEONIDA_ASPECT` | unset | `21:9`, `32:9`, `43:18`, any `W:H` or decimal from 1 to 4, or `auto` (the primary monitor's shape). The display mode the console output reports is widened to that aspect at the same height, and so is the title's window. `off`, `none` or empty: unset. |
| `LEONIDA_PRESENT_SCALE` | `stretch`, or `fit` with `LEONIDA_ASPECT` | `fit`: a frame whose shape is not the window's keeps its aspect, centred, with black bars beside it (pillarbox) or above and below (letterbox). A frame of the window's shape fills it. `stretch`: the frame fills the window, as before. |

On that unmerged `runtime/` branch, `scripts/play.ps1 -Aspect 21:9` (and `-PresentScale fit|stretch`) set them, with
the arithmetic in `aspect_fit.h` and unit tests in `aspect_fit_test.cpp`.

| `LEONIDA_DISPLAY_MODE` | `LEONIDA_ASPECT` | the title is told |
|---|---|---|
| unset (3840x2160) | `21:9` | 5040x2160 |
| unset | `32:9` | 7680x2160 |
| `2560x1440` | `21:9` | 3360x1440 |
| `2560x1440` | `43:18` or `auto` on a 3440x1440 monitor | 3440x1440 |
| `2560x1440` | `32:9` | 5120x1440 |

## From window to title to present

1. **The display mode the title is told.** `rt::d3d12::title_display_mode()` (`runtime/shims/xbox_display.cpp:324`)
   answers the console output's slot 21 (`output_modes`, `:230`), its `GetDesc` desktop coordinates (`:178`),
   `GetDisplayModeList` (`:202`) and `FindClosestMatchingMode`. On that branch it read `LEONIDA_DISPLAY_MODE`
   (default 3840x2160, `display_mode.h`) and widened the result with `LEONIDA_ASPECT` (`title_aspect_ratio()`, `:294`).
   Measured (docs/port_status.md, "The title makes its window at 3840x2160"): the 1.0.2.1 title calls slot 21 just
   before its first `SetFrameIntervalX`, but its window and back buffers stay 3840x2160 whatever slot 21 reports.
   1920x1080 was tried at 60 and 120 Hz.
2. **The size the title renders at.** This size is compiled into the executable: the Series X SDR mode at RVA
   `0x0615c100` (`display_profile.h:46`), the scanout reservation, the temporal scene scale and the
   Settings viewport. `runtime/src/main.cpp:65-82` patches these when `LEONIDA_DISPLAY_MODE=2560x1440`. Every other
   output is refused (`display_profile.h:100`). Measured: with the SDR mode set to 1920x1080 the title still made
   2560x1440 buffers. `LEONIDA_ASPECT` does not change the executable.
3. **The window.** The title makes its own top-level window. `runtime/shims/title_window.cpp:36` (`fit`) shrinks it
   to the work area, keeping its shape. With `LEONIDA_ASPECT` it now widens the window first, keeping the height. When
   the title has no window, the runtime makes one at the first plane's size (`runtime/shims/xbox_window.cpp:496-509`),
   and that one is widened the same way.
4. **The swapchain** follows the window's client area: `currentExtent`, or the `GetClientRect` callback when the
   surface leaves it open (`runtime/src/vulkan_present.h:1401-1405`; the callback is in
   `runtime/shims/d3d12_vulkan_device.cpp`, `create_window_presenter`).
5. **The present.** `XboxPresentation::PresentX` (`runtime/shims/xbox_present.cpp`) sends a plain SDR plane to
   `VulkanPresenter::present` (`:326`). It sends a plane with a placement, a filter, HDR10 or an overlay to
   `present_planes` (`:236`).
   - Before this change both paths stretched. The plain blit's destination was the whole swapchain image (`dstOffsets`
     0..extent). The composed planes' placements were fractions times the window size. A 16:9 frame in a 21:9 window
     was stretched by 1.31.
   - Now, with `Scaling::fit`, the plain blit clears the swapchain image to black and blits into `aspect::fit_box`
     (`vulkan_present.h:879-898`). The composed path puts every placement into the same box (`:991-1009`), and the
     pass already writes black outside plane 0 (`runtime/src/present_compose.comp:140`). The box comes from plane 0's
     source rectangle and placement (`aspect::content_aspect`): a 16:9 frame is pillarboxed and a frame of the window's
     shape fills it. Shapes that differ by less than a pixel fill the window.
   - The default stays `stretch` when `LEONIDA_ASPECT` is unset, so the existing present tests are unchanged. One of
     them, `xbox_present_test`, checks that a half-width source rectangle is stretched over the window.

## What is known and what is not

- Measured (unit test only): the parsers, the widened modes in the table above, and the pillarbox and letterbox
  boxes. `aspect_fit_test` passes on Windows with MSVC.
- Not yet run on a GPU: the fit blit and the fit compose. Neither has been checked on swapchain pixels yet. A
  `xbox_present_test` case with `set_scaling(fit)` in a 21:9 window would cover both.
- Hypothesis: the title keeps rendering 16:9 under `LEONIDA_ASPECT`, because its frame size is the compiled SDR mode
  (item 2). In that case the visible result is a wide window with a pillarboxed 16:9 frame: correct, but not yet
  "ultrawide".
- Unmeasured, needs the game running:
  - whether the title reads slot 21's width anywhere: camera aspect or FOV, HUD anchoring, the Settings screen's
    resolution list;
  - whether extending `display_profile.h` to a wide SDR mode (for example 3440x1440, with the scanout reservation
    from `scanout_pool_bytes`) makes the title render wide. 1920x1080 did not take (it gave 2560x1440), which
    suggests that the title clamps or picks from a list. A wide mode may be refused the same way;
  - if it does render wide: whether the projection follows the back buffer's aspect (Hor+) or is fixed at 16:9
    (vertical stretch or crop), and whether the HUD and menus stay in the centre 16:9. Any of these may need a patch
    of its own later.
- Not covered: exclusive full-screen and monitor mode changes. The window stays a desktop window.

## The D3D12 runtime (`d3d12/`)

The same two settings, read by the D3D12 runtime's own code. Nothing of this section has run in the game yet
(2026-11-27: the offline checks are named with each item).

| variable | where | what it does |
|---|---|---|
| `LEONIDA_ASPECT` | `d3d12/crates/leonida-hle/src/modules/lifecycle.rs` (`fit`), `leonida-gpu/src/aspect.rs` | the window the title asks for (3840x2160) is made in that shape at the same height (5040x2160 for `21:9`, 7680x2160 for `32:9`), then fitted to the screen as before. `auto`: the primary monitor's shape. |
| `LEONIDA_PRESENT_SCALE` | `leonida-gpu/src/host.rs` (`present_planes`), `aspect.rs` (`frame`) | `fit`: in a window of another shape the swap chain becomes a frame of the window's shape at the picture's height (or width), cleared to black, with the picture copied unscaled into its middle. `stretch`: the swap chain is the picture and the window stretches it, as before. Unset: `fit` with `LEONIDA_ASPECT`, else `stretch`. |

`scripts/play-d3d12.ps1 -Aspect 21:9 [-PresentScale fit|stretch]` sets them; the F1 menu has WINDOW SHAPE (next start)
and PICTURE IN ANOTHER SHAPE (live). With neither set nothing changes: the frame of a 16:9 window is the picture itself
and the present is the same `CopyResource` as before (`aspect::frame`, unit-tested: `cargo test -p leonida-gpu aspect::`).

- With `fit`, the window's client area is looked at every present; the buffers are made again when its shape changes
  by more than one part in a hundred. The F1 menu, the frame-rate line and the trainer menu are laid over the whole
  frame, bars included.
- With DLSS frame generation on, the generator is told where the picture is in the back buffer (a
  `kBufferTypeBackbuffer` tag with only an extent, `fg.rs`). Hypothesis: it then interpolates inside the bars only;
  not run.
- The title still draws 16:9: this is the honest fallback, not ultrawide.

### What a real ultrawide needs, and what is known of it

Read from the 1.0.2.1 executable (offsets are RVAs; none of this is measured in a run):

- **The output size** is the largest row of the title's mode table (`.rdata` 0x615c0c0 to 0x615c100: 1280x720,
  1664x936, 1920x1080, 2560x1440, 3840x2160, each with 60 and 1). The function at 0x5a38910 copies the rows into the
  output's mode list; two functions (0x314e740, 0x231eb10) ask that list for the mode closest to 3840x2160 and take
  the output for 4K when both of its sides are at least that. A row of 5040x2160 or 7680x2160 passes both; 3440x1440
  does not, as 2560x1440 does not.
- **The check `LEONIDA_OUTPUT_1440` tripped** (0x247af2d) is in the function at 0x247ad10 that makes the scanout
  buffers inside a reservation: `mov ecx, 0x4000000` at 0x247ad4a off Series S, and what is left of it afterwards has
  to be under 2 MiB. 0x4000000 is two RGBA8 surfaces of 3840x2160 in 64 KiB tiles of 128x128 texels, rounded up to
  2 MiB; the same sum for another size is `scanout_pool_bytes` in `leonida-loader/src/hooks.rs` (0x1E00000 for
  2560x1440, 0x5600000 for 5040x2160).
- **The Settings screen's viewport** reads a 3840x2160 pair of its own (the load at 0x58048d4).
- **The render size** follows the output: the function at 0x1de4030 takes the output's width and height from its
  settings object, stores them for the upscaler and asks the upscaler chosen for the smallest and largest render size
  (0x7e92f0, the upscaler's slots 10 and 11). The FidelityFX upscaler is made with those sizes, so DLSS, which takes
  its place, would get a wide input and a wide output.
- **Shapes**: the executable has a table of eight (0x654fc80: 16:9, 16:10, 4:3, 7:3, 17:9, 5:4, 3:2, 5:3) and a
  function (0x3ddc350) that gives the one nearest to a ratio. 21:9 is there as 7:3; 32:9 is not, and would be taken
  for 7:3 by whatever uses that function. The constant 16/9 at 0x615a1c0 is loaded by at least seven more
  instructions (0x73c7a7, 0x19148bc, 0x28c07bd, 0x3108ddd, 0x32be281, 0x3b6c5f5, 0x4163240), none of them read yet.

On Series X, `LEONIDA_OUTPUT=1920x1080` and `LEONIDA_OUTPUT=2560x1440` request the selected output and a
3840x2160 legacy UI layout in the title's settings. The title uses its stock display modes and Settings preview
viewport. Its UI pool holds two 4K legacy surfaces and two targets at the output size. `LEONIDA_OUTPUT_1440=1`
selects the 1440p profile. The 3840x2160 output uses the stock Series X settings. The reduced-output profiles
follow VIctory's `native_1440p.rs`.

Other non-stock sizes through `LEONIDA_OUTPUT=WIDTHxHEIGHT` remain experimental. They change the 3840x2160 row,
the reservation that fits it and the Settings viewport pointed at the row. A unit test checks the bytes these
changes expect against the 1.0.2.1 executable (`LEONIDA_GAME_DIR`).

The output size is now `LEONIDA_RESOLUTION` (`d3d12/crates/leonida-loader/src/resolution.rs`): unset or `auto` it
is the player's screen (the largest size the loader writes that fits in it, 3440x1440 on an ultrawide one), `native`
the console's own, a size set by hand wins; an older switch set by hand (`LEONIDA_OUTPUT`, `LEONIDA_OUTPUT_1440`,
`LEONIDA_OUTPUT_ASPECT`) keeps its own recipe over auto. play-nvidia.ps1 no longer sets `LEONIDA_OUTPUT` itself.

What blocks calling it ultrawide, each needing a run:

1. Whether the title takes a wide row as its output at all. With 1920x1080 in the row it made a 2560x1440 window
   (docs above), so it picks from the list by a rule that is not read yet; the 4K checks alone do not say which mode
   it presents.
2. Whether the scanout reservation sum holds for a wide size (the surfaces' count and format are read from globals
   in that function; the sum is known right for 3840x2160 only). If it does not, the title stops at 0x247af2d a second
   after its window comes up, as it did with `LEONIDA_OUTPUT_1440`.
3. Whether the camera's projection follows the output's shape (a wider view) or stays 16:9 (a stretched picture), and
   what the loads of 16/9 named above are for.
4. Where the HUD, the menus and the subtitles anchor in a wide output (the shape table suggests 21:9 layouts exist).
5. The cost: 5040x2160 is 31% more pixels than 3840x2160 at the same render scale, on a frame that is GPU-bound.

To try it: `scripts/play-d3d12.ps1 -Game <folder> -Aspect 21:9 -More @{LEONIDA_OUTPUT='5040x2160'}`. The log says
`hook applied` three times (`output: ...`), then either the swap chain's size (`presenting to a window`, 5040x2160:
the title took the row) or the title's stop at its check. With a wide output the frame of a 21:9 window is the
picture, so no bars are drawn.

### `LEONIDA_OUTPUT_ASPECT`: the Series X output at 1440 lines in another shape

After Darner (TrustNo1/Darner, GPL-3.0-or-later) #143 (merge 1cbf922), whose runs found that the title draws a wider
view by itself once its output size and display size agree: no field-of-view patch. Off by default; unset or empty
changes nothing. Series X only: on Series S it is refused with a line in the log. Not run in game here yet.

| value | output | scene without a render scale asked for | budgets |
|---|---|---|---|
| `16:9` | 2560x1440 (listed by the title: the mode row stays) | 2560x1440 | stock |
| `16:10` | 2304x1440 | 2304x1440 | stock |
| `4:3` | 1920x1440 | 1920x1440 | stock |
| `21:9` | 3440x1440 | 2580x1080 (1080 lines at the output's shape) | stock |
| `32:9` | 5120x1440 | 3413x960 (the title's own 2/3) | stock |

What the loader writes (`d3d12/crates/leonida-loader/src/hooks.rs`, `output_aspect_patches`; the decisions are pure
functions in `output_aspect.rs`), all or none, each place checked against its stock value first:

- the settings code in the padding at 0x55ff285 and the store's jump to it (0x1d70b98, checked by Darner's hash), as
  `LEONIDA_SERIES_S_OUTPUT` already does: legacy UI flag 1, legacy UI size 3840x2160, and the output size;
- the UI pool, `mov ecx` at 0x247ad4a: two 3840x2160 legacy surfaces and two targets of the output, rounded to 2 MiB,
  so less than 0x1FFFFF is left over. This is what `LEONIDA_OUTPUT` missed: its pool held two output surfaces only,
  with no legacy flag, and tripped the check at 0x247af2d;
- the SDR mode row at 0x615c100, replaced by the output only when the title does not list it (every shape but 16:9).
  The console then reports it as its display mode (`LEONIDA_DISPLAY_MODE`, set by `apps/leonida/src/run.rs`), so the
  title's window, UI targets and upscaler are the output's size. With the stock row a 3440x1440 output got a
  2560x1440 window and upscaler (a seam at 74% of the width in Darner's reports);
- the temporal scene scale at 0x28f1e7e, through the render-scale lever: the scene's height over the output's.

Precedence: `LEONIDA_OUTPUT_ASPECT` wins over `LEONIDA_OUTPUT` and `LEONIDA_OUTPUT_1440`, which are left out (logged).
`LEONIDA_RENDER_SCALE` or `LEONIDA_RENDER_SCALE_MIN`, when set, decide the scene in place of the table above.
`LEONIDA_DISPLAY_MODE` is replaced by the output when the row is (logged).

Budgets. A scene of more pixels than 2560x1440 needs a larger render-target heap and scene pool (Darner's
`wide_scene`: 3200 MB / 1100 MB up to 3440x1440, 8000 MB / 1600 MB above). The scene pool grows only with its array of
units moved to a new section (Darner's `relocate_unit_array`), which is not ported. So without a render scale asked
for, every shape gets a scene the stock budgets hold (table above). With a render scale that makes the scene wider:
up to the 21:9 class the render-target heap is grown to 3200 MB (and the heap table's total with it) while the scene
pool stays 710 MB, so the title may stop at its pool check (0x2473e88); above it (32:9 at 1080 lines or more) the
16:9 budgets are kept. Both are logged.

The interface. With the legacy UI flag set the title presents its interface as a 3840x2160 plane of its own over the
output-sized scene, and the composer (`d3d12/crates/leonida-gpu/src/compose.rs`) put it over the whole picture,
stretched. Once the loader has written the aspect, `apps/leonida/src/run.rs` sets `LEONIDA_OUTPUT_ASPECT_SIZE` to the
output size (and removes a value left over otherwise); with a shape other than 16:9 the composer then puts the 16:9
plane in the middle at its own shape: the full height in a wider output (21:9: 440 pixels each side at 3440x1440),
the full width in a taller one (16:10, 4:3), the scene showing beside it (Darner's
`Placement::center_legacy_ui`). The place is compiled into a second pixel program (`OVER_BOX`), made once at the
first present that needs it; the root signature and the stock program are unchanged, so with the switch off or at
16:9 the composer is byte for byte the one it was. Frame generation is not affected: with two planes DLSS-G is given
no interface plane and FSR 3 the scene plane only (`host.rs` `present_planes`, `fg.rs` `present_start`).

Not in this step (Darner has them; each needs its own port): removing the cinema bars and the menu sides, the F1 menu
row, the Streamline UI tag (Mandy tags no interface plane yet), and the frontend viewport by the output's size
(Mandy's `draw.rs` does not have Darner's 2560x1440 legacy-canvas viewport fix it builds on).
