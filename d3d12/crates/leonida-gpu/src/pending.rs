//! What the settings layer asks of subsystems that are not ported here yet,
//! under the names it asks by.
//!
//! `leonida_hle::settings` is ported whole: it asks
//! `leonida_gpu::{overlay, reflex, sharpen, dlss, dlssfg, rr}`, the shader
//! cache's screen-effect switches and the presentation window's mode. The
//! modules behind those names — and what they draw with (`overlay`), the
//! driver calls they make (`reflex`), the sharpening pass (`sharpen`), NGX
//! (`dlss`, `dlssfg`, `rr`) - arrive with lots C and E of the porting plan,
//! which rest on the host hooks this crate does not carry yet.
//!
//! Until then each name here holds what the player asks for and says what
//! the menu must say: that the option is not in this build. Nothing is
//! drawn, nothing is set at the driver, no shader is changed. The `pub use`
//! for a module in `lib.rs` goes the day the real one lands, and the
//! settings layer compiles against it unchanged.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// Text the menu shows for an option whose subsystem is not here.
const NOT_THERE: &str = "Not in this build yet.";

/// Adds `report` to what a diagnostics report prints, in registration
/// order. No report is printed until the runtime has one, so the function
/// waits with the rest of this module.
pub fn on_report(report: fn()) {
    REPORTS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(report);
}

/// Adds `print` to what every build prints with each report, release too
/// (the input statistics' line, `leonida_hle`'s `gameinput::stats`): the
/// first one given is the one kept.
pub fn on_every_report(print: fn()) {
    let _ = EVERY_REPORT.set(print);
}

static EVERY_REPORT: OnceLock<fn()> = OnceLock::new();

static REPORTS: OnceLock<Mutex<Vec<fn()>>> = OnceLock::new();

/// Whether the presentation window is borderless fullscreen (`true`) or
/// windowed; remembered for [`display_mode_status`], nothing more.
static BORDERLESS_ASKED: AtomicBool = AtomicBool::new(false);

/// Asks for the presentation window's mode from the next start. Nothing
/// changes the window yet: `leonida-hle`'s lifecycle owns it.
pub fn ask_display_mode(borderless: bool) {
    BORDERLESS_ASKED.store(borderless, Ordering::Relaxed);
}

/// For the menu: how the presentation window stands, empty when there is
/// nothing to say.
pub fn display_mode_status() -> String {
    let _asked = BORDERLESS_ASKED.load(Ordering::Relaxed);
    NOT_THERE.to_owned()
}

/// The layer's panel over the picture: the settings menu draws into it.
///
/// The types are the real ones ([`overlay`] in an earlier port's tree), so the
/// menu's code is unchanged; only the drawing is missing. Not here in a build
/// with the `hud` feature: `crate::overlay` draws.
#[cfg(not(feature = "hud"))]
pub mod overlay {
    /// The colour of a span of text.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Tone {
        /// The panel's own title.
        Heading,
        /// A label or a line of text.
        Text,
        /// A hint or a unit.
        Dim,
        /// A value as it stands.
        Value,
        /// A value fixed elsewhere (by the environment).
        Fixed,
        /// "Takes effect at once".
        Now,
        /// "Takes effect at the next start".
        Later,
    }

    /// What a row is, which sets its height and its background.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Band {
        /// A plain row.
        Plain,
        /// The panel's title row.
        Title,
        /// The row the cursor is on.
        Selected,
        /// A thin row with a line across.
        Rule,
    }

    /// Text at a column of the panel's grid.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Span {
        /// The column the text starts at, from 1.
        pub column: u16,
        /// The text, cut at the panel's edge.
        pub text: String,
        /// Its colour.
        pub tone: Tone,
    }

    /// A row of the panel.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Row {
        /// What the row is.
        pub band: Band,
        /// Its text, left to right.
        pub spans: Vec<Span>,
    }

    /// A panel: rows of spans on a grid `columns` characters wide.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Panel {
        /// The grid's width, in characters.
        pub columns: u16,
        /// Its rows, top to bottom.
        pub rows: Vec<Row>,
    }

    /// Shows `panel` from the next present on. Nothing is drawn yet: the
    /// present's copy into the back buffer comes with the host hooks.
    pub fn show(panel: Panel) {
        let _ = panel;
    }

    /// Shows no panel from the next present on.
    pub fn hide() {}
}

/// REFLEX, the driver's low-latency mode.
pub mod reflex {
    use super::{AtomicU8, NOT_THERE, Ordering};

    /// The mode asked for.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Mode {
        /// Off.
        Off = 0,
        /// On.
        On = 1,
        /// On, and the card held at its highest clock.
        Boost = 2,
    }

    static WANTED: AtomicU8 = AtomicU8::new(Mode::On as u8);

    /// Asks for `mode`; the driver calls that would give it are not here.
    pub fn set(mode: Mode) {
        WANTED.store(mode as u8, Ordering::Relaxed);
    }

    /// For the menu: how the mode stands, empty when there is nothing to
    /// say.
    pub fn status() -> String {
        match WANTED.load(Ordering::Relaxed) {
            n if n == Mode::Off as u8 => String::new(),
            _ => NOT_THERE.to_owned(),
        }
    }
}

/// The sharpening pass applied to the presented picture.
pub mod sharpen {
    use super::{AtomicU32, NOT_THERE, Ordering};

    /// The filter the pass uses.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Mode {
        /// AMD FidelityFX RCAS.
        Rcas = 0,
        /// AMD FidelityFX CAS.
        Cas = 1,
    }

    /// The strength asked for, in thousandths for the atomic.
    static STRENGTH: AtomicU32 = AtomicU32::new(0);
    static MODE: AtomicU32 = AtomicU32::new(Mode::Rcas as u32);

    /// Asks for `strength` (`0` off). Nothing sharpens the picture yet.
    pub fn ask(strength: f64) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a strength the menu gives between 0 and 1"
        )]
        STRENGTH.store((strength.max(0.0) * 1000.0) as u32, Ordering::Relaxed);
    }

    /// Asks for `mode`, when [`ask`]'s strength is above zero.
    pub fn ask_mode(mode: u32) {
        MODE.store(u32::from(mode == Mode::Cas as u32), Ordering::Relaxed);
    }

    /// For the menu: how the pass stands, empty when there is nothing to
    /// say.
    pub fn status() -> String {
        if STRENGTH.load(Ordering::Relaxed) == 0 {
            return String::new();
        }
        NOT_THERE.to_owned()
    }
}

/// The upscaler the layer uses for the title's picture (DLSS or FSR).
pub mod dlss {
    use std::sync::atomic::{AtomicBool, AtomicU8};

    use super::{NOT_THERE, Ordering};

    /// No upscaler asked for.
    const NONE: u8 = 0;
    /// DLSS.
    const DLSS: u8 = 1;
    /// FSR.
    const FSR: u8 = 2;
    /// The upscaler asked for (`NONE` until the menu or the environment
    /// gives one).
    static ASKED: AtomicU8 = AtomicU8::new(NONE);
    /// The scale asked for, in thousandths, when the upscaler takes one.
    static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    /// Whether a scale was asked for.
    static SCALE_ASKED: AtomicBool = AtomicBool::new(false);

    /// Asks for upscaler `which` at the next start (`None`: the title's
    /// own).
    pub fn ask_upscaler(which: Option<u32>) {
        ASKED.store(
            match which {
                Some(0) => DLSS,
                Some(1) => FSR,
                _ => NONE,
            },
            Ordering::Relaxed,
        );
    }

    /// Asks for `scale` (the picture's size against the output's) at the
    /// next start.
    pub fn ask_scale(scale: f64) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a scale the menu gives between 0 and 1"
        )]
        SCALE.store((scale.max(0.0) * 1000.0) as u32, Ordering::Relaxed);
        SCALE_ASKED.store(true, Ordering::Relaxed);
    }

    /// Whether an upscaler of the layer's is running now: none is.
    pub fn live() -> bool {
        false
    }

    /// For the menu: how the upscaler stands, empty when there is nothing
    /// to say.
    pub fn status() -> String {
        if ASKED.load(Ordering::Relaxed) == NONE && !SCALE_ASKED.load(Ordering::Relaxed) {
            return String::new();
        }
        let _scale = SCALE.load(Ordering::Relaxed);
        NOT_THERE.to_owned()
    }
}

/// Frame generation: the generated frames between the title's.
pub mod dlssfg {
    use super::{AtomicU32, NOT_THERE, Ordering};

    /// The most frames asked for.
    static ASKED: AtomicU32 = AtomicU32::new(0);
    /// The generator asked for, one more than its number (`0`: any).
    static GENERATOR: AtomicU32 = AtomicU32::new(0);

    /// Asks for `count` generated frames per frame at the next start, and
    /// answers with it.
    pub fn ask(count: u32) -> u32 {
        ASKED.store(count, Ordering::Relaxed);
        count
    }

    /// Asks for generator `which` (`None`: whichever is offered).
    pub fn ask_generator(which: Option<u32>) {
        GENERATOR.store(which.map_or(0, |n| n + 1), Ordering::Relaxed);
    }

    /// For the menu: how generation stands, empty when nothing was asked
    /// for.
    pub fn status() -> String {
        if ASKED.load(Ordering::Relaxed) == 0 && GENERATOR.load(Ordering::Relaxed) == 0 {
            return String::new();
        }
        NOT_THERE.to_owned()
    }
}

/// Ray reconstruction for the title's ray-traced picture.
pub mod rr {
    use super::{AtomicBool, NOT_THERE, Ordering};

    /// Whether ray reconstruction was asked for; `None` keeps the title's
    /// own choice.
    static ASKED: AtomicBool = AtomicBool::new(false);
    /// Whether a choice was given at all.
    static GIVEN: AtomicBool = AtomicBool::new(false);

    /// Asks for ray reconstruction (`None`: the title's own).
    pub fn ask(on: Option<bool>) {
        ASKED.store(on.unwrap_or(false), Ordering::Relaxed);
        GIVEN.store(on.is_some(), Ordering::Relaxed);
    }

    /// Whether ray reconstruction was asked for.
    pub fn asked() -> bool {
        ASKED.load(Ordering::Relaxed)
    }

    /// For the menu: how it stands, empty when nothing was asked for.
    pub fn status() -> String {
        if !GIVEN.load(Ordering::Relaxed) {
            return String::new();
        }
        NOT_THERE.to_owned()
    }
}
