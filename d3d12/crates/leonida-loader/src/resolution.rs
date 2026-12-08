//! Leonida: the title's output size on either console (`LEONIDA_RESOLUTION=<width>x<height>`), with any upscaler.
//! Unset, empty or `auto`: the size of the player's screen ([`for_screen`]: the screen the title's window opens on,
//! read by leonida.exe at the start), as the closest size the loader can write; `native`: the console's own output
//! (1920x1080 on Series S, 3840x2160 on Series X), as before. On a card of 8 GB or less auto is capped at 1440 lines
//! ([`for_screen_on`]). The order ([`asked_size`]): an explicit size or `native`,
//! then the older `LEONIDA_SERIES_S_OUTPUT`, then an older output switch set by hand (`LEONIDA_OUTPUT`,
//! `LEONIDA_OUTPUT_1440`, `LEONIDA_OUTPUT_ASPECT`: auto stands aside for it), then the screen, then the console's own
//! when the screen is not read.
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

/// The switch: one of [`SIZES`] as `WIDTHxHEIGHT`, `native` (the console's own output), or unset, empty or `auto` (the
/// screen's size, [`for_screen`]).
pub const ENV: &str = "LEONIDA_RESOLUTION";

/// Set by leonida.exe at the start, not by hand: the size [`ENV`]'s auto comes to on this PC ([`for_screen`] of the
/// screen read), `WIDTHxHEIGHT`, for the parts that foresee the output (the F1 menu's Auto choice and summary, the mip
/// bias). Unset when the screen was not read.
pub const AUTO_ENV: &str = "LEONIDA_RESOLUTION_AUTO";

/// The native ultrawide output: the one size the title does not list ([`Output::mode_row`]), which also takes the
/// temporal scale of 1.0 ([`Output::full_temporal`]).
pub const ULTRAWIDE: (u32, u32) = (3440, 1440);

/// The sizes offered, largest first: the title's own mode list (1280x720 to 3840x2160) and 3440x1440.
pub const SIZES: [(u32, u32); 6] = [(3840, 2160), (3440, 1440), (2560, 1440), (1920, 1080), (1664, 936), (1280, 720)];

/// The console's own output: 1920x1080 on Series S, 3840x2160 on the others.
pub fn native(series_s: bool) -> (u32, u32) {
    if series_s { (1920, 1080) } else { (3840, 2160) }
}

/// The output for a screen of `screen` pixels (its display mode): the largest of [`SIZES`] that fits in it both ways
/// (never more pixels than the screen shows, which is what made a 3840x2160 output on a 2560x1440 screen run at 1-2
/// fps), by area, so 3440x1440 only on a screen at least that wide and tall (an ultrawide one; 3840x2160 wins on a 4K
/// screen); a screen smaller than every size (1024x768, a portrait screen): the smallest, 1280x720, which the window
/// then shrinks to fit. A 2560x1600 screen gets 2560x1440, 1920x1200 1920x1080, 5120x1440 3440x1440.
pub fn for_screen(screen: (u32, u32)) -> (u32, u32) {
    SIZES
        .iter()
        .copied()
        .filter(|&(w, h)| w <= screen.0 && h <= screen.1)
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .unwrap_or(SIZES[SIZES.len() - 1])
}

/// Cards with this much dedicated memory or less (whole GB, rounded as the F1 menu's memory advice rounds) get auto's
/// output capped at [`CAP_LINES`] ([`for_screen_on`]): the maintainer's rule for 8 GB cards, whose memory a 3840x2160
/// output and its targets crowd out.
pub const CAP_GB: u64 = 8;
/// The most lines auto outputs on a card of [`CAP_GB`] or less: 2560x1440 on a 16:9 screen of 1440 lines or more.
pub const CAP_LINES: u32 = 1440;

/// Set by leonida.exe beside [`AUTO_ENV`] when auto's size was capped for the card: its memory in whole GB.
pub const AUTO_CAP_ENV: &str = "LEONIDA_RESOLUTION_AUTO_CAP";

/// A card's dedicated memory `bytes` in whole GB (rounded to the nearest).
pub fn whole_gb(bytes: u64) -> u64 {
    const GIB: u64 = 1 << 30;
    (bytes + GIB / 2) / GIB
}

/// [`for_screen`] on a card with `card_memory` bytes of its own memory: on a card of [`CAP_GB`] or less, the largest
/// size of [`SIZES`] of at most [`CAP_LINES`] lines that fits in the screen, 3440x1440 only on a screen of its shape
/// (a 3840x2160 or 3840x2400 screen gets 2560x1440, a 5120x2160 one 3440x1440), else 1280x720; with more memory or the memory not known, uncapped. The size, and whether
/// the cap changed it. Only auto is capped: a size set by hand and `native` are written as asked.
pub fn for_screen_on(screen: (u32, u32), card_memory: Option<u64>) -> ((u32, u32), bool) {
    let full = for_screen(screen);
    if card_memory.is_none_or(|m| whole_gb(m) > CAP_GB) || full.1 <= CAP_LINES {
        return (full, false);
    }
    let wide = is_wide(screen);
    let capped = SIZES
        .iter()
        .copied()
        .filter(|&(w, h)| h <= CAP_LINES && w <= screen.0 && h <= screen.1 && ((w, h) != ULTRAWIDE || wide))
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .unwrap_or(SIZES[SIZES.len() - 1]);
    (capped, capped != full)
}

/// Whether `screen` is at least as wide in shape as [`ULTRAWIDE`] (1% short allowed: 5120x2160 is): under the cap a
/// 16:9 or 16:10 4K screen gets 2560x1440, not the ultrawide 3440x1440 that also fits in it.
fn is_wide(screen: (u32, u32)) -> bool {
    u64::from(screen.0) * u64::from(ULTRAWIDE.1) * 101 >= u64::from(ULTRAWIDE.0) * u64::from(screen.1) * 100
}

/// Whether `text` (of [`ENV`]) leaves the size to the screen: unset, empty or `auto`.
pub fn is_auto(text: Option<&str>) -> bool {
    text.is_none_or(|t| t.trim().is_empty() || t.trim().eq_ignore_ascii_case("auto"))
}

/// The size `text` asks for: `Ok(None)` for the console's own, `Err` for a size not offered. Never auto ([`is_auto`]).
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

/// Which output size is asked for at one start, before the console and the upscaler are weighed ([`plan`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    /// None: the console's own output, nothing written (auto with the screen not read).
    Unset,
    /// The console's own asked for (`native`, `LEONIDA_SERIES_S_OUTPUT=1080`).
    Native,
    /// A size set by hand ([`ENV`] or `LEONIDA_SERIES_S_OUTPUT`).
    Size((u32, u32)),
    /// [`ENV`] unset or `auto`: the size for the screen of `screen` pixels ([`for_screen_on`]), `capped` for the card's
    /// memory.
    Auto { size: (u32, u32), screen: (u32, u32), capped: bool },
    /// Auto stands aside for an older output switch set by hand (its name), which the loader writes as before.
    Older(&'static str),
    /// A value not taken; the console's own output stays. Why, in a sentence.
    Refused(String),
}

/// The output size asked for, in this order: [`ENV`] set to a size or `native` (`asked`); else
/// `LEONIDA_SERIES_S_OUTPUT` (`alias`); else, with [`ENV`] unset or `auto`, an older output switch set by hand
/// (`older`: the name of the first of `LEONIDA_OUTPUT`, `LEONIDA_OUTPUT_1440`, `LEONIDA_OUTPUT_ASPECT` set) keeps its
/// own recipe; else the size for the `screen` read on a card of `card_memory` bytes ([`for_screen_on`]); else (screen
/// not read) the console's own.
pub fn asked_size(
    asked: Option<&str>,
    alias: Option<&str>,
    older: Option<&'static str>,
    screen: Option<(u32, u32)>,
    card_memory: Option<u64>,
) -> Asked {
    let alias = alias.filter(|t| !t.trim().is_empty());
    match (asked.filter(|t| !is_auto(Some(t))), alias) {
        (Some(text), _) => match parse(text) {
            Ok(Some(size)) => Asked::Size(size),
            Ok(None) => Asked::Native,
            Err(()) => {
                let offered: Vec<String> = SIZES.iter().map(|(w, h)| format!("{w}x{h}")).collect();
                Asked::Refused(format!(
                    "{ENV}={} is not one of {}, native or auto; the console's own output stays",
                    text.trim(),
                    offered.join(", ")
                ))
            }
        },
        (None, Some(text)) => match from_series_s_output(text) {
            Ok(Some(size)) => Asked::Size(size),
            Ok(None) => Asked::Native,
            Err(()) => Asked::Refused(format!(
                "{}={} wants 1440 or 2160; the console's own output stays",
                crate::series_s_output::ENV,
                text.trim()
            )),
        },
        (None, None) => match (older, screen) {
            (Some(name), _) => Asked::Older(name),
            (None, Some(screen)) => {
                let (size, capped) = for_screen_on(screen, card_memory);
                Asked::Auto { size, screen, capped }
            }
            (None, None) => Asked::Unset,
        },
    }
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

/// What the size `asked` ([`asked_size`]) comes to on the console `series_s`, with the title's upscale made by DLSS
/// (`dlss`: `LEONIDA_UPSCALE=dlss` in a build with DLSS) and not by the title's own upscaler (`own_upscaler`), the
/// render scale asked for being `render_scale` (`LEONIDA_RENDER_SCALE`). Auto and a size set by hand are written the
/// same way, on either console and with any upscaler.
pub fn plan(asked: &Asked, series_s: bool, dlss: bool, own_upscaler: bool, render_scale: Option<&str>) -> Plan {
    let size = match asked {
        Asked::Unset | Asked::Older(_) => return Plan::Off,
        Asked::Native => return Plan::Native(native(series_s)),
        Asked::Refused(why) => return Plan::Refused(why.clone()),
        Asked::Size(size) | Asked::Auto { size, .. } => *size,
    };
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

    /// [`plan`] of a size set by hand (`asked`, `alias`), the screen not read: the rules before auto.
    fn p(asked: Option<&str>, alias: Option<&str>, series_s: bool, dlss: bool, own: bool, scale: Option<&str>) -> Plan {
        plan(&asked_size(asked, alias, None, None, None), series_s, dlss, own, scale)
    }

    #[test]
    fn the_screen_gets_the_largest_size_that_fits_in_it() {
        for (screen, size) in [
            ((3840, 2160), (3840, 2160)),
            ((2560, 1440), (2560, 1440)),
            ((1920, 1080), (1920, 1080)),
            ((3440, 1440), (3440, 1440)),
            // Never more pixels than the screen: the 1-2 fps of a 4K output on a 1440p screen.
            ((2560, 1600), (2560, 1440)),
            ((1920, 1200), (1920, 1080)),
            ((3840, 2400), (3840, 2160)),
            ((3840, 1600), (3440, 1440)),
            ((5120, 1440), (3440, 1440)),
            ((5120, 2880), (3840, 2160)),
            ((7680, 4320), (3840, 2160)),
            ((1680, 1050), (1664, 936)),
            ((1366, 768), (1280, 720)),
            ((1600, 900), (1280, 720)),
            // Smaller than every size, or portrait: the smallest, the window shrinks to fit.
            ((1024, 768), (1280, 720)),
            ((1080, 1920), (1280, 720)),
            ((0, 0), (1280, 720)),
        ] {
            assert_eq!(for_screen(screen), size, "{screen:?}");
            assert!(SIZES.contains(&for_screen(screen)));
        }
    }

    #[test]
    fn auto_is_capped_at_1440_lines_on_cards_of_8_gb_or_less() {
        const GIB: u64 = 1 << 30;
        let s4k = (3840, 2160);
        // 8 GB (as DXGI reports one, a little under) and a 4K screen: 2560x1440, said capped.
        assert_eq!(for_screen_on(s4k, Some(8 * GIB)), ((2560, 1440), true));
        assert_eq!(for_screen_on(s4k, Some(8 * GIB - 200 * (1 << 20))), ((2560, 1440), true));
        assert_eq!(for_screen_on(s4k, Some(6 * GIB)), ((2560, 1440), true));
        // 12 GB: uncapped; memory not known: uncapped.
        assert_eq!(for_screen_on(s4k, Some(12 * GIB)), ((3840, 2160), false));
        assert_eq!(for_screen_on(s4k, Some(10 * GIB)), ((3840, 2160), false));
        assert_eq!(for_screen_on(s4k, None), ((3840, 2160), false));
        // A wide screen keeps its shape under the cap; a screen at 1440 lines or under is not changed.
        assert_eq!(for_screen_on((5120, 2160), Some(8 * GIB)), ((3440, 1440), true));
        assert_eq!(for_screen_on((3840, 2400), Some(8 * GIB)), ((2560, 1440), true), "16:10: not the ultrawide size");
        assert_eq!(for_screen_on((2560, 1440), Some(8 * GIB)), ((2560, 1440), false));
        assert_eq!(for_screen_on((1920, 1080), Some(4 * GIB)), ((1920, 1080), false));
        // Through the order: auto capped on either console; a size set by hand and native are not.
        let auto = asked_size(None, None, None, Some(s4k), Some(8 * GIB));
        assert_eq!(auto, Asked::Auto { size: (2560, 1440), screen: s4k, capped: true });
        for series_s in [false, true] {
            let o = on(plan(&auto, series_s, true, false, None));
            assert_eq!((o.width, o.height), (2560, 1440), "{series_s}");
        }
        assert_eq!(asked_size(Some("3840x2160"), None, None, Some(s4k), Some(8 * GIB)), Asked::Size((3840, 2160)));
        assert_eq!(asked_size(Some("native"), None, None, Some(s4k), Some(8 * GIB)), Asked::Native);
        assert_eq!(plan(&asked_size(None, None, None, Some(s4k), Some(12 * GIB)), false, true, false, None), Plan::Native((3840, 2160)));
    }

    #[test]
    fn a_size_set_by_hand_wins_then_the_alias_then_an_older_switch_then_the_screen() {
        let screen = Some((2560, 1440));
        let auto = Asked::Auto { size: (2560, 1440), screen: (2560, 1440), capped: false };
        // Unset, empty and auto: the screen's.
        for asked in [None, Some(""), Some(" auto "), Some("AUTO")] {
            assert!(is_auto(asked));
            assert_eq!(asked_size(asked, None, None, screen, None), auto, "{asked:?}");
        }
        // A size or native set by hand wins over everything.
        assert_eq!(asked_size(Some("1920x1080"), Some("2160"), Some("LEONIDA_OUTPUT"), screen, None), Asked::Size((1920, 1080)));
        assert_eq!(asked_size(Some("native"), None, Some("LEONIDA_OUTPUT"), screen, None), Asked::Native);
        assert!(!is_auto(Some("native")));
        // The alias next, over an older switch and the screen.
        assert_eq!(asked_size(Some("auto"), Some("2160"), Some("LEONIDA_OUTPUT"), screen, None), Asked::Size((3840, 2160)));
        assert_eq!(asked_size(None, Some("1080"), None, screen, None), Asked::Native);
        // An older output switch set by hand: auto stands aside, its own recipe is written.
        assert_eq!(asked_size(None, None, Some("LEONIDA_OUTPUT"), screen, None), Asked::Older("LEONIDA_OUTPUT"));
        assert_eq!(p_auto(None, Some("LEONIDA_OUTPUT"), screen, false), Plan::Off);
        // The screen not read: the console's own.
        assert_eq!(asked_size(None, None, None, None, None), Asked::Unset);
        assert_eq!(p_auto(None, None, None, false), Plan::Off);
        // A size not offered is refused, never taken for auto.
        assert!(matches!(asked_size(Some("2560x1600"), None, None, screen, None), Asked::Refused(why) if why.contains("auto")));
    }

    fn p_auto(asked: Option<&str>, older: Option<&'static str>, screen: Option<(u32, u32)>, series_s: bool) -> Plan {
        plan(&asked_size(asked, None, older, screen, None), series_s, true, false, Some("0.6667"))
    }

    #[test]
    fn auto_writes_the_screens_size_on_either_console_with_or_without_dlss() {
        // The case of the report: Series X, DLSS Quality, a 2560x1440 screen: a 2560x1440 output, not 3840x2160.
        let o = on(p_auto(None, None, Some((2560, 1440)), false));
        assert_eq!((o.width, o.height, o.series_s, o.scale), (2560, 1440, false, None));
        for (series_s, dlss, own) in [(false, false, false), (false, true, false), (true, false, false), (true, true, false), (false, false, true)] {
            let o = on(plan(&asked_size(None, None, None, Some((2560, 1440)), None), series_s, dlss, own, None));
            assert_eq!((o.width, o.height), (2560, 1440), "{series_s} {dlss} {own}");
        }
        // Written as the same size set by hand.
        assert_eq!(p_auto(None, None, Some((3440, 1440)), true), p(Some("3440x1440"), None, true, true, false, Some("0.6667")));
        // The screen's size is the console's own: nothing to write.
        assert_eq!(p_auto(None, None, Some((3840, 2160)), false), Plan::Native((3840, 2160)));
        assert_eq!(p_auto(None, None, Some((1920, 1200)), true), Plan::Native((1920, 1080)));
        // Native by hand keeps the console's own on a smaller screen.
        assert_eq!(p_auto(Some("native"), None, Some((2560, 1440)), false), Plan::Native((3840, 2160)));
    }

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
        assert_eq!(p(None, None, true, true, false, None), Plan::Off);
        assert_eq!(p(Some(""), Some(""), false, false, false, None), Plan::Off);
        assert_eq!(p(Some("1920x1080"), None, true, false, false, None), Plan::Native((1920, 1080)));
        assert_eq!(p(Some("3840x2160"), None, false, true, false, None), Plan::Native((3840, 2160)));
        assert!(matches!(p(Some("4k"), None, true, true, false, None), Plan::Refused(why) if why.contains(ENV)));
        assert!(matches!(p(None, Some("720"), true, true, false, None), Plan::Refused(_)));
    }

    #[test]
    fn series_s_with_dlss_holds_the_scene_to_1280x720() {
        let o = on(p(Some("2560x1440"), None, true, true, false, None));
        assert_eq!((o.width, o.height, o.scale, o.larger_budgets, o.mode_row), (2560, 1440, Some(0.5), false, false));
        let o = on(p(Some("3840x2160"), None, true, true, false, Some("0.6667")));
        assert_eq!((o.scale, o.larger_budgets), (Some(1.0 / 3.0), true));
        // The alias, the same; the switch wins over it.
        assert_eq!(p(None, Some("1440"), true, true, false, None), p(Some("2560x1440"), None, true, true, false, None));
        assert_eq!(on(p(Some("1664x936"), Some("2160"), true, true, false, None)).height, 936);
    }

    #[test]
    fn series_s_without_dlss_gets_the_larger_budgets_above_1080_lines() {
        for (own, dlss) in [(false, false), (true, true)] {
            let o = on(p(Some("2560x1440"), None, true, dlss, own, None));
            assert_eq!((o.scale, o.larger_budgets), (None, true));
        }
        // Below its own output: the stock budgets hold it.
        for size in ["1664x936", "1280x720"] {
            let o = on(p(Some(size), None, true, false, false, None));
            assert_eq!((o.scale, o.larger_budgets, o.mode_row), (None, false, false), "{size}");
        }
    }

    #[test]
    fn series_x_keeps_its_scene_and_budgets_and_3440_takes_the_mode_row() {
        for size in ["2560x1440", "1920x1080", "1664x936", "1280x720"] {
            let o = on(p(Some(size), None, false, true, false, None));
            assert_eq!((o.series_s, o.scale, o.larger_budgets, o.mode_row), (false, None, false, false), "{size}");
        }
        assert!(on(p(Some("3440x1440"), None, false, false, false, None)).mode_row);
        assert!(on(p(Some("3440x1440"), None, true, true, false, None)).mode_row);
    }

    #[test]
    fn only_the_ultrawide_output_takes_the_full_temporal_scale() {
        // 3440x1440 on Series X, any upscaler; on Series S unless DLSS pins the scene.
        for (dlss, own) in [(false, false), (true, false), (false, true)] {
            assert!(on(p(Some("3440x1440"), None, false, dlss, own, None)).full_temporal, "{dlss} {own}");
        }
        assert!(on(p(Some("3440x1440"), None, true, false, false, None)).full_temporal);
        let pinned = on(p(Some("3440x1440"), None, true, true, false, None));
        assert!(pinned.scale.is_some() && !pinned.full_temporal, "the pinned scene scale writes that float");
        // No other size.
        for size in ["2560x1440", "1920x1080", "1664x936", "1280x720"] {
            assert!(!on(p(Some(size), None, false, false, false, None)).full_temporal, "{size}");
        }
        assert!(!on(p(Some("3840x2160"), None, true, false, false, None)).full_temporal);
    }
}
