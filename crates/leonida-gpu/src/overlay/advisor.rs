//! The performance alerts (the `perf_alerts` option of F1, off by default): a word on the picture
//! for a problem the player can do something about, the card's memory full, the memory the card
//! shares with the PC nearly gone, or many shaders being prepared in the world; and, with `always`,
//! what holds the frame rate at all times.
//!
//! An alert shows only after its problem lasted [`SUSTAIN`] ([`SHADERS_SUSTAIN`] for the shaders)
//! and clears after [`RECOVER`] without it, so a single slow sample never pops anything up. While it
//! clears it keeps saying what raised it. After clearing, only that kind of alert waits out
//! [`COOLDOWN`] before it can start building up again.
//!
//! Full memory and shaders count as problems only when they hurt: a card nearly full or a few
//! shaders prepared while the frames keep to the cap raise nothing. Only the card past its budget
//! (Windows moving the rest into shared memory), the shared memory nearly gone, or a flood of
//! shaders are problems whatever the frame rate. Frames the processor, the card or the cap holds
//! never raise an alert.
//!
//! [`DISMISS_KEY`] (`leonida_hle`'s gameinput) puts the alerts away for the rest of the session, or
//! with `always` hides and shows the line ([`hotkey`]).
//!
//! What is there already is not said twice: Windows out of commit is `crate::low_commit`'s, on by
//! itself, and F1 and F3 have what holds the frame rate (`super::pill`), whose words the line takes.
//! It has the place of the notices (`crate::low_commit::boxed`) and comes last (`crate::fg_notice`),
//! in the world alone, never over a menu or a cutscene. With the option off nothing is read; on, a
//! look a second, at the frame line's.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use leonida_core::i18n;

/// The key that puts an alert away, as its text says.
pub const DISMISS_KEY: &str = "F11";
/// The one that opens the settings: F1, or the player's (`menu_key` in controls.ini).
static MENU_KEY: AtomicU8 = AtomicU8::new(0x70);

pub fn set_menu_key(vk: u8) {
    MENU_KEY.store(vk, Ordering::Relaxed);
}

/// Its name, for the texts that say it.
pub fn menu_key_name() -> String {
    leonida_menu::input::function_name(MENU_KEY.load(Ordering::Relaxed))
        .unwrap_or_else(|| "F1".to_owned())
}

/// True while one of the player's own keys is [`DISMISS_KEY`].
static DISMISS_OVERRIDDEN: AtomicBool = AtomicBool::new(false);

/// Says whether [`DISMISS_KEY`] does something else now, so that no alert names a key that is not theirs.
pub fn set_dismiss_overridden(overridden: bool) {
    DISMISS_OVERRIDDEN.store(overridden, Ordering::Relaxed);
}

/// A memory problem lasts this long before its alert shows.
const SUSTAIN: Duration = Duration::from_secs(5);
/// Many shaders being prepared last this long before their alert shows.
const SHADERS_SUSTAIN: Duration = Duration::from_secs(3);
/// An alert clears after its problem is gone this long.
const RECOVER: Duration = Duration::from_secs(3);
/// Time after recovery before the same problem can start sustaining again.
const COOLDOWN: Duration = Duration::from_secs(180);
/// No look for this long: the title presented nothing.
const PAUSED: Duration = Duration::from_millis(2_500);

/// The card's memory in use, as a share of its DXGI budget, that is nearly
/// full: a problem while the frame rate suffers ([`impaired`]).
const VRAM_NEAR_SHARE: f64 = 0.98;
/// RAM and pagefile left (commit headroom) under which memory is low.
const LOW_COMMIT: u64 = 2 << 30;
/// The shared GPU memory in use, as a share of its budget, that is full.
const SHARED_FULL_SHARE: f64 = 0.90;
/// Shaders in the making that are the limiter while the frame rate suffers.
const SOME_COMPILE: u64 = 4;
/// Those that are the limiter, and an alert's problem while the frame rate suffers.
const HEAVY_COMPILE: u64 = 10;
/// Those that are an alert's problem whatever the frame rate.
const FLOOD_COMPILE: u64 = 20;
/// The GPU's busy share (percent) from which it is the limit.
const GPU_BOUND_BUSY: f32 = 85.0;
/// The share of the frame cap that confirms the cap is the limit.
const CAP_SHARE: f32 = 0.95;
/// The share of the frame cap under which capped frames suffer.
const CAP_IMPAIRED: f32 = 0.90;
/// Frames a second under which frames without a cap suffer.
const UNCAPPED_IMPAIRED: f32 = 45.0;

/// `perf_alerts`: when anything is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Nothing (the default).
    Off = 0,
    /// Alerts for fixable problems only, after they last.
    Auto = 1,
    /// What holds the frame rate at all times, alerts in its place when they hold.
    Always = 2,
}

impl Mode {
    /// The mode for the `perf_alerts` option's value (`off` 0, `auto` 1, `always` 2; `None` its default).
    pub fn from_setting(value: Option<f64>) -> Mode {
        match value {
            Some(1.0) => Mode::Auto,
            Some(2.0) => Mode::Always,
            _ => Mode::Off,
        }
    }

    fn from_u8(v: u8) -> Mode {
        match v {
            1 => Mode::Auto,
            2 => Mode::Always,
            _ => Mode::Off,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Off as u8);

/// Sets `perf_alerts`; it takes effect at the next look.
pub fn set_mode(mode: Mode) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

/// `perf_alerts` as it stands.
pub fn mode() -> Mode {
    Mode::from_u8(MODE.load(Ordering::Relaxed))
}

/// A memory segment group's use and DXGI budget, bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Usage {
    used: u64,
    budget: u64,
}

impl Usage {
    fn from_group([budget, used]: [u64; 2]) -> Option<Self> {
        (budget != 0).then_some(Self { budget, used })
    }

    fn share_at_least(self, share: f64) -> bool {
        self.used as f64 >= self.budget as f64 * share
    }

    /// The text of `key` with both figures in it.
    fn said(self, key: &str) -> String {
        i18n::format(
            key,
            &[
                &i18n::decimal(&format!("{:.1}", gb(self.used))),
                &i18n::decimal(&format!("{:.1}", gb(self.budget))),
            ],
        )
    }
}

/// What one look saw.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct AdvisorSample {
    /// The title's frames a second.
    fps: Option<f32>,
    /// The GPU's busy share, percent.
    gpu_busy: Option<f32>,
    /// The card's own memory; `None` when DXGI did not say (or said no
    /// budget).
    vram: Option<Usage>,
    /// The PC's memory shared with the card; `None` likewise.
    shared: Option<Usage>,
    /// What the system could still commit (RAM + pagefile, with what that may still grow by), bytes.
    commit_left: Option<u64>,
    /// `crate::low_commit` says it by itself: no alert of ours for it.
    commit_told: bool,
    /// Shaders in the making.
    compiling: u64,
    /// The title is not in play yet: its preparation has its own word.
    startup: bool,
    /// The frame cap, frames a second.
    cap: Option<u32>,
    neural_rendering: bool,
    ray_reconstruction: bool,
    frame_generation: bool,
    upscaling: bool,
}

/// Whether the frame rate suffers: under 90% of the cap, or without one
/// under [`UNCAPPED_IMPAIRED`]. Not known is not.
fn impaired(s: &AdvisorSample) -> bool {
    let Some(fps) = s.fps else {
        return false;
    };
    match s.cap {
        Some(cap) => fps < cap as f32 * CAP_IMPAIRED,
        None => fps < UNCAPPED_IMPAIRED,
    }
}

/// The card's memory full: past its budget whatever the frame rate, which Windows makes up for by
/// moving the rest into shared GPU memory, or nearly so while the frame rate suffers.
fn vram_full(s: &AdvisorSample) -> bool {
    s.vram
        .is_some_and(|v| v.used > v.budget || (impaired(s) && v.share_at_least(VRAM_NEAR_SHARE)))
}

fn low_commit(s: &AdvisorSample) -> Option<u64> {
    s.commit_left.filter(|&left| left < LOW_COMMIT)
}

fn shared_full(s: &AdvisorSample) -> Option<Usage> {
    s.shared.filter(|u| u.share_at_least(SHARED_FULL_SHARE))
}

/// Shaders enough to be the limiter.
fn compiling(s: &AdvisorSample) -> bool {
    s.compiling >= HEAVY_COMPILE || (s.compiling >= SOME_COMPILE && impaired(s))
}

/// What the GPU-bound fix names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GpuFix {
    /// Neural Rendering is on: it costs most.
    NeuralRendering,
    /// Frame generation is off: it multiplies what is shown.
    FrameGeneration,
    EnableUpscaling,
    UpscalingMode,
}

impl GpuFix {
    fn advice(self) -> &'static str {
        match self {
            Self::NeuralRendering => "alert.card.neural",
            Self::FrameGeneration => "look.limit.card.advice",
            Self::EnableUpscaling => "alert.card.upscaling",
            Self::UpscalingMode => "look.limit.card.advice_fg",
        }
    }
}

/// Which settings can free VRAM in the current configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VramFix {
    NeuralRendering,
    RayReconstruction,
    EnableUpscaling,
    TextureDetail,
}

impl VramFix {
    fn advice(self) -> &'static str {
        match self {
            Self::NeuralRendering => "alert.vram.neural",
            Self::RayReconstruction => "alert.vram.reconstruction",
            Self::EnableUpscaling => "alert.vram.upscaling",
            Self::TextureDetail => "alert.vram.textures",
        }
    }
}

fn vram_fix(s: &AdvisorSample) -> VramFix {
    if !s.upscaling {
        VramFix::EnableUpscaling
    } else if s.neural_rendering {
        VramFix::NeuralRendering
    } else if s.ray_reconstruction {
        VramFix::RayReconstruction
    } else {
        VramFix::TextureDetail
    }
}

/// What limits the frame rate now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Diagnosis {
    /// No GPU figures yet.
    Measuring,
    VramFull {
        usage: Option<Usage>,
        fix: VramFix,
    },
    /// `left`: commit headroom.
    LowMemory {
        left: u64,
    },
    SharedFull {
        usage: Usage,
    },
    CompilingShaders {
        left: u64,
    },
    FrameCap {
        cap: u32,
    },
    GpuBound {
        fix: GpuFix,
    },
    CpuBound {
        frame_generation: bool,
    },
}

/// Classifies `s`: the card's memory, then the PC's, then the shaders in the making,
/// the frame cap, and last which of the GPU and the CPU the frames wait on.
fn diagnose(s: &AdvisorSample) -> Diagnosis {
    if vram_full(s) {
        return Diagnosis::VramFull {
            usage: s.vram,
            fix: vram_fix(s),
        };
    }
    if let Some(left) = low_commit(s) {
        return Diagnosis::LowMemory { left };
    }
    if let Some(usage) = shared_full(s) {
        return Diagnosis::SharedFull { usage };
    }
    if compiling(s) {
        return Diagnosis::CompilingShaders { left: s.compiling };
    }
    if let (Some(cap), Some(fps)) = (s.cap.filter(|&c| c > 0), s.fps)
        && fps >= cap as f32 * CAP_SHARE
    {
        return Diagnosis::FrameCap { cap };
    }
    let Some(busy) = s.gpu_busy.filter(|b| b.is_finite()) else {
        return Diagnosis::Measuring;
    };
    if busy >= GPU_BOUND_BUSY {
        let fix = if !s.upscaling {
            GpuFix::EnableUpscaling
        } else if s.neural_rendering {
            GpuFix::NeuralRendering
        } else if !s.frame_generation {
            GpuFix::FrameGeneration
        } else {
            GpuFix::UpscalingMode
        };
        Diagnosis::GpuBound { fix }
    } else {
        Diagnosis::CpuBound {
            frame_generation: s.frame_generation,
        }
    }
}

/// Whole frames are counted: a look just under 95% of the cap is still the cap's. One healthy dip is
/// allowed after a confirmed cap, without carrying that grace into the next look.
fn live_diagnosis(s: &AdvisorSample, previous_cap: &mut Option<u32>) -> Diagnosis {
    let previous = previous_cap.take();
    let diagnosis = diagnose(s);
    match diagnosis {
        Diagnosis::FrameCap { cap } => *previous_cap = Some(cap),
        Diagnosis::CpuBound { .. } | Diagnosis::GpuBound { .. } => {
            if let Some(cap) = previous
                && s.cap == Some(cap)
                && s.fps.is_some_and(|fps| fps >= cap as f32 * CAP_IMPAIRED)
            {
                return Diagnosis::FrameCap { cap };
            }
        }
        _ => {}
    }
    diagnosis
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// What is put on the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Notice {
    /// What is wrong, what to do, and the keys.
    Warning([String; 3]),
    /// What holds the frame rate, and what helps.
    Limiter([String; 2]),
}

impl Diagnosis {
    /// The line of `always`; the words of the three plain limits are F1's.
    fn limiter(&self) -> Option<Notice> {
        let text = |key: &str| i18n::text(key).to_owned();
        let [headline, tip] = match *self {
            Self::Measuring => return None,
            Self::VramFull { usage, fix } => [vram_said(usage), text(fix.advice())],
            Self::LowMemory { left } => [ram_said(left), text("alert.close_programs")],
            Self::SharedFull { usage } => {
                [usage.said("alert.shared"), text("alert.close_programs")]
            }
            Self::CompilingShaders { left } => [
                i18n::format("f3.shaders", &[&left]),
                text("alert.shaders.advice"),
            ],
            Self::FrameCap { .. } => [text("look.limit.cap"), text("look.limit.cap.advice")],
            Self::GpuBound { fix } => [text("look.limit.card"), text(fix.advice())],
            Self::CpuBound { frame_generation } => [
                text("look.limit.processor"),
                text(if frame_generation {
                    "look.limit.processor.advice_fg"
                } else {
                    "look.limit.processor.advice"
                }),
            ],
        };
        Some(Notice::Limiter([headline, tip]))
    }
}

fn vram_said(usage: Option<Usage>) -> String {
    usage.map_or_else(
        || i18n::text("alert.vram.unmeasured").to_owned(),
        |u| u.said("alert.vram"),
    )
}

fn ram_said(left: u64) -> String {
    i18n::format("alert.ram", &[&i18n::decimal(&format!("{:.1}", gb(left)))])
}

/// The problems an alert is raised for, highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlertKind {
    Vram = 0,
    Memory = 1,
    SharedMemory = 2,
    Shaders = 3,
}

const KINDS: [AlertKind; 4] = [
    AlertKind::Vram,
    AlertKind::Memory,
    AlertKind::SharedMemory,
    AlertKind::Shaders,
];

impl AlertKind {
    fn sustain(self) -> Duration {
        if self == AlertKind::Shaders {
            SHADERS_SUSTAIN
        } else {
            SUSTAIN
        }
    }
}

/// What raised an alert, with the figures of a sample that had it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cause {
    /// The card's memory; `usage` `None` when DXGI did not say.
    Vram { usage: Option<Usage>, fix: VramFix },
    /// RAM and pagefile: what could still be committed.
    LowCommit { left: u64 },
    /// The shared GPU memory.
    SharedFull { usage: Usage },
    /// Shaders in the making.
    Shaders { left: u64 },
}

/// Which alerts' problems `s` has, by [`AlertKind`], and their figures.
fn conditions(s: &AdvisorSample) -> [Option<Cause>; KINDS.len()] {
    let vram = vram_full(s).then_some(Cause::Vram {
        usage: s.vram,
        fix: vram_fix(s),
    });
    // Each cause sustains and recovers independently. A single shared-memory
    // spike must not replace a recovering commit warning or inherit its timer.
    let memory = low_commit(s)
        .filter(|_| !s.commit_told)
        .map(|left| Cause::LowCommit { left });
    let shared = shared_full(s).map(|usage| Cause::SharedFull { usage });
    let heavy = s.compiling >= FLOOD_COMPILE || (s.compiling >= HEAVY_COMPILE && impaired(s));
    let shaders = (!s.startup && heavy).then_some(Cause::Shaders { left: s.compiling });
    [vram, memory, shared, shaders]
}

/// One alert's problem over time.
#[derive(Debug, Clone, Copy)]
struct Track {
    /// Since when the problem is there, and since when it is gone.
    on_since: Option<Instant>,
    off_since: Option<Instant>,
    cooled_until: Option<Instant>,
    active: bool,
    /// The last sample's cause that had the problem: what the alert says
    /// until it clears, also while it recovers.
    cause: Option<Cause>,
}

impl Track {
    const NEW: Track = Track {
        on_since: None,
        off_since: None,
        cooled_until: None,
        active: false,
        cause: None,
    };

    fn step(&mut self, now: Instant, cause: Option<Cause>, sustain: Duration) {
        if self.cooled_until.is_some_and(|until| now < until) {
            return;
        }
        self.cooled_until = None;
        if let Some(cause) = cause {
            self.cause = Some(cause);
            self.off_since = None;
            let since = *self.on_since.get_or_insert(now);
            if !self.active && now.duration_since(since) >= sustain {
                self.active = true;
            }
        } else {
            self.on_since = None;
            if self.active {
                let since = *self.off_since.get_or_insert(now);
                if now.duration_since(since) >= RECOVER {
                    self.active = false;
                    self.off_since = None;
                    self.cooled_until = Some(now + COOLDOWN);
                }
            }
            if !self.active {
                self.cause = None;
            }
        }
    }
}

/// The alerts' state: hysteresis per problem, and the player's choices.
#[derive(Debug)]
struct Alerts {
    tracks: [Track; KINDS.len()],
    /// Put away with [`DISMISS_KEY`] for the session (`auto`).
    dismissed: bool,
    /// The line hidden with [`DISMISS_KEY`] (`always`).
    bar_hidden: bool,
    /// The alert shown after the last step.
    shown: Option<AlertKind>,
}

impl Alerts {
    const fn new() -> Alerts {
        Alerts {
            tracks: [Track::NEW; KINDS.len()],
            dismissed: false,
            bar_hidden: false,
            shown: None,
        }
    }

    fn step_sample(&mut self, now: Instant, sample: &AdvisorSample, mode: Mode) {
        self.step(now, conditions(sample), mode);
        // Turning off a feature may itself relieve pressure. While the
        // warning recovers, keep its figures but drop advice to turn it off.
        let vram = &mut self.tracks[AlertKind::Vram as usize];
        if vram.off_since.is_some()
            && let Some(Cause::Vram { fix, .. }) = &mut vram.cause
        {
            *fix = vram_fix(sample);
        }
    }

    /// Steps by one sample's [`conditions`] at `now`; the alert to show.
    fn step(
        &mut self,
        now: Instant,
        on: [Option<Cause>; KINDS.len()],
        mode: Mode,
    ) -> Option<AlertKind> {
        for (track, (kind, cause)) in self.tracks.iter_mut().zip(KINDS.into_iter().zip(on)) {
            track.step(now, cause, kind.sustain());
        }
        self.shown = match mode {
            Mode::Off => None,
            Mode::Auto if self.dismissed => None,
            Mode::Always if self.bar_hidden => None,
            Mode::Auto | Mode::Always => KINDS
                .into_iter()
                .zip(self.tracks)
                .find(|(_, t)| t.active)
                .map(|(k, _)| k),
        };
        self.shown
    }

    /// No frames were presented: a problem not shown yet starts lasting
    /// again from the next sample, so a pause never counts towards it.
    fn pause(&mut self) {
        for track in &mut self.tracks {
            if !track.active {
                track.on_since = None;
                track.off_since = None;
                track.cause = None;
            }
        }
    }

    /// [`DISMISS_KEY`] was pressed: an alert shown is dismissed for the
    /// session (`auto`), the line is hidden or shown again (`always`).
    /// Whether the press did anything (else the title keeps the key).
    fn hotkey(&mut self, mode: Mode) -> bool {
        match mode {
            Mode::Always => {
                self.bar_hidden = !self.bar_hidden;
                if self.bar_hidden {
                    self.shown = None;
                }
                true
            }
            Mode::Auto if self.shown.is_some() => {
                self.shown = None;
                self.dismissed = true;
                true
            }
            Mode::Auto | Mode::Off => false,
        }
    }

    /// What is put on the picture: the alert shown, with what raised it, else
    /// what holds the frame rate with `always`, else nothing.
    fn banner(&self, mode: Mode, diagnosis: &Diagnosis) -> Option<Notice> {
        match (self.shown, mode) {
            (Some(kind), _) => self.tracks[kind as usize]
                .cause
                .map(|cause| cause.warning(DISMISS_OVERRIDDEN.load(Ordering::Relaxed))),
            (None, Mode::Always) if !self.bar_hidden => diagnosis.limiter(),
            _ => None,
        }
    }
}

impl Cause {
    fn warning(self, dismiss_overridden: bool) -> Notice {
        let (headline, advice) = match self {
            Self::Vram { usage, fix } => (vram_said(usage), fix.advice()),
            Self::LowCommit { left } => (ram_said(left), "alert.close_programs"),
            Self::SharedFull { usage } => (usage.said("alert.shared"), "alert.close_programs"),
            Self::Shaders { left } => {
                (i18n::format("f3.shaders", &[&left]), "alert.shaders.advice")
            }
        };
        let keys = if dismiss_overridden {
            i18n::format("alert.keys_settings", &[&menu_key_name()])
        } else {
            i18n::format("alert.keys", &[&menu_key_name(), &DISMISS_KEY])
        };
        Notice::Warning([headline, i18n::text(advice).to_owned(), keys])
    }
}

/// `notice` as the overlay draws it: the notices' box, its first line amber for a warning, white for the line of
/// `always`.
fn drawing(notice: &Notice) -> Vec<leonida_menu::overlay::Cmd> {
    use leonida_menu::overlay::Cmd;
    let boxed = |lines: &[String]| {
        crate::low_commit::boxed(&lines.iter().map(String::as_str).collect::<Vec<_>>())
    };
    match notice {
        Notice::Warning(lines) => boxed(lines),
        Notice::Limiter(lines) => {
            let mut cmds = boxed(lines);
            if let Some(Cmd::Text { colour, .. }) = cmds.get_mut(1) {
                *colour = [240, 240, 240, 255];
            }
            cmds
        }
    }
}

/// What [`second`] keeps, shared with [`hotkey`].
struct Shared {
    alerts: Alerts,
    previous_cap: Option<u32>,
    /// The last look; none while the option is off.
    last: Option<Instant>,
    /// What is on the picture.
    drawn: Option<Notice>,
}

static STATE: Mutex<Shared> = Mutex::new(Shared {
    alerts: Alerts::new(),
    previous_cap: None,
    last: None,
    drawn: None,
});

/// [`DISMISS_KEY`] was pressed (`leonida_hle`'s gameinput). Whether it did
/// anything; if not the title keeps the key.
pub fn hotkey() -> bool {
    let mode = mode();
    if mode == Mode::Off || DISMISS_OVERRIDDEN.load(Ordering::Relaxed) {
        return false;
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !state.alerts.hotkey(mode) {
        return false;
    }
    tracing::info!(
        ?mode,
        "performance alerts: {DISMISS_KEY} pressed, put away or shown again"
    );
    if state.alerts.shown.is_none() && state.drawn.take().is_some() {
        crate::low_commit::show(Vec::new());
    }
    true
}

/// What the alerts' state says for the settings menu; empty with nothing
/// to say.
pub fn status() -> String {
    let mode = mode();
    if mode == Mode::Off {
        return String::new();
    }
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    match mode {
        Mode::Auto if state.alerts.dismissed => i18n::text("status.alerts_put_away").to_owned(),
        Mode::Always if state.alerts.bar_hidden => {
            i18n::format("status.alerts_hidden", &[&DISMISS_KEY])
        }
        _ => String::new(),
    }
}

/// Once a second, by the notices' turn (`crate::fg_notice::second`), the last of them: `taken` when another has the
/// place, or had it a moment ago.
pub(crate) fn second(taken: bool) {
    let mode = mode();
    let now = Instant::now();
    if mode == Mode::Off {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if state.last.take().is_some() {
            state.previous_cap = None;
            state.alerts.step(now, [None; KINDS.len()], mode);
            if state.drawn.take().is_some() && !taken {
                crate::low_commit::show(Vec::new());
            }
        }
        return;
    }
    let sample = gather();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if state
        .last
        .replace(now)
        .is_some_and(|then| now.duration_since(then) > PAUSED)
    {
        state.previous_cap = None;
        state.alerts.pause();
    }
    let diagnosis = live_diagnosis(&sample, &mut state.previous_cap);
    let before = state.alerts.shown;
    state.alerts.step_sample(now, &sample, mode);
    // (The title's own memory is read for the world: only where there is something to say.)
    let banner = state
        .alerts
        .banner(mode, &diagnosis)
        .filter(|_| !taken && crate::rt_notice::in_the_world());
    if taken {
        // Its box took the place of ours.
        state.drawn = None;
        return;
    }
    if banner == state.drawn {
        return;
    }
    crate::low_commit::show(banner.as_ref().map(drawing).unwrap_or_default());
    if let Some(kind) = state.alerts.shown.filter(|kind| before != Some(*kind))
        && let Some(Notice::Warning([headline, ..])) = &banner
    {
        tracing::info!(?kind, %headline, "performance alerts: said on the screen (perf_alerts)");
    }
    state.drawn = banner;
}

/// The figures of one look: the system's memory queries and the layer's own.
fn gather() -> AdvisorSample {
    let groups = crate::host::host_if_initialized().and_then(|h| h.video_memory_groups());
    let usage = |group: usize| groups.and_then(|g| Usage::from_group([g[group][0], g[group][1]]));
    let cap = crate::frame::paced_fps();
    AdvisorSample {
        fps: super::pill::fps_now(),
        gpu_busy: super::pill::card_busy().map(|busy| busy as f32 * 100.0),
        vram: usage(0),
        shared: usage(1),
        commit_left: crate::low_commit::left(LOW_COMMIT),
        commit_told: crate::low_commit::watched(),
        compiling: crate::pipeline::compiling(),
        startup: !crate::pipeline::in_play(),
        cap: (cap < 1000.0)
            .then(|| cap.round() as u32)
            .filter(|&c| c > 0),
        neural_rendering: crate::dlssnr::asked(),
        ray_reconstruction: crate::rr::runs() == Some(true),
        frame_generation: super::perf::generation() > 1,
        upscaling: crate::dlss::on(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;
    /// The looks of these tests are half a second apart.
    const TICK: Duration = Duration::from_millis(500);

    fn usage(used: u64, budget: u64) -> Option<Usage> {
        Some(Usage { used, budget })
    }

    /// A healthy GPU-bound frame on a 16 GB card with plenty of RAM.
    fn healthy() -> AdvisorSample {
        AdvisorSample {
            fps: Some(55.0),
            gpu_busy: Some(97.0),
            vram: usage(9 * GB, 15 * GB),
            shared: usage(GB / 2, 16 * GB),
            commit_left: Some(20 * GB),
            commit_told: false,
            compiling: 0,
            startup: false,
            cap: None,
            neural_rendering: false,
            ray_reconstruction: false,
            frame_generation: true,
            upscaling: true,
        }
    }

    /// The card past its budget.
    fn full() -> AdvisorSample {
        AdvisorSample {
            vram: usage(16 * GB, 15 * GB),
            ..healthy()
        }
    }

    /// Steady at a 60 FPS cap, the GPU half busy.
    fn capped() -> AdvisorSample {
        AdvisorSample {
            cap: Some(60),
            fps: Some(60.0),
            gpu_busy: Some(50.0),
            ..healthy()
        }
    }

    #[test]
    fn a_single_short_tick_at_the_real_frame_cap_does_not_flash_cpu_advice() {
        for frame_generation in [false, true] {
            let steady = AdvisorSample {
                cap: Some(40),
                fps: Some(40.0),
                gpu_busy: Some(63.0),
                frame_generation,
                ..healthy()
            };
            let capped = Diagnosis::FrameCap { cap: 40 };
            let mut previous = None;
            for fps in [19.0 / 0.501, 37.0, 36.0] {
                let dip = AdvisorSample {
                    fps: Some(fps),
                    ..steady
                };
                assert_eq!(live_diagnosis(&steady, &mut previous), capped);
                assert_eq!(live_diagnosis(&dip, &mut previous), capped);
                assert_eq!(live_diagnosis(&steady, &mut previous), capped);
                assert_eq!(live_diagnosis(&dip, &mut previous), capped);
                assert!(matches!(
                    live_diagnosis(&dip, &mut previous),
                    Diagnosis::CpuBound { .. }
                ));
            }
        }
    }

    #[test]
    fn cap_grace_never_masks_a_large_drop_another_cap_or_higher_priority_advice() {
        let dip = AdvisorSample {
            fps: Some(56.0),
            ..capped()
        };
        for sample in [
            AdvisorSample {
                fps: Some(45.0),
                ..dip
            },
            AdvisorSample {
                fps: Some(53.9),
                gpu_busy: Some(96.0),
                ..dip
            },
            AdvisorSample {
                cap: Some(40),
                fps: Some(37.0),
                ..dip
            },
            AdvisorSample { cap: None, ..dip },
            AdvisorSample { fps: None, ..dip },
            AdvisorSample {
                vram: full().vram,
                ..dip
            },
            AdvisorSample {
                compiling: 10,
                ..dip
            },
            AdvisorSample {
                commit_left: Some(GB),
                ..dip
            },
        ] {
            let mut previous = Some(60);
            assert_eq!(
                live_diagnosis(&sample, &mut previous),
                diagnose(&sample),
                "{sample:?}"
            );
            assert_eq!(previous, None);
        }
    }

    /// Which alerts' problems `s` has.
    fn on(s: &AdvisorSample) -> [bool; KINDS.len()] {
        conditions(s).map(|c| c.is_some())
    }

    /// Causes for the problems `on` names, as a sample would give.
    fn causes(on: [bool; KINDS.len()]) -> [Option<Cause>; KINDS.len()] {
        let [vram, memory, shared, shaders] = on;
        [
            vram.then_some(Cause::Vram {
                usage: usage(15 * GB, 15 * GB),
                fix: VramFix::TextureDetail,
            }),
            memory.then_some(Cause::LowCommit { left: GB }),
            shared.then_some(Cause::SharedFull {
                usage: Usage {
                    used: 15 * GB,
                    budget: 16 * GB,
                },
            }),
            shaders.then_some(Cause::Shaders { left: 50 }),
        ]
    }

    #[test]
    fn diagnose_names_every_limiter_in_priority_order() {
        let s = healthy();
        assert_eq!(
            diagnose(&s),
            Diagnosis::GpuBound {
                fix: GpuFix::UpscalingMode
            }
        );
        let nr = AdvisorSample {
            neural_rendering: true,
            ..s
        };
        assert_eq!(
            diagnose(&nr),
            Diagnosis::GpuBound {
                fix: GpuFix::NeuralRendering
            }
        );
        let no_fg = AdvisorSample {
            frame_generation: false,
            ..s
        };
        assert_eq!(
            diagnose(&no_fg),
            Diagnosis::GpuBound {
                fix: GpuFix::FrameGeneration
            }
        );
        let bare = AdvisorSample {
            upscaling: false,
            ..s
        };
        assert_eq!(
            diagnose(&bare),
            Diagnosis::GpuBound {
                fix: GpuFix::EnableUpscaling
            }
        );
        let cpu = AdvisorSample {
            gpu_busy: Some(54.0),
            frame_generation: false,
            ..s
        };
        assert_eq!(
            diagnose(&cpu),
            Diagnosis::CpuBound {
                frame_generation: false
            }
        );
        let capped = AdvisorSample {
            cap: Some(60),
            fps: Some(59.4),
            gpu_busy: Some(40.0),
            ..s
        };
        assert_eq!(diagnose(&capped), Diagnosis::FrameCap { cap: 60 });
        let under_cap = AdvisorSample {
            cap: Some(60),
            fps: Some(50.0),
            ..s
        };
        assert!(matches!(diagnose(&under_cap), Diagnosis::GpuBound { .. }));
        // Ten shaders are the limiter even at the cap; four only below it.
        let compiling = AdvisorSample {
            compiling: 10,
            ..capped
        };
        assert_eq!(
            diagnose(&compiling),
            Diagnosis::CompilingShaders { left: 10 }
        );
        assert_eq!(
            diagnose(&AdvisorSample {
                compiling: 4,
                ..capped
            }),
            Diagnosis::FrameCap { cap: 60 }
        );
        let dipping = AdvisorSample {
            compiling: 4,
            fps: Some(40.0),
            ..capped
        };
        assert_eq!(diagnose(&dipping), Diagnosis::CompilingShaders { left: 4 });
        let shared = AdvisorSample {
            shared: usage(15 * GB, 16 * GB),
            ..compiling
        };
        assert_eq!(
            diagnose(&shared),
            Diagnosis::SharedFull {
                usage: Usage {
                    used: 15 * GB,
                    budget: 16 * GB
                }
            }
        );
        let commit = AdvisorSample {
            commit_left: Some(GB + GB / 2),
            ..shared
        };
        assert_eq!(
            diagnose(&commit),
            Diagnosis::LowMemory { left: GB + GB / 2 }
        );
        // Past its budget the card spills whatever the frame rate.
        let vram = AdvisorSample {
            vram: usage(15 * GB + 1, 15 * GB),
            ..commit
        };
        assert_eq!(
            diagnose(&vram),
            Diagnosis::VramFull {
                usage: vram.vram,
                fix: VramFix::TextureDetail
            }
        );
        let unknown = AdvisorSample {
            gpu_busy: None,
            ..s
        };
        assert_eq!(diagnose(&unknown), Diagnosis::Measuring);
        let nan = AdvisorSample {
            gpu_busy: Some(f32::NAN),
            ..s
        };
        assert_eq!(diagnose(&nan), Diagnosis::Measuring);
    }

    #[test]
    fn thresholds_sit_where_the_design_puts_them() {
        let s = healthy();
        let at = AdvisorSample {
            vram: usage(98 * GB, 100 * GB),
            fps: Some(44.9),
            ..s
        };
        let under = AdvisorSample {
            vram: usage(98 * GB - 1, 100 * GB),
            ..at
        };
        assert!(vram_full(&at) && !vram_full(&under));
        assert!(!vram_full(&AdvisorSample {
            fps: Some(45.0),
            ..at
        }));
        assert!(!vram_full(&AdvisorSample { fps: None, ..at }));
        assert!(vram_full(&AdvisorSample {
            vram: usage(100 * GB + 1, 100 * GB),
            fps: Some(60.0),
            ..s
        }));
        assert!(!vram_full(&AdvisorSample {
            vram: usage(100 * GB, 100 * GB),
            fps: Some(60.0),
            ..s
        }));
        // Capped, the frames suffer under 90% of the cap.
        assert!(impaired(&AdvisorSample {
            cap: Some(60),
            fps: Some(53.9),
            ..s
        }));
        assert!(!impaired(&AdvisorSample {
            cap: Some(60),
            fps: Some(54.0),
            ..s
        }));
        assert!(!impaired(&AdvisorSample {
            cap: Some(30),
            fps: Some(30.0),
            ..s
        }));
        // Under 2 GB of commit headroom is low.
        assert!(
            low_commit(&AdvisorSample {
                commit_left: Some(2 * GB - 1),
                ..s
            })
            .is_some()
        );
        assert!(
            low_commit(&AdvisorSample {
                commit_left: Some(2 * GB),
                ..s
            })
            .is_none()
        );
        assert!(
            low_commit(&AdvisorSample {
                commit_left: None,
                ..s
            })
            .is_none()
        );
        // 90% of the shared budget is full; unknown is never full.
        assert!(
            shared_full(&AdvisorSample {
                shared: usage(9 * GB, 10 * GB),
                ..s
            })
            .is_some()
        );
        assert!(
            shared_full(&AdvisorSample {
                shared: usage(9 * GB - 1, 10 * GB),
                ..s
            })
            .is_none()
        );
        assert!(shared_full(&AdvisorSample { shared: None, ..s }).is_none());
        // Heavy compilation: twenty shaders, or ten while the frames suffer, once the title is in play.
        assert_eq!(
            on(&AdvisorSample { compiling: 20, ..s }),
            [false, false, false, true]
        );
        assert_eq!(
            on(&AdvisorSample { compiling: 19, ..s }),
            [false; KINDS.len()]
        );
        assert_eq!(
            on(&AdvisorSample {
                compiling: 10,
                fps: Some(30.0),
                ..s
            }),
            [false, false, false, true]
        );
        assert_eq!(
            on(&AdvisorSample {
                compiling: 9,
                fps: Some(30.0),
                ..s
            }),
            [false; KINDS.len()]
        );
        assert_eq!(
            on(&AdvisorSample {
                compiling: 500,
                startup: true,
                ..s
            }),
            [false; KINDS.len()]
        );
        // GPU-bound from 85% busy.
        assert!(matches!(
            diagnose(&AdvisorSample {
                gpu_busy: Some(85.0),
                ..s
            }),
            Diagnosis::GpuBound { .. }
        ));
        assert!(matches!(
            diagnose(&AdvisorSample {
                gpu_busy: Some(84.9),
                ..s
            }),
            Diagnosis::CpuBound { .. }
        ));
        // What `crate::low_commit` says by itself is no alert of ours, and still what holds the frames.
        let low = AdvisorSample {
            commit_left: Some(GB),
            ..s
        };
        assert_eq!(on(&low), [false, true, false, false]);
        assert_eq!(
            on(&AdvisorSample {
                commit_told: true,
                ..low
            }),
            [false; KINDS.len()]
        );
        assert_eq!(
            diagnose(&AdvisorSample {
                commit_told: true,
                ..low
            }),
            Diagnosis::LowMemory { left: GB }
        );
    }

    #[test]
    fn healthy_cpu_gpu_and_capped_frames_never_raise_an_alert() {
        let s = healthy();
        for sample in [
            s,
            AdvisorSample {
                gpu_busy: Some(30.0),
                ..s
            },
            AdvisorSample {
                cap: Some(30),
                fps: Some(30.0),
                ..s
            },
            AdvisorSample { compiling: 5, ..s },
            AdvisorSample { compiling: 15, ..s },
        ] {
            assert_eq!(on(&sample), [false; KINDS.len()], "{sample:?}");
            let mut alerts = Alerts::new();
            let t0 = Instant::now();
            for n in 0..60 {
                for mode in [Mode::Auto, Mode::Always] {
                    assert_eq!(alerts.step(t0 + TICK * n, conditions(&sample), mode), None);
                }
            }
        }
    }

    #[test]
    fn a_dip_below_a_30_fps_cap_needs_very_little_headroom() {
        let dip = AdvisorSample {
            cap: Some(30),
            fps: Some(26.5),
            vram: usage(69 * GB / 10, 71 * GB / 10),
            ..healthy()
        };
        assert!(impaired(&dip));
        assert!(!vram_full(&dip));
        assert!(!matches!(diagnose(&dip), Diagnosis::VramFull { .. }));
        assert_eq!(on(&dip), [false; KINDS.len()]);
        assert!(vram_full(&AdvisorSample {
            vram: usage(7 * GB, 71 * GB / 10),
            ..dip
        }));
        for fps in [Some(30.0), Some(26.5), None] {
            assert!(vram_full(&AdvisorSample {
                fps,
                vram: usage(71 * GB / 10 + 1, 71 * GB / 10),
                ..dip
            }));
        }
    }

    #[test]
    fn steady_capped_frames_with_a_full_card_or_a_few_shaders_stay_fps_cap() {
        let s = capped();
        let near = usage((14.4 * GB as f64) as u64, 15 * GB);
        let mut cases = vec![
            AdvisorSample { vram: near, ..s },
            AdvisorSample {
                vram: usage(15 * GB, 15 * GB),
                ..s
            },
        ];
        for compiling in [1, 2, 3] {
            cases.push(AdvisorSample { compiling, ..s });
            cases.push(AdvisorSample {
                compiling,
                vram: near,
                ..s
            });
        }
        for sample in cases {
            assert_eq!(
                diagnose(&sample),
                Diagnosis::FrameCap { cap: 60 },
                "{sample:?}"
            );
            assert_eq!(on(&sample), [false; KINDS.len()], "{sample:?}");
            let mut alerts = Alerts::new();
            let t0 = Instant::now();
            for n in 0..60 {
                assert_eq!(
                    alerts.step(t0 + TICK * n, conditions(&sample), Mode::Auto),
                    None,
                    "{sample:?}"
                );
            }
        }
    }

    /// Steps `alerts` every tick from `from` for `ticks`, `on` throughout.
    fn run(
        alerts: &mut Alerts,
        from: Instant,
        ticks: u32,
        on: [bool; KINDS.len()],
        mode: Mode,
    ) -> Vec<Option<AlertKind>> {
        (0..ticks)
            .map(|n| alerts.step(from + TICK * n, causes(on), mode))
            .collect()
    }

    #[test]
    fn an_alert_shows_after_five_sustained_seconds_and_clears_after_three() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        let vram = [true, false, false, false];
        let shown = run(&mut alerts, t0, 11, vram, Mode::Auto);
        // Ten ticks (4.5 s) shown nothing; the eleventh, at 5 s, the alert.
        assert!(shown[..10].iter().all(Option::is_none));
        assert_eq!(shown[10], Some(AlertKind::Vram));
        // Recovery: still shown for less than three seconds without it.
        let t1 = t0 + TICK * 11;
        let shown = run(&mut alerts, t1, 7, [false; KINDS.len()], Mode::Auto);
        assert!(
            shown[..6].iter().all(|s| *s == Some(AlertKind::Vram)),
            "{shown:?}"
        );
        assert_eq!(shown[6], None);
        assert!(alerts.tracks.iter().all(|t| t.cause.is_none()));
    }

    #[test]
    fn recovered_alert_waits_out_cooldown_then_sustains_again_even_after_pause() {
        let full = full();
        let t0 = Instant::now();
        let recovering = t0 + SUSTAIN + TICK;
        let cleared = recovering + RECOVER;
        let until = cleared + Duration::from_secs(180);
        for mode in [Mode::Auto, Mode::Always] {
            let mut alerts = Alerts::new();
            assert_eq!(alerts.step(t0, conditions(&full), mode), None);
            assert_eq!(
                alerts.step(t0 + SUSTAIN, conditions(&full), mode),
                Some(AlertKind::Vram)
            );
            assert_eq!(
                alerts.step(recovering, conditions(&healthy()), mode),
                Some(AlertKind::Vram)
            );
            assert_eq!(alerts.step(cleared, conditions(&healthy()), mode), None);
            alerts.pause();
            for now in [cleared + TICK, cleared + TICK + SUSTAIN, until - TICK] {
                assert_eq!(alerts.step(now, conditions(&full), mode), None);
                assert_eq!(alerts.tracks[AlertKind::Vram as usize].on_since, None);
            }
            let diagnosis = diagnose(&full);
            assert!(matches!(diagnosis, Diagnosis::VramFull { .. }));
            let bar = if mode == Mode::Always {
                diagnosis.limiter()
            } else {
                None
            };
            assert_eq!(alerts.banner(mode, &diagnosis), bar);
            assert_eq!(alerts.step(until, conditions(&full), mode), None);
            assert_eq!(
                alerts.step(until + SUSTAIN - TICK, conditions(&full), mode),
                None
            );
            assert_eq!(
                alerts.step(until + SUSTAIN, conditions(&full), mode),
                Some(AlertKind::Vram)
            );
        }
    }

    #[test]
    fn another_kind_can_alert_during_vram_cooldown() {
        let mut alerts = Alerts::new();
        let t0 = Instant::now();
        run(&mut alerts, t0, 11, [true, false, false, false], Mode::Auto);
        run(
            &mut alerts,
            t0 + TICK * 11,
            7,
            [false; KINDS.len()],
            Mode::Auto,
        );
        let shown = run(
            &mut alerts,
            t0 + TICK * 18,
            11,
            [true, true, false, false],
            Mode::Auto,
        );
        assert_eq!(shown[10], Some(AlertKind::Memory));
    }

    #[test]
    fn a_recovering_alert_keeps_saying_what_raised_it() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        // RAM and pagefile run low; the shared GPU memory is fine.
        let low = AdvisorSample {
            commit_left: Some((1.4 * GB as f64) as u64),
            ..healthy()
        };
        for n in 0..11 {
            alerts.step(t0 + TICK * n, conditions(&low), Mode::Auto);
        }
        assert_eq!(alerts.shown, Some(AlertKind::Memory));
        let said = alerts.banner(Mode::Auto, &diagnose(&low)).unwrap();
        assert!(
            matches!(&said, Notice::Warning([headline, ..]) if headline.contains("1.4")),
            "{said:?}"
        );
        // Solved: while the alert clears it says the same, never something
        // made of the healthy sample's figures.
        let fine = healthy();
        for n in 11..17 {
            assert_eq!(
                alerts.step(t0 + TICK * n, conditions(&fine), Mode::Auto),
                Some(AlertKind::Memory)
            );
            assert_eq!(alerts.banner(Mode::Auto, &diagnose(&fine)).unwrap(), said);
        }
        assert_eq!(
            alerts.step(t0 + TICK * 17, conditions(&fine), Mode::Auto),
            None
        );
        // A cause that holds again replaces the figures it says.
        let lower = AdvisorSample {
            commit_left: Some(GB / 2),
            ..healthy()
        };
        let mut alerts = Alerts::new();
        for n in 0..11 {
            alerts.step(t0 + TICK * n, conditions(&low), Mode::Auto);
        }
        alerts.step(t0 + TICK * 11, conditions(&lower), Mode::Auto);
        let banner = alerts.banner(Mode::Auto, &diagnose(&lower)).unwrap();
        assert!(
            matches!(&banner, Notice::Warning([headline, ..]) if headline.contains("0.5")),
            "{banner:?}"
        );
    }

    #[test]
    fn a_new_memory_cause_must_sustain_while_the_previous_one_recovers() {
        let mut alerts = Alerts::new();
        let t0 = Instant::now();
        let low = AdvisorSample {
            commit_left: Some(GB),
            ..healthy()
        };
        let shared = AdvisorSample {
            shared: usage(15 * GB, 16 * GB),
            commit_left: None,
            ..healthy()
        };
        for n in 0..11 {
            alerts.step(t0 + TICK * n, conditions(&low), Mode::Auto);
        }
        for n in 11..=21 {
            let expected = match n {
                11..=16 => Some(AlertKind::Memory),
                17..=20 => None,
                _ => Some(AlertKind::SharedMemory),
            };
            assert_eq!(
                alerts.step(t0 + TICK * n, conditions(&shared), Mode::Auto),
                expected
            );
        }
        let banner = alerts.banner(Mode::Auto, &diagnose(&shared));
        alerts.step(t0 + TICK * 22, conditions(&healthy()), Mode::Auto);
        assert_eq!(alerts.banner(Mode::Auto, &diagnose(&healthy())), banner);
    }

    #[test]
    fn while_it_recovers_the_advice_follows_what_is_on() {
        let mut alerts = Alerts::new();
        let t0 = Instant::now();
        let nr = AdvisorSample {
            neural_rendering: true,
            ..full()
        };
        for n in 0..11 {
            alerts.step_sample(t0 + TICK * n, &nr, Mode::Auto);
        }
        let fix = |alerts: &Alerts| match alerts.tracks[AlertKind::Vram as usize].cause {
            Some(Cause::Vram { fix, usage }) => (fix, usage),
            other => panic!("{other:?}"),
        };
        assert_eq!(fix(&alerts), (VramFix::NeuralRendering, full().vram));
        alerts.step_sample(t0 + TICK * 11, &healthy(), Mode::Auto);
        assert_eq!(
            fix(&alerts),
            (VramFix::TextureDetail, full().vram),
            "turned off: its figures, other advice"
        );
    }

    #[test]
    fn figures_dxgi_did_not_give_are_not_made_up() {
        let s = AdvisorSample {
            vram: None,
            shared: None,
            fps: Some(10.0),
            ..healthy()
        };
        assert_eq!(on(&s), [false; KINDS.len()]);
        assert_eq!(Usage::from_group([0, GB]), None);
        let Notice::Warning([headline, ..]) = (Cause::Vram {
            usage: None,
            fix: VramFix::TextureDetail,
        })
        .warning(false) else {
            panic!("missing VRAM warning")
        };
        assert!(
            !headline.contains(|c: char| c.is_ascii_digit()),
            "{headline}"
        );
    }

    #[test]
    fn heavy_shader_compilation_shows_after_three_seconds() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        let shown = run(&mut alerts, t0, 7, [false, false, false, true], Mode::Auto);
        assert!(shown[..6].iter().all(Option::is_none));
        assert_eq!(shown[6], Some(AlertKind::Shaders));
    }

    #[test]
    fn a_pause_in_presenting_never_counts_towards_an_alert() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        run(&mut alerts, t0, 9, [true, false, false, false], Mode::Auto);
        alerts.pause();
        // Seconds later the problem has to last its five seconds again.
        let shown = run(
            &mut alerts,
            t0 + TICK * 30,
            11,
            [true, false, false, false],
            Mode::Auto,
        );
        assert!(shown[..10].iter().all(Option::is_none), "{shown:?}");
        assert_eq!(shown[10], Some(AlertKind::Vram));
        // A shown alert stays through a pause.
        alerts.pause();
        assert_eq!(
            alerts.step(
                t0 + TICK * 60,
                causes([true, false, false, false]),
                Mode::Auto
            ),
            Some(AlertKind::Vram)
        );
    }

    #[test]
    fn one_sample_spikes_never_flicker() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        // A spike every other tick never lasts: nothing shows.
        for n in 0..100 {
            let on = [n % 2 == 0, n % 3 == 0, false, n % 2 == 1];
            assert_eq!(
                alerts.step(t0 + TICK * n, causes(on), Mode::Auto),
                None,
                "tick {n}"
            );
        }
        // Shown, a single calm sample in the problem does not clear it.
        let t1 = t0 + TICK * 100;
        let mut alerts = Alerts::new();
        run(&mut alerts, t1, 11, [true, false, false, false], Mode::Auto);
        for n in 11..60 {
            let on = [n % 4 != 0, false, false, false];
            assert_eq!(
                alerts.step(t1 + TICK * n, causes(on), Mode::Auto),
                Some(AlertKind::Vram),
                "tick {n}"
            );
        }
    }

    #[test]
    fn the_highest_priority_active_alert_shows() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        // Shaders first, then the card's memory joins and outlasts it.
        run(&mut alerts, t0, 7, [false, false, false, true], Mode::Auto);
        let shown = run(
            &mut alerts,
            t0 + TICK * 7,
            11,
            [true, false, false, true],
            Mode::Auto,
        );
        assert_eq!(shown[0], Some(AlertKind::Shaders));
        assert_eq!(shown[10], Some(AlertKind::Vram));
    }

    #[test]
    fn dismissing_hides_alerts_for_the_session_in_auto() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        // Nothing shown: the key is the title's.
        assert!(!alerts.hotkey(Mode::Auto));
        run(&mut alerts, t0, 11, [true, false, false, false], Mode::Auto);
        assert_eq!(alerts.shown, Some(AlertKind::Vram));
        assert!(alerts.hotkey(Mode::Auto));
        assert_eq!(alerts.shown, None);
        // Not again this session, whatever comes.
        let shown = run(
            &mut alerts,
            t0 + TICK * 11,
            40,
            [true, true, true, true],
            Mode::Auto,
        );
        assert!(shown.iter().all(Option::is_none));
        assert!(!alerts.hotkey(Mode::Auto));
        assert!(!alerts.hotkey(Mode::Off));
    }

    #[test]
    fn always_shows_the_bar_and_the_key_toggles_it() {
        let s = healthy();
        let d = diagnose(&s);
        let mut alerts = Alerts::new();
        let t0 = Instant::now();
        alerts.step(t0, conditions(&s), Mode::Always);
        assert_eq!(alerts.banner(Mode::Always, &d), d.limiter());
        assert!(d.limiter().is_some());
        assert_eq!(alerts.banner(Mode::Always, &Diagnosis::Measuring), None);
        assert_eq!(alerts.banner(Mode::Auto, &d), None);
        assert_eq!(alerts.banner(Mode::Off, &d), None);
        assert!(alerts.hotkey(Mode::Always));
        assert_eq!(alerts.banner(Mode::Always, &d), None);
        // Hidden, alerts stay hidden too.
        let full = full();
        let shown: Vec<_> = (0..20)
            .map(|n| alerts.step(t0 + TICK * n, conditions(&full), Mode::Always))
            .collect();
        assert!(shown.iter().all(Option::is_none));
        assert!(alerts.hotkey(Mode::Always));
        // Shown again, the alert takes the bar's place, and names both keys.
        assert_eq!(
            alerts.step(t0 + TICK * 20, conditions(&full), Mode::Always),
            Some(AlertKind::Vram)
        );
        let Some(Notice::Warning([headline, detail, keys])) =
            alerts.banner(Mode::Always, &diagnose(&full))
        else {
            panic!("expected a warning")
        };
        assert!(
            headline.contains("16.0") && headline.contains("15.0"),
            "{headline}"
        );
        assert_eq!(detail, i18n::text("alert.vram.textures"));
        assert!(keys.contains("F1:") && keys.contains(DISMISS_KEY), "{keys}");
        // When another shortcut has the key, it is not named.
        let cause = alerts.tracks[AlertKind::Vram as usize]
            .cause
            .expect("vram cause");
        let Notice::Warning([_, _, keys]) = cause.warning(true) else {
            panic!("expected a warning")
        };
        assert!(
            keys.contains("F1:") && !keys.contains(DISMISS_KEY),
            "{keys}"
        );
    }

    #[test]
    fn off_never_shows_but_keeps_tracking() {
        let t0 = Instant::now();
        let mut alerts = Alerts::new();
        let shown = run(&mut alerts, t0, 20, [true, true, true, true], Mode::Off);
        assert!(shown.iter().all(Option::is_none));
        assert_eq!(alerts.banner(Mode::Off, &diagnose(&full())), None);
        // Switched to auto mid-problem, it shows at the next sample.
        assert_eq!(
            alerts.step(
                t0 + TICK * 20,
                causes([true, false, false, false]),
                Mode::Auto
            ),
            Some(AlertKind::Vram)
        );
    }

    /// Off by itself: the picture is the one of before the option.
    #[test]
    fn mode_follows_the_setting_values() {
        assert_eq!(Mode::from_setting(None), Mode::Off);
        assert_eq!(Mode::from_setting(Some(0.0)), Mode::Off);
        assert_eq!(Mode::from_setting(Some(1.0)), Mode::Auto);
        assert_eq!(Mode::from_setting(Some(2.0)), Mode::Always);
        for mode in [Mode::Auto, Mode::Always, Mode::Off] {
            assert_eq!(Mode::from_u8(mode as u8), mode);
        }
        assert_eq!(mode(), Mode::Off, "no test here changes it");
        assert!(!hotkey() && status().is_empty());
    }

    #[test]
    fn vram_advice_names_only_enabled_features() {
        for (neural_rendering, ray_reconstruction, upscaling, fix) in [
            (false, false, true, VramFix::TextureDetail),
            (false, true, true, VramFix::RayReconstruction),
            (true, false, true, VramFix::NeuralRendering),
            (true, true, true, VramFix::NeuralRendering),
            (true, true, false, VramFix::EnableUpscaling),
        ] {
            let s = AdvisorSample {
                neural_rendering,
                ray_reconstruction,
                upscaling,
                ..full()
            };
            let Some(Notice::Limiter([_, tip])) = diagnose(&s).limiter() else {
                panic!("no line")
            };
            assert_eq!(tip, i18n::text(fix.advice()));
            let cause = conditions(&s)[AlertKind::Vram as usize].unwrap();
            let Notice::Warning([_, detail, _]) = cause.warning(false) else {
                panic!("missing warning")
            };
            assert_eq!(detail, tip);
        }
    }

    /// Every word it can say is there in every language, and fits the notices' box.
    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        crate::rt_notice::tests::fit(&[
            "alert.vram",
            "alert.vram.unmeasured",
            "alert.vram.neural",
            "alert.vram.reconstruction",
            "alert.vram.upscaling",
            "alert.vram.textures",
            "alert.ram",
            "alert.shared",
            "alert.close_programs",
            "alert.shaders.advice",
            "alert.card.neural",
            "alert.card.upscaling",
            "alert.keys",
            "alert.keys_settings",
        ]);
        for sample in [
            healthy(),
            capped(),
            full(),
            AdvisorSample {
                compiling: 42,
                ..healthy()
            },
        ] {
            let Some(notice) = diagnose(&sample).limiter() else {
                panic!("{sample:?}")
            };
            assert_eq!(drawing(&notice).len(), 3, "the box and two lines");
            let Notice::Limiter(lines) = notice else {
                panic!("{sample:?}")
            };
            assert!(
                lines.iter().all(|l| l.contains(' ')),
                "a key is no text: {lines:?}"
            );
        }
    }
}
