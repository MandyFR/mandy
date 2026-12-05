//! Leonida: the Series X output at 1440 lines in another shape than 16:9 (`LEONIDA_OUTPUT_ASPECT=16:9|16:10|21:9|32:9|4:3`).
//! Off by default: unset or empty changes nothing.
//!
//! After Darner (TrustNo1/Darner, GPL-3.0-or-later) #143 (merge 1cbf922, `apps/darner/src/native_1440p.rs`
//! `for_aspect`, `display_mode`, `render_1080p_size`, `heap_budget.rs` `wide_scene`, `play.rs`/`run.rs`: a Series X
//! choice). What their runs found, kept here as the rules:
//! - the title draws a picture of the output's shape by itself (no field-of-view patch): its camera follows the output
//!   size, which comes from its video settings. The loader writes the Series S preset's three settings into them
//!   each time they are stored (legacy UI flag 1, legacy UI size 3840x2160, and the output size), as
//!   `LEONIDA_SERIES_S_OUTPUT` does (`hooks.rs`, `settings_cave_code`);
//! - the UI pool (`mov ecx` at 0x247ad4a) then holds two 3840x2160 legacy UI surfaces and two targets of the output's
//!   size, with less than 0x1FFFFF of it left over (the title's check, `int3` at 0x247af2d);
//! - the title takes its display size (window, UI targets, upscaler output) from the mode of its list that matches
//!   the output, else the nearest 16:9 one: an output it does not list is put in place of its SDR mode (0x615c100) and
//!   reported as the console's display mode ([`display_mode`]);
//! - a scene of more pixels than 2560x1440 needs a larger render-target heap and scene pool ([`wide_scene`]). The
//!   scene pool can only grow with its unit array moved to a new section (Darner's `relocate_unit_array`), which is
//!   not ported: the scene is held to what the stock budgets hold ([`scene`]) unless a render scale is asked for.
//!
//! This file only decides; nothing here touches the image. Not run in game here yet.

use std::sync::OnceLock;

/// The switch: `16:9`, `16:10`, `21:9`, `32:9` or `4:3`, the shape of the Series X output at 1440 lines (Darner #143's
/// F1 ASPECT RATIO); unset or empty: the game's own 3840x2160 output. Series S refuses it.
pub const ENV: &str = "LEONIDA_OUTPUT_ASPECT";

/// The console's 1440p output, 16:9.
pub const DEFAULT: (u32, u32) = (2560, 1440);

/// The output size for a value of [`ENV`]: the shape at 1440 lines. 21:9 is 3440x1440, the size of nearly every
/// 21:9 monitor (43:18). Empty or unknown values: `None`. Darner's `for_aspect`.
pub fn for_aspect(value: &str) -> Option<(u32, u32)> {
    match value.trim() {
        "16:9" => Some(DEFAULT),
        "16:10" => Some((2304, 1440)),
        "21:9" => Some((3440, 1440)),
        "32:9" => Some((5120, 1440)),
        "4:3" => Some((1920, 1440)),
        _ => None,
    }
}

/// The display mode the console reports to the title, `WxH` (read by `leonida-gpu`'s `dxgi.rs`): set to the output
/// when the SDR mode row is (`apps/leonida/src/run.rs`).
pub const DISPLAY_MODE_ENV: &str = "LEONIDA_DISPLAY_MODE";

/// The output size written into the title, `WxH`, for leonida-gpu's composer (`compose.rs`), which centres the
/// title's 16:9 interface plane at its own shape in an output of another shape: set by `apps/leonida/src/run.rs` once
/// [`applied`], taken away otherwise, so a value left in the environment does nothing. Darner #143's
/// `DARNER_NATIVE_OUTPUT`.
pub const OUTPUT_SIZE_ENV: &str = "LEONIDA_OUTPUT_ASPECT_SIZE";

/// The sizes of the title's mode list (`.rdata` 0x615c0c0, 16 bytes a row): four 16:9 sizes, then the SDR mode.
pub const LISTED_MODES: [(u32, u32); 5] = [(1280, 720), (1664, 936), (1920, 1080), (2560, 1440), (3840, 2160)];

/// The mode listed in place of the SDR mode (3840x2160) for `output`, if one is needed. The title picks the listed
/// mode of the output's size, else the nearest by width plus height difference (0x2475c50): with the stock list a
/// 3440x1440 output gets a 2560x1440 window, UI targets and upscaler while the scene is 3440 wide (a seam at 74% of
/// the width). An output the title lists already (2560x1440 among them) needs nothing. Darner's `display_mode`.
pub fn display_mode(output: (u32, u32)) -> Option<(u32, u32)> {
    (!LISTED_MODES.contains(&output)).then_some(output)
}

/// A scene of 1080 lines at the output's shape: three quarters of it each way, whatever its shape (the title scales
/// both sides by one factor). Darner's `render_1080p_size`.
pub fn render_1080p_size(output: (u32, u32)) -> (u32, u32) {
    let width = (u64::from(output.0) * 1080 + u64::from(output.1) / 2) / u64::from(output.1.max(1));
    (width as u32, 1080)
}

/// The scene at the title's stock Series X scale, 2/3 of the output each way.
fn stock_scene(output: (u32, u32)) -> (u32, u32) {
    let third = |v: u32| ((u64::from(v) * 2 + 1) / 3) as u32;
    (third(output.0), third(output.1))
}

/// The render-target heap and scene pool (MB) a Series X scene of `scene`'s size needs when it has more pixels than
/// the console's 2560x1440; `None` when the stock ones (2199 MB, 710 MB) do. Darner's measurements (retail build,
/// DLSS off, RTX 4090): 3440x1440 stopped with the stock budgets, ran with 2600/1000 and 3000/1000, stopped with
/// 3000/850 (the scene pool's `int3`); 5120x1440 ran with 8000/1600. Darner's `wide_scene`.
pub fn wide_scene(scene: (u32, u32)) -> Option<(u32, u32)> {
    let pixels = u64::from(scene.0) * u64::from(scene.1);
    if pixels <= 2560 * 1440 {
        None
    } else if pixels <= 3440 * 1440 {
        Some((3200, 1100))
    } else {
        Some((8000, 1600))
    }
}

/// The scene the aspect draws when no render scale is asked for: the output itself (Darner's native 1440p) when the
/// stock budgets hold it, else 1080 lines at its shape (Darner's `render_1080p`), else the stock 2/3. 16:9, 16:10 and
/// 4:3 get their output; 21:9 gets 2580x1080; 32:9 gets 3413x960. The larger budgets 21:9 and 32:9 need at 1440
/// lines include a larger scene pool, which needs Darner's unit-array relocation (not ported).
pub fn scene(output: (u32, u32)) -> (u32, u32) {
    [output, render_1080p_size(output)]
        .into_iter()
        .find(|s| wide_scene(*s).is_none())
        .unwrap_or_else(|| stock_scene(output))
}

/// The title's temporal scene scale (the own upscaler's minimum, 0x28f1e7e) for `scene` at `output`: by the height,
/// as Darner writes it.
pub fn temporal_scale(output: (u32, u32), scene: (u32, u32)) -> f32 {
    scene.1 as f32 / output.1.max(1) as f32
}

/// The scene at `scale` of `output`, each side rounded.
pub fn scene_at(output: (u32, u32), scale: f32) -> (u32, u32) {
    let at = |v: u32| (v as f32 * scale).round() as u32;
    (at(output.0), at(output.1))
}

/// The highest scale the title renders at on Series X: a pinned one (the render-scale lever, or the aspect's own);
/// through the FidelityFX path, which loads 1.0 off Series S unless pinned, 1.0; else the own upscaler's minimum
/// (the lowest-scale lever), whose maximum off Series S is the larger of it and the stock 2/3.
pub fn highest_scale(pinned: Option<f32>, min: Option<f32>, fsr_path: bool) -> f32 {
    pinned.unwrap_or_else(|| if fsr_path { 1.0 } else { min.unwrap_or(2.0 / 3.0).max(2.0 / 3.0) })
}

/// What the budgets come to for a scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Budgets {
    /// The stock render-target heap and scene pool hold it.
    Stock,
    /// A 21:9-class scene: the render-target heap is grown to `heap_mb` in place. The scene pool (`pool_mb` needed)
    /// stays 710 MB: it grows only with its unit array moved (not ported), so the title may stop at its pool check.
    Heap { heap_mb: u32, pool_mb: u32 },
    /// A 32:9-class scene: the 16:9 budgets are kept (its heap and pool need the unit-array relocation, not ported).
    Kept { heap_mb: u32, pool_mb: u32 },
}

/// The largest render-target heap this step writes: the 21:9 one.
pub const MOST_HEAP_MB: u32 = 3200;

/// The budgets for a Series X `scene` ([`wide_scene`]): up to 21:9 the heap is grown, beyond it nothing is.
pub fn budgets(scene: (u32, u32)) -> Budgets {
    match wide_scene(scene) {
        None => Budgets::Stock,
        Some((heap_mb, pool_mb)) if heap_mb <= MOST_HEAP_MB => Budgets::Heap { heap_mb, pool_mb },
        Some((heap_mb, pool_mb)) => Budgets::Kept { heap_mb, pool_mb },
    }
}

/// What [`ENV`] comes to for one start.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// Not asked for: the game's own output.
    Off,
    /// Applied, if the image's places hold what is expected (`hooks.rs`): the output size.
    On((u32, u32)),
    /// Asked for but left out; nothing changes. Why, in a sentence.
    Refused(String),
}

/// What [`ENV`]'s value `asked` comes to: on the Series X profile only. A value left from Series X would size the
/// Series S UI targets for another width than its UI pool and stop the title at start (Darner's `run.rs`).
pub fn plan(asked: Option<&str>, series_s: bool) -> Plan {
    let Some(text) = asked.filter(|t| !t.trim().is_empty()) else {
        return Plan::Off;
    };
    let Some(output) = for_aspect(text) else {
        return Plan::Refused(format!("{ENV}={} wants 16:9, 16:10, 21:9, 32:9 or 4:3; nothing changed", text.trim()));
    };
    if series_s {
        return Plan::Refused(format!("{ENV} is a Series X choice (Series S has LEONIDA_SERIES_S_OUTPUT); nothing changed"));
    }
    Plan::On(output)
}

static ASKED: OnceLock<(u32, u32)> = OnceLock::new();
static APPLIED: OnceLock<(u32, u32)> = OnceLock::new();

/// Hands a [`Plan::On`] output to the loader's patches; before the title's image is mapped.
pub fn ask(output: (u32, u32)) {
    let _ = ASKED.set(output);
}

/// The output [`ask`] was given, if any.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn asked() -> Option<(u32, u32)> {
    ASKED.get().copied()
}

/// Records that the output's patches were written (`hooks.rs`).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn set_applied(output: (u32, u32)) {
    let _ = APPLIED.set(output);
}

/// The output written into the title, if its patches all applied: the display mode to report follows it
/// ([`display_mode`]).
pub fn applied() -> Option<(u32, u32)> {
    APPLIED.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes the title's mode list can hold (`hooks.rs`' `parse_output` range).
    fn usable((w, h): (u32, u32)) -> bool {
        (1280..=7680).contains(&w) && (720..=4320).contains(&h) && w % 8 == 0 && h % 8 == 0
    }

    #[test]
    fn each_aspect_is_its_shape_at_1440_lines() {
        for (value, size) in [
            ("16:9", (2560, 1440)),
            ("16:10", (2304, 1440)),
            ("21:9", (3440, 1440)),
            ("32:9", (5120, 1440)),
            ("4:3", (1920, 1440)),
        ] {
            assert_eq!(for_aspect(value), Some(size));
            assert!(usable(size), "{value}");
            assert_eq!(size.1, 1440);
        }
        assert_eq!(for_aspect(" 21:9 "), Some((3440, 1440)));
        for value in ["", "auto", "48:9", "16x9"] {
            assert_eq!(for_aspect(value), None, "{value}");
        }
    }

    #[test]
    fn render_1080p_keeps_the_output_shape() {
        assert_eq!(render_1080p_size(DEFAULT), (1920, 1080));
        assert_eq!(render_1080p_size((3440, 1440)), (2580, 1080));
        assert_eq!(render_1080p_size((5120, 1440)), (3840, 1080));
        assert_eq!(render_1080p_size((2304, 1440)), (1728, 1080));
        assert_eq!(render_1080p_size((1920, 1440)), (1440, 1080));
        assert_eq!(render_1080p_size((3840, 2160)), (1920, 1080));
    }

    /// The title's pick from its mode list (0x2475c50) for an output setting, as [`display_mode`] describes it: the
    /// listed mode of that size, else the nearest by width plus height difference.
    fn picked(listed: &[(u32, u32)], output: (u32, u32)) -> (u32, u32) {
        if listed.contains(&output) {
            return output;
        }
        *listed.iter().min_by_key(|(w, h)| w.abs_diff(output.0) + h.abs_diff(output.1)).unwrap()
    }

    /// The list the patched image gives the title for `output`.
    fn listed_for(output: (u32, u32)) -> [(u32, u32); 5] {
        let mut listed = LISTED_MODES;
        if let Some(mode) = display_mode(output) {
            listed[4] = mode;
        }
        listed
    }

    #[test]
    fn the_display_size_is_the_output_at_every_shape() {
        // With the stock list: what Darner's reports saw at 3440x1440, 5120x1440 and 2560x1080.
        assert_eq!(picked(&LISTED_MODES, (3440, 1440)), (2560, 1440));
        assert_eq!(picked(&LISTED_MODES, (5120, 1440)), (3840, 2160));
        assert_eq!(picked(&LISTED_MODES, (2560, 1080)), (2560, 1440));
        // The listed sizes, 16:9 among them, keep the stock list.
        for output in LISTED_MODES {
            assert_eq!(display_mode(output), None);
            assert_eq!(picked(&listed_for(output), output), output);
        }
        // Every shape the switch asks for is listed as itself, so the title's display size is the output.
        for value in ["16:9", "16:10", "21:9", "32:9", "4:3"] {
            let output = for_aspect(value).unwrap();
            if output != DEFAULT {
                assert_eq!(display_mode(output), Some(output), "{value}");
            }
            assert_eq!(picked(&listed_for(output), output), output, "{value}");
        }
    }

    #[test]
    fn a_wider_scene_gets_the_budgets_it_needs() {
        // The console's 1440p and the narrower shapes: the stock budgets.
        for scene in [(2560, 1440), (2304, 1440), (1920, 1440), (2580, 1080), (1920, 1080)] {
            assert_eq!(wide_scene(scene), None, "{scene:?}");
            assert_eq!(budgets(scene), Budgets::Stock, "{scene:?}");
        }
        assert_eq!(wide_scene((3440, 1440)), Some((3200, 1100)));
        assert_eq!(wide_scene((5120, 1440)), Some((8000, 1600)));
        // Both bigger than the stock ones (2199 MB, 0x2c60 units of 64 KiB) and inside what Darner's switches accept.
        for (heap, pool) in [wide_scene((3440, 1440)).unwrap(), wide_scene((5120, 1440)).unwrap()] {
            assert!(heap > 2199 && heap <= 24 * 1024);
            assert!(pool * 16 > 0x2c60 && pool * 16 <= 0xffff);
        }
        // Up to 21:9 the heap is grown here; 32:9 keeps the 16:9 budgets.
        assert_eq!(budgets((3440, 1440)), Budgets::Heap { heap_mb: 3200, pool_mb: 1100 });
        assert_eq!(budgets((3840, 1080)), Budgets::Heap { heap_mb: 3200, pool_mb: 1100 });
        assert_eq!(budgets((5120, 1440)), Budgets::Kept { heap_mb: 8000, pool_mb: 1600 });
    }

    /// Without a render scale asked for, every shape's scene fits the stock budgets: the output where it can, else
    /// 1080 lines, else the stock 2/3; the temporal scale is that scene's height over the output's.
    #[test]
    fn the_scene_of_each_shape_fits_the_stock_budgets() {
        for (value, scene_size, scale) in [
            ("16:9", (2560, 1440), 1.0),
            ("16:10", (2304, 1440), 1.0),
            ("4:3", (1920, 1440), 1.0),
            ("21:9", (2580, 1080), 0.75),
            ("32:9", (3413, 960), 2.0 / 3.0),
        ] {
            let output = for_aspect(value).unwrap();
            assert_eq!(scene(output), scene_size, "{value}");
            assert_eq!(budgets(scene(output)), Budgets::Stock, "{value}");
            assert!((temporal_scale(output, scene(output)) - scale).abs() < 1e-6, "{value}");
            // The title scales both sides by the one factor: the scene at that scale is the same, within a pixel.
            let at = scene_at(output, temporal_scale(output, scene(output)));
            assert!(at.0.abs_diff(scene_size.0) <= 1 && at.1 == scene_size.1, "{value}: {at:?}");
        }
    }

    #[test]
    fn the_highest_scale_follows_what_pins_it() {
        assert_eq!(highest_scale(Some(0.5), Some(1.0), true), 0.5);
        // The FidelityFX path loads 1.0 off Series S.
        assert_eq!(highest_scale(None, Some(0.5), true), 1.0);
        // The own upscaler: the larger of its minimum and the stock 2/3.
        assert_eq!(highest_scale(None, Some(0.8), false), 0.8);
        assert_eq!(highest_scale(None, Some(0.5), false), 2.0 / 3.0);
        assert_eq!(highest_scale(None, None, false), 2.0 / 3.0);
        // A pinned 1.0 at 21:9 is a scene the stock scene pool does not hold.
        assert!(matches!(budgets(scene_at((3440, 1440), highest_scale(Some(1.0), None, false))), Budgets::Heap { .. }));
    }

    #[test]
    fn the_aspect_ratio_is_a_series_x_choice() {
        assert_eq!(plan(Some("21:9"), false), Plan::On((3440, 1440)));
        assert_eq!(plan(Some(" 4:3 "), false), Plan::On((1920, 1440)));
        // Left from Series X: not used on Series S (its UI pool is sized for 16:9).
        let Plan::Refused(why) = plan(Some("21:9"), true) else { panic!() };
        assert!(why.contains(ENV) && why.contains("Series X"), "{why}");
        // Off unless a shape is asked for; an unknown one is refused, not guessed.
        for off in [None, Some(""), Some("  ")] {
            assert_eq!(plan(off, false), Plan::Off, "{off:?}");
            assert_eq!(plan(off, true), Plan::Off, "{off:?}");
        }
        assert!(matches!(plan(Some("auto"), false), Plan::Refused(why) if why.contains(ENV)));
    }
}
