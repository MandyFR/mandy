//! The block of memory the engine cuts its back buffers from.
//!
//! It asks for one block, as large as a number it has for each kind of console says, cuts every back buffer out of it, and stops the program unless
//! less than 2 MiB are left. So the number must fit the output of this run: two pictures of that size, and two for the interface, which has a plane
//! of its own ([`own_plane`]). The console's program draws it into the picture where both are 3840x2160; here it is kept apart there too, as for a
//! wide output whose sizes match.

/// The default interface size.
const INTERFACE: (u32, u32) = (3840, 2160);
/// A picture is kept in squares of so many pixels a side, 64 KiB each.
const SQUARE: u32 = 128;
const SQUARE_BYTES: u64 = 64 << 10;
/// What is left must be less than this.
const STEP: u64 = 2 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Auto,
    Enabled,
    Disabled,
}

impl Mode {
    fn applies(self, width: u32, height: u32) -> bool {
        // Compare to 16:9 in integers. Auto leaves rounded modes like 1366x768 alone.
        let x = u64::from(width) * 9;
        let y = u64::from(height) * 16;
        height != 0 && match self {
            Self::Auto => x * 100 > y * 101,
            Self::Enabled => x > y,
            Self::Disabled => false,
        }
    }

    /// Whether a picture that is narrower than 16:9 (16:10, 4:3) gets an interface of its own shape: only if somebody asks for it. The engine's own
    /// is squeezed into it.
    fn applies_to_narrow(self, width: u32, height: u32) -> bool {
        self == Self::Enabled && width != 0 && u64::from(width) * 9 * 101 < u64::from(height) * 16 * 100
    }
}

#[derive(Clone, Copy)]
struct Layout {
    mode: Mode,
    percent: u32,
}

impl Layout {
    fn from_words(mode: Option<&str>, scale: Option<&str>) -> Self {
        let mode = match mode {
            Some("enabled") => Mode::Enabled,
            Some("disabled") => Mode::Disabled,
            _ => Mode::Auto,
        };
        let percent = match scale {
            Some("80") => 80,
            Some("120") => 120,
            _ => 100,
        };
        Self { mode, percent }
    }

    fn plane(self, width: u32, height: u32) -> (u32, u32) {
        if self.mode.applies_to_narrow(width, height) {
            // As wide as the engine's own, so that a menu made for all of its width has room; what is taller is there above and below.
            let w = width.max(384_000 / self.percent);
            let h = (u64::from(height) * u64::from(w) + u64::from(width / 2)) / u64::from(width);
            return if w > 16384 || h > 16384 { INTERFACE } else { (w, h as u32) };
        }
        if !self.mode.applies(width, height) {
            return INTERFACE;
        }
        // A larger interface plane makes widgets smaller. Keep the same
        // aspect for world markers, the pointer and the composited picture.
        let h = height.max(216_000 / self.percent);
        let w = (u64::from(width) * u64::from(h) + u64::from(height / 2)) / u64::from(height);
        if w > 16384 || h > 16384 { (width, height) } else { (w as u32, h) }
    }
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();
static WIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The interface's size if it is narrower than 16:9, its width in the upper half.
static NARROW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 0: at 3840x2160 the interface is drawn into the picture, as the engine has it by itself.
const APART: &str = "LEONIDA_NATIVE_INTERFACE_APART";
/// There is no room for a plane of the interface's at 3840x2160 ([`no_room_apart`]).
static NO_ROOM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the interface is kept out of a picture that is as large as itself. In the picture it would go through whatever makes others of it, generated
/// pictures and Frame Warp, and bend. Decided once, whether any of those is on or not: the engine makes its back buffers once, and the player may turn
/// them on at any time. (origin: NOTICE.md)
fn apart() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::enabled(APART)) && !NO_ROOM.load(std::sync::atomic::Ordering::Relaxed)
}

/// The engine's block could not be made larger. It stops at one that does not fit, so at 3840x2160 the interface goes into the picture.
pub(crate) fn no_room_apart() {
    NO_ROOM.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The size of the plane the interface has to itself; none: it is drawn into the picture.
pub(crate) fn own_plane(output: (u32, u32)) -> Option<(u32, u32)> {
    plane_for(output, layout(), apart())
}

fn plane_for((width, height): (u32, u32), layout: Layout, apart: bool) -> Option<(u32, u32)> {
    ((width, height) != INTERFACE || apart).then(|| layout.plane(width, height))
}

/// `auto` (by itself), `enabled`: also a picture narrower than 16:9 has an interface of its own shape, `disabled`: always the engine's.
const MODE: &str = "LEONIDA_NATIVE_INTERFACE_SHAPE";
/// 80, 100 (by itself) or 120: how large the interface is in percent, where it has a shape of its own.
const SCALE: &str = "LEONIDA_NATIVE_INTERFACE_SCALE";

/// As the variables have it at the first look: the engine makes its buffers only once.
fn layout() -> Layout {
    *LAYOUT.get_or_init(|| {
        let of = |name: &str, words: &[&str]| {
            let word = std::env::var(name).ok().map(|word| word.trim().to_ascii_lowercase()).filter(|word| !word.is_empty())?;
            if !words.contains(&word.as_str()) {
                tracing::warn!("{name}={word:?} is none of its values: {}", words.join(", "));
            }
            Some(word)
        };
        Layout::from_words(of(MODE, &["auto", "enabled", "disabled"]).as_deref(), of(SCALE, &["80", "100", "120"]).as_deref())
    })
}

/// The interface has the shape of the output, which isn't 16:9.
pub(crate) fn wide() -> bool {
    WIDE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The interface's size, if it is narrower than 16:9.
pub(crate) fn narrow() -> Option<(u32, u32)> {
    let size = NARROW.load(std::sync::atomic::Ordering::Relaxed);
    (size != 0).then_some(((size >> 32) as u32, size as u32))
}

pub(crate) fn interface_size(width: u32, height: u32) -> (u32, u32) {
    layout().plane(width, height)
}

/// `ui`: the interface's plane, if it has one.
fn bytes_for(width: u32, height: u32, ui: Option<(u32, u32)>) -> Option<u32> {
    if width == 0 || height == 0 {
        return None;
    }
    let picture = |(w, h): (u32, u32)| u64::from(w.div_ceil(SQUARE)) * u64::from(h.div_ceil(SQUARE)) * SQUARE_BYTES;
    u32::try_from((2 * (picture((width, height)) + ui.map_or(0, picture))).next_multiple_of(STEP)).ok()
}

/// Makes the block fit an output of this size.
///
/// # Safety
/// The program of this build is mapped at `base` and has not made its back buffers yet. (That happens once, after its first settings.)
pub unsafe fn fit(base: usize, width: u32, height: u32) -> Result<(), String> {
    let sites = super::known(super::places()?.capacities.as_ref(), "the back buffers' block")?.backbuffer_budget;
    let ui = interface_size(width, height);
    let own = own_plane((width, height));
    let bytes = bytes_for(width, height, own).ok_or_else(|| format!("no back buffers for an output of {width}x{height}"))?;
    if ui != INTERFACE {
        tracing::info!("Ultrawide: planned interface {}x{} for {width}x{height}", ui.0, ui.1);
    }
    for (rva, opcode, stock) in sites {
        let code = |n: u32| {
            let mut code = [opcode; 5];
            code[1..].copy_from_slice(&n.to_le_bytes());
            code
        };
        // SAFETY: by contract: only making the back buffers runs this code.
        unsafe { super::change(base, rva, &code(stock), &code(bytes), "the back buffers' block") }?;
    }
    WIDE.store(ui != INTERFACE, std::sync::atomic::Ordering::Relaxed);
    if u64::from(ui.0) * 9 < u64::from(ui.1) * 16 {
        NARROW.store(u64::from(ui.0) << 32 | u64::from(ui.1), std::sync::atomic::Ordering::Relaxed);
    }
    let lies = own.map_or("in the picture".into(), |(w, h)| format!("in a plane of its own of {w}x{h}"));
    tracing::info!("the engine: {} MiB for the back buffers of an output of {width}x{height}, its interface {lies}", bytes >> 20);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the engine has it by itself.
    fn bytes(w: u32, h: u32) -> Option<u32> {
        bytes_for(w, h, plane_for((w, h), AUTO, false))
    }

    const AUTO: Layout = Layout { mode: Mode::Auto, percent: 100 };
    const SQUEEZED: Layout = Layout { mode: Mode::Disabled, percent: 100 };

    fn plane(w: u32, h: u32, mode: Mode) -> (u32, u32) {
        Layout { mode, percent: 100 }.plane(w, h)
    }

    #[test]
    fn ultrawide_modes_and_scale() {
        for (w, h) in [(0, 0), (1920, 0), (1920, 1080), (3840, 2160), (2560, 1600), (1920, 1440)] {
            assert!(!Mode::Auto.applies(w, h) && !Mode::Enabled.applies(w, h));
        }
        assert!(!Mode::Auto.applies(1366, 768));
        assert!(Mode::Enabled.applies(1366, 768));
        assert!(!Mode::Auto.applies(1616, 900));
        assert!(Mode::Auto.applies(1617, 900));
        assert!(!Mode::Auto.applies(u32::MAX, u32::MAX));
        assert_eq!(Layout::from_words(Some("disabled"), Some("80")).plane(5120, 1440), INTERFACE);
        assert_eq!(Layout::from_words(None, None).plane(5120, 1440), (7680, 2160));
        assert_eq!(Layout::from_words(Some("enabled"), Some("80")).plane(5120, 1440), (9600, 2700));
        assert_eq!(Layout::from_words(Some("auto"), Some("120")).plane(5120, 1440), (6400, 1800));
        assert_eq!(Layout::from_words(Some("?"), Some("0")).plane(1366, 768), INTERFACE);
    }

    #[test]
    fn a_narrow_picture_has_an_interface_of_its_shape_if_it_is_asked_for() {
        for (w, h, expected) in [(2560, 1600, (3840, 2400)), (1920, 1200, (3840, 2400)), (1920, 1440, (3840, 2880)), (1280, 1024, (3840, 3072))] {
            assert_eq!(plane(w, h, Mode::Enabled), expected);
            assert!([Mode::Auto, Mode::Disabled].iter().all(|&mode| plane(w, h, mode) == INTERFACE));
            assert!(bytes_for(w, h, Some(expected)) > bytes(w, h));
        }
        assert_eq!(Layout::from_words(Some("enabled"), Some("80")).plane(2560, 1600), (4800, 3000));
        assert_eq!(Layout::from_words(Some("enabled"), Some("120")).plane(2560, 1600), (3200, 2000));
        // A rounded 16:9 is none, and neither is a wide one, or nothing at all.
        for (w, h) in [(1360, 768), (3840, 2160), (0, 0), (0, 1600), (1, u32::MAX)] {
            assert_eq!(plane(w, h, Mode::Enabled), INTERFACE, "{w}x{h}");
        }
        assert_eq!(plane(5120, 1440, Mode::Enabled), (7680, 2160));
    }

    #[test]
    fn wide_interface_tracks_output_and_keeps_both_pairs() {
        for (w, h, expected, mib) in [(5120, 1440, 7680, 188), (3440, 1440, 5160, 128), (2560, 1080, 5120, 108), (3840, 1600, 5184, 136)] {
            let ui = plane(w, h, Mode::Auto);
            assert_eq!(ui, (expected, 2160));
            assert_eq!(bytes_for(w, h, Some(ui)), Some(mib << 20));
        }
        for (w, h) in [(3840, 2160), (1920, 1080), (1280, 1024)] {
            assert_eq!(plane(w, h, Mode::Auto), INTERFACE);
        }
    }

    #[test]
    fn at_3840x2160_the_interface_is_kept_apart_unless_somebody_says_no() {
        for layout in [AUTO, SQUEEZED, Layout { mode: Mode::Enabled, percent: 80 }] {
            assert_eq!(plane_for(INTERFACE, layout, true), Some(INTERFACE));
            assert_eq!(plane_for(INTERFACE, layout, false), None);
            // Any other output has one in any case.
            for (w, h) in [(2560, 1440), (3840, 1600), (5120, 2160), (3840, 2400)] {
                assert_eq!(plane_for((w, h), layout, false), Some(layout.plane(w, h)));
                assert_eq!(plane_for((w, h), layout, true), Some(layout.plane(w, h)));
            }
        }
        // Four pictures of 30 by 17 squares and not two; less than 2 MiB are left of either block.
        let picture = 30 * 17 * SQUARE_BYTES;
        for (apart, pictures, mib) in [(false, 2, 64), (true, 4, 128)] {
            let block = u64::from(bytes_for(3840, 2160, plane_for(INTERFACE, AUTO, apart)).unwrap());
            assert_eq!(block, mib << 20);
            assert!((0..STEP).contains(&(block - pictures * picture)));
        }
    }

    #[test]
    fn the_block_fits_each_output() {
        // The engine's own two numbers: two pictures of 3840x2160 on one console, two of 1920x1080 and the interface's on the other.
        assert_eq!((bytes(3840, 2160), bytes(1920, 1080)), (Some(0x0400_0000), Some(0x0520_0000)));
        assert_eq!([(2560, 1440), (1664, 936), (1280, 720)].map(|(w, h)| bytes(w, h)), [Some(0x05E0_0000), Some(0x04E0_0000), Some(0x0480_0000)]);
        // Outputs of another shape: as large as in an earlier port, where they run.
        let squeezed = |w, h| bytes_for(w, h, plane_for((w, h), SQUEEZED, false));
        assert_eq!([(3440, 1440), (5120, 1440)].map(|(w, h)| squeezed(w, h)), [Some(106 << 20), Some(124 << 20)]);
        // 30 by 13 squares and the interface's 30 by 17, each twice, 64 KiB each.
        assert_eq!(squeezed(3840, 1600), Some(114 << 20));
        assert_eq!(squeezed(2560, 1080), Some(88 << 20));
        assert_eq!((bytes(0, 1440), bytes(2560, 0)), (None, None));
    }
}
