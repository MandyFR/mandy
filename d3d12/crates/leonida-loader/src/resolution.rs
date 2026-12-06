//! Leonida: the title's output size on either console (`LEONIDA_RESOLUTION=<width>x<height>`), with any upscaler.
//! Off by default: unset, the console's own output (1920x1080 on Series S, 3840x2160 on Series X).
//!
//! What it writes, all or none (`hooks.rs`, `resolution_patches`):
//! - the asked size into the title's video settings each time they are stored (the output size at +0x654/+0x658 of
//!   the settings collection, the legacy UI flag at +0x638 and its 3840x2160 size at +0x63c), through the same
//!   settings code the Series S output and the Series X output aspect use (`settings_cave_code`);
//! - the UI pool of the console the title runs as (Series S: `mov eax` at 0x247ad45, Series X: `mov ecx` at 0x247ad4a)
//!   sized for two 3840x2160 legacy UI surfaces and two UI targets of the output, rounded up to 2 MiB ([`ui_pool`]):
//!   the title checks at 0x247af2d that less than 2 MiB of that pool is left over, so a size other than the console's
//!   own stops it at start unless the pool follows. Smaller outputs (1664x936, 1280x720) need a smaller pool too;
//! - the SDR mode row (3840x2160) for an output the title does not list (3440x1440 of [`SIZES`]): the title takes the
//!   listed mode nearest to its setting for its window and back buffers;
//! - on Series S, the other consoles' render-target pool and 64 KiB-page heap (`hooks.rs`' `SERIES_S_LARGER`) when
//!   the scene can be larger than Series S' 1280x720: at 3840x2160 with DLSS (found in runs: the title stopped at its
//!   own pool check on the title screen with the Series S budgets), and at any output above 1920x1080 without a DLSS
//!   scene pinned, since the title's own 2/3 of it is above 720 lines.
//!
//! - at 3440x1440, the title's temporal scene scale (0x28f1e7e, 2/3 as shipped) set to 1.0, as the other port's native
//!   ultrawide output does (its `ultrawide_output`, GPL-3.0-or-later):
//!   only when no scene scale is pinned or asked for (`LEONIDA_RENDER_SCALE`, `LEONIDA_RENDER_SCALE_MIN`), which write
//!   that float themselves ([`Output::full_temporal`]).
//!
//! The scene: on Series S with DLSS above 1920x1080 it is held to 1280x720 at most, as for the older
//! `LEONIDA_SERIES_S_OUTPUT` ([`crate::series_s_output::scene_scale`]); otherwise the render scale asked for, or the
//! title's own. `LEONIDA_SERIES_S_OUTPUT=1440|2160` stays as an alias of 2560x1440 and 3840x2160 here.
//!
//! This file only decides; nothing here touches the image. Not run in game yet.

use std::sync::OnceLock;

/// The switch: one of [`SIZES`] as `WIDTHxHEIGHT`; unset, empty or `native`: the console's own output.
pub const ENV: &str = "LEONIDA_RESOLUTION";

/// The native ultrawide output: the one size the title does not list ([`Output::mode_row`]), which also takes the
/// temporal scale of 1.0 ([`Output::full_temporal`]).
pub const ULTRAWIDE: (u32, u32) = (3440, 1440);

/// The sizes offered, largest first: the title's own mode list (1280x720 to 3840x2160) and 3440x1440.
pub const SIZES: [(u32, u32); 6] = [(3840, 2160), (3440, 1440), (2560, 1440), (1920, 1080), (1664, 936), (1280, 720)];

/// The console's own output: 1920x1080 on Series S, 3840x2160 on the others.
pub fn native(series_s: bool) -> (u32, u32) {
    if series_s { (1920, 1080) } else { (3840, 2160) }
}

/// The size `text` asks for: `Ok(None)` for the console's own, `Err` for a size not offered.
fn parse(text: &str) -> Result<Option<(u32, u32)>, ()> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("native") {
        return Ok(None);
    }
    let (w, h) = text.split_once(['x', 'X']).ok_or(())?;
    let size: (u32, u32) = (w.trim().parse().map_err(|_| ())?, h.trim().parse().map_err(|_| ())?);
    if SIZES.contains(&size) { Ok(Some(size)) } else { Err(()) }
}

/// `LEONIDA_SERIES_S_OUTPUT`'s value as a size of this switch: `1440` 2560x1440, `2160` 3840x2160; `Ok(None)` for the
/// game's own (unset, empty, `0`, `1080`).
fn from_series_s_output(text: &str) -> Result<Option<(u32, u32)>, ()> {
    match text.trim() {
        "" | "0" | "1080" => Ok(None),
        "1440" => Ok(Some((2560, 1440))),
        "2160" => Ok(Some((3840, 2160))),
        _ => Err(()),
    }
}

/// The bytes of one RGBA8 surface of `width` x `height` in the console's 64 KiB tiling (128x128 texels a tile).
fn tiled_surface_bytes((width, height): (u32, u32)) -> u64 {
    u64::from(width.div_ceil(128)) * u64::from(height.div_ceil(128)) * 65536
}

/// The UI pool for an output of `size` with the legacy UI flag set: two 3840x2160 legacy surfaces and two targets of
/// the output, together rounded up to 2 MiB. 0x5200000 at 1920x1080 (Series S' own), 0x5E00000 at 2560x1440,
/// 0x6A00000 at 3440x1440, 0x8000000 at 3840x2160, 0x4E00000 at 1664x936, 0x4800000 at 1280x720.
pub fn ui_pool(size: (u32, u32)) -> u32 {
    const TWO_MIB: u64 = 2 << 20;
    let bytes = 2 * tiled_surface_bytes((3840, 2160)) + 2 * tiled_surface_bytes(size);
    bytes.next_multiple_of(TWO_MIB) as u32
}

/// A size of [`ENV`] that applies: what the loader writes for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub width: u32,
    pub height: u32,
    /// The console the title runs as.
    pub series_s: bool,
    /// The scene scale pinned (Series S with DLSS above 1920x1080: the scene at most 1280x720); `None`: the render
    /// scale asked for, or the title's own.
    pub scale: Option<f32>,
    /// Series S: the other consoles' render-target pool and 64 KiB-page heap go with it.
    pub larger_budgets: bool,
    /// The SDR mode row is replaced by the output (a size the title does not list).
    pub mode_row: bool,
    /// [`ULTRAWIDE`]: the title's temporal scene scale is set from 2/3 to 1.0, as the other port's
    /// `ultrawide_output` does, with no scene scale pinned here. The loader leaves it out when a render scale is asked
    /// for (that scale is written to the same float).
    pub full_temporal: bool,
}

/// What [`ENV`] (or its alias) comes to for one start.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// Not asked for.
    Off,
    /// Asked for the console's own size: nothing to write.
    Native((u32, u32)),
    /// Applied, if the image's places hold what is expected (`hooks.rs`).
    On(Output),
    /// Asked for but left out; the console's own output stays. Why, in a sentence.
    Refused(String),
}

/// What [`ENV`]'s value `asked` (else `LEONIDA_SERIES_S_OUTPUT`'s, `alias`) comes to on the console `series_s`, with
/// the title's upscale made by DLSS (`dlss`: `LEONIDA_UPSCALE=dlss` in a build with DLSS) and not by the title's own
/// upscaler (`own_upscaler`), the render scale asked for being `render_scale` (`LEONIDA_RENDER_SCALE`).
pub fn plan(
    asked: Option<&str>,
    alias: Option<&str>,
    series_s: bool,
    dlss: bool,
    own_upscaler: bool,
    render_scale: Option<&str>,
) -> Plan {
    let asked = asked.filter(|t| !t.trim().is_empty());
    let size = match (asked, alias) {
        (Some(text), _) => match parse(text) {
            Ok(size) => size,
            Err(()) => {
                let offered: Vec<String> = SIZES.iter().map(|(w, h)| format!("{w}x{h}")).collect();
                return Plan::Refused(format!(
                    "{ENV}={} is not one of {} (or native); the console's own output stays",
                    text.trim(),
                    offered.join(", ")
                ));
            }
        },
        (None, Some(text)) => match from_series_s_output(text) {
            Ok(size) => size,
            Err(()) => {
                return Plan::Refused(format!(
                    "{}={} wants 1440 or 2160; the console's own output stays",
                    crate::series_s_output::ENV,
                    text.trim()
                ));
            }
        },
        (None, None) => None,
    };
    let Some(size) = size else { return Plan::Off };
    if size == native(series_s) {
        return Plan::Native(size);
    }
    let above = size.1 > native(series_s).1;
    // Series S with DLSS above its own output: the scene held to 1280x720 (`series_s_output`'s rule).
    let scale = (series_s && above && dlss && !own_upscaler)
        .then(|| crate::series_s_output::scene_scale(size, render_scale));
    let larger_budgets = series_s && above && (scale.is_none() || size.1 > 1440);
    Plan::On(Output {
        width: size.0,
        height: size.1,
        series_s,
        scale,
        larger_budgets,
        mode_row: crate::output_aspect::display_mode(size).is_some(),
        full_temporal: size == ULTRAWIDE && scale.is_none(),
    })
}

static ASKED: OnceLock<Output> = OnceLock::new();

/// Hands a [`Plan::On`] output to the loader's patches; before the title's image is mapped.
pub fn ask(output: Output) {
    let _ = ASKED.set(output);
}

/// The output [`ask`] was given, if any.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn asked() -> Option<Output> {
    ASKED.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sizes_offered_and_the_alias() {
        for (text, size) in [
            ("3840x2160", (3840, 2160)),
            (" 3440X1440 ", (3440, 1440)),
            ("2560x1440", (2560, 1440)),
            ("1920x1080", (1920, 1080)),
            ("1664x936", (1664, 936)),
            ("1280x720", (1280, 720)),
        ] {
            assert_eq!(parse(text), Ok(Some(size)), "{text}");
        }
        for native in ["", " ", "native", "Native"] {
            assert_eq!(parse(native), Ok(None));
        }
        for odd in ["4k", "2560", "5120x1440", "2560x1439", "x"] {
            assert_eq!(parse(odd), Err(()), "{odd}");
        }
        assert_eq!(from_series_s_output("1440"), Ok(Some((2560, 1440))));
        assert_eq!(from_series_s_output(" 2160 "), Ok(Some((3840, 2160))));
        for off in ["", "0", "1080"] {
            assert_eq!(from_series_s_output(off), Ok(None));
        }
        assert_eq!(from_series_s_output("4k"), Err(()));
    }

    #[test]
    fn the_ui_pool_for_each_size() {
        assert_eq!(ui_pool((1920, 1080)), 0x0520_0000, "82 MiB: Series S' own");
        assert_eq!(ui_pool((2560, 1440)), 0x05E0_0000, "94 MiB");
        assert_eq!(ui_pool((3840, 2160)), 0x0800_0000, "128 MiB");
        assert_eq!(ui_pool((3440, 1440)), 106 << 20);
        assert_eq!(ui_pool((1664, 936)), 0x04E0_0000, "78 MiB");
        assert_eq!(ui_pool((1280, 720)), 0x0480_0000, "72 MiB");
    }

    fn on(p: Plan) -> Output {
        match p {
            Plan::On(o) => o,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_console_own_size_writes_nothing() {
        assert_eq!(plan(None, None, true, true, false, None), Plan::Off);
        assert_eq!(plan(Some(""), Some(""), false, false, false, None), Plan::Off);
        assert_eq!(plan(Some("1920x1080"), None, true, false, false, None), Plan::Native((1920, 1080)));
        assert_eq!(plan(Some("3840x2160"), None, false, true, false, None), Plan::Native((3840, 2160)));
        assert!(matches!(plan(Some("4k"), None, true, true, false, None), Plan::Refused(why) if why.contains(ENV)));
        assert!(matches!(plan(None, Some("720"), true, true, false, None), Plan::Refused(_)));
    }

    #[test]
    fn series_s_with_dlss_holds_the_scene_to_1280x720() {
        let o = on(plan(Some("2560x1440"), None, true, true, false, None));
        assert_eq!((o.width, o.height, o.scale, o.larger_budgets, o.mode_row), (2560, 1440, Some(0.5), false, false));
        let o = on(plan(Some("3840x2160"), None, true, true, false, Some("0.6667")));
        assert_eq!((o.scale, o.larger_budgets), (Some(1.0 / 3.0), true));
        // The alias, the same; the switch wins over it.
        assert_eq!(plan(None, Some("1440"), true, true, false, None), plan(Some("2560x1440"), None, true, true, false, None));
        assert_eq!(on(plan(Some("1664x936"), Some("2160"), true, true, false, None)).height, 936);
    }

    #[test]
    fn series_s_without_dlss_gets_the_larger_budgets_above_1080_lines() {
        for (own, dlss) in [(false, false), (true, true)] {
            let o = on(plan(Some("2560x1440"), None, true, dlss, own, None));
            assert_eq!((o.scale, o.larger_budgets), (None, true));
        }
        // Below its own output: the stock budgets hold it.
        for size in ["1664x936", "1280x720"] {
            let o = on(plan(Some(size), None, true, false, false, None));
            assert_eq!((o.scale, o.larger_budgets, o.mode_row), (None, false, false), "{size}");
        }
    }

    #[test]
    fn series_x_keeps_its_scene_and_budgets_and_3440_takes_the_mode_row() {
        for size in ["2560x1440", "1920x1080", "1664x936", "1280x720"] {
            let o = on(plan(Some(size), None, false, true, false, None));
            assert_eq!((o.series_s, o.scale, o.larger_budgets, o.mode_row), (false, None, false, false), "{size}");
        }
        assert!(on(plan(Some("3440x1440"), None, false, false, false, None)).mode_row);
        assert!(on(plan(Some("3440x1440"), None, true, true, false, None)).mode_row);
    }

    #[test]
    fn only_the_ultrawide_output_takes_the_full_temporal_scale() {
        // 3440x1440 on Series X, any upscaler; on Series S unless DLSS pins the scene.
        for (dlss, own) in [(false, false), (true, false), (false, true)] {
            assert!(on(plan(Some("3440x1440"), None, false, dlss, own, None)).full_temporal, "{dlss} {own}");
        }
        assert!(on(plan(Some("3440x1440"), None, true, false, false, None)).full_temporal);
        let pinned = on(plan(Some("3440x1440"), None, true, true, false, None));
        assert!(pinned.scale.is_some() && !pinned.full_temporal, "the pinned scene scale writes that float");
        // No other size.
        for size in ["2560x1440", "1920x1080", "1664x936", "1280x720"] {
            assert!(!on(plan(Some(size), None, false, false, false, None)).full_temporal, "{size}");
        }
        assert!(!on(plan(Some("3840x2160"), None, true, false, false, None)).full_temporal);
    }
}
