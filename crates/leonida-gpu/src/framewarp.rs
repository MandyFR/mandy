//! NVIDIA Reflex 2 Frame Warp, experimental and off by default
//! (`LEONIDA_FRAME_WARP=1` or the settings menu turns it on).
//!
//! Just before a frame is shown, its picture without the interface is turned
//! by the camera turn that arrived after the frame read its input (mouse or
//! stick, [`predict`]); the interface planes are then laid over it unturned
//! as always. The turn itself is NVIDIA's: NGX feature 15 ("Latewarp"),
//! given the picture, the frame's depth and four camera matrices.
//!
//! `nvngx_latewarp.dll` is NVIDIA's, signed, and is neither shipped nor
//! fetched by the game: NGX looks for it in `LEONIDA_LATEWARP_DIR`, else
//! where it looks for `nvngx_dlss.dll`. Without it the feature is not there
//! (one line in the log; the settings menu says why). A refusal of NGX gives
//! it up for the run.
//!
//! Two paths: without frame generation, on the present's own list
//! ([`WarpPath::Direct`]); with DLSS frame generation through Streamline
//! (`LEONIDA_FG_BACKEND=streamline`), experimental, the warped picture is the
//! one generation starts from, with a distortion field tagged so generation
//! pairs it with the unwarped depth and motion vectors ([`field`]). Leonida's
//! own NGX frame generation, FSR's and XeSS's take no field: the warp pauses
//! under them.
//!
//! Adapted from skuza-oss/vodka (`crates/*-gpu/src/framewarp.rs` and
//! `docs/frame-warp.md`, `926b76cb0`, GPL-3.0-or-later). VODKA credits the
//! online axis calibrator and its trust gate to
//! `chasmlol/reflex2-framewarp-reshade`, the camera controls, mirrored
//! margins and field to tomk134's `vodka-fw` fw4 (`02792df`,
//! GPL-3.0-or-later), and the stick predictor, mouse slow-pan smoother, warp
//! timing, slow-turn fade, eased calibrator weight and the defaults once on
//! to tomk134's `vodka-fw` Build 21 (`0ede3b2`, GPL-3.0-or-later).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::dlssfg::View;
use crate::host::Host;

pub(crate) mod field;
mod margin;
pub(crate) mod predict;

pub(crate) use predict::ConsumedInput;
use predict::{PoseTracker, Tuning};

/// NGX's feature 15, Reflex 2's Latewarp.
const NGX_FEATURE_LATEWARP: i32 = 15;
const DLL: &str = "nvngx_latewarp.dll";

// ---------------------------------------------------------------------------
// Switches.

/// Asked for: [`UNSET`] until the settings say ([`ask`]), then 0 or 1.
static ASKED: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;

/// On or off from the next frame (the settings menu; `LEONIDA_FRAME_WARP`
/// wins over the settings file there).
pub fn ask(on: bool) {
    let was = asked();
    ASKED.store(u32::from(on), Relaxed);
    if was != on {
        changed(on);
    }
}

fn changed(on: bool) {
    GENERATION.fetch_add(1, Relaxed);
    STATE.store(State::Ready as u8, Relaxed);
    *REPORT.lock().unwrap_or_else(|e| e.into_inner()) = Report::NEW;
    if on {
        tuning();
        match dll() {
            Some(path) => tracing::info!(dll = %path.display(), "frame warp: {DLL} found"),
            None => tracing::info!(
                "frame warp: no {DLL} in LEONIDA_LATEWARP_DIR or where nvngx_dlss.dll is looked for; Frame Warp is \
                 not available (the DLL is NVIDIA's and is not shipped with the game)"
            ),
        }
    } else {
        let_go();
    }
    tracing::info!(on, "frame warp: {}", if on { "on" } else { "off" });
}

/// Turned off: the NGX feature, our pictures, margins and field go. A list
/// that recorded with them holds its own shares ([`Presented::keep`]), also
/// one recorded and not submitted yet, which `retire` does not know of.
fn let_go() {
    if let Some(engine) = ENGINE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        crate::host::retire(engine);
    }
    if let Some(field) = FIELD.lock().unwrap_or_else(|e| e.into_inner()).take() {
        crate::host::retire(field);
    }
}

/// As the settings say; before they do, `LEONIDA_FRAME_WARP=1`.
fn asked() -> bool {
    match ASKED.load(Relaxed) {
        UNSET => {
            let on = switch(std::env::var("LEONIDA_FRAME_WARP").ok().as_deref(), false);
            if ASKED
                .compare_exchange(UNSET, u32::from(on), Relaxed, Relaxed)
                .is_ok()
                && on
            {
                changed(true);
            }
            ASKED.load(Relaxed) == 1
        }
        v => v == 1,
    }
}

/// Frame Warp is on (whether or not it can run).
#[inline]
pub fn active() -> bool {
    asked()
}

/// On, and nothing it needs is missing or failed: only then are the frame's
/// depth, the colour without the interface and the input read for it.
#[inline]
pub(crate) fn runs() -> bool {
    active() && !FAILED.load(Relaxed) && lacks().is_none()
}

/// `0|off|false|no` and `1|on|true|yes`; anything else keeps `default`.
fn switch(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => default,
    }
}

/// The turn's reach a frame by default, in degrees: below 2 the DLL keeps
/// its clean single-pass gather.
const DEFAULT_REACH: f32 = 1.9;
/// Mirrored margin a side by default, in output pixels.
const DEFAULT_EDGE_PAD: u32 = 96;

/// The variables' values, read once.
#[derive(Clone, Copy, Debug)]
struct Settings {
    camera: Tuning,
    /// `LEONIDA_FRAME_WARP_WITH_FG`: warp under DLSS frame generation.
    with_fg: bool,
    /// `LEONIDA_FRAME_WARP_FG_FIELD`: tag the distortion field there.
    fg_field: bool,
    /// `LEONIDA_FRAME_WARP_EDGE_PAD`.
    edge_pad: u32,
    /// `LEONIDA_FRAME_WARP_MAX_DEG`; none: the settings' ([`ask_reach`]).
    reach: Option<f32>,
    /// `LEONIDA_FRAME_WARP_INPUT_DELAY_MS`.
    input_delay_ms: f32,
    /// `LEONIDA_FRAME_WARP_TRACE=1`.
    trace: bool,
}

impl Settings {
    fn read(value: impl Fn(&str) -> Option<String>) -> Settings {
        let get = |name: &str| value(&format!("LEONIDA_FRAME_WARP_{name}"));
        Settings {
            camera: Tuning::parse(get("ORBIT").as_deref(), get("PITCH").as_deref()),
            with_fg: switch(get("WITH_FG").as_deref(), true),
            fg_field: switch(get("FG_FIELD").as_deref(), true),
            edge_pad: margin_pixels(get("EDGE_PAD").as_deref()),
            reach: get("MAX_DEG").as_deref().and_then(parse_reach),
            input_delay_ms: get("INPUT_DELAY_MS")
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map_or(0.0, |v| v.clamp(0.0, 50.0)),
            trace: get("TRACE").is_some_and(|v| v.trim() == "1"),
        }
    }
}

fn tuning() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let s = Settings::read(|name| std::env::var(name).ok());
        tracing::info!(
            with_fg = s.with_fg,
            fg_field = s.fg_field,
            orbit = s.camera.orbit,
            pitch = s.camera.stick_pitch,
            edge_pad = s.edge_pad,
            max_deg = reach_of(s.reach, None),
            input_delay_ms = s.input_delay_ms,
            "frame warp: effective tuning (LEONIDA_FRAME_WARP_* applied)"
        );
        s
    })
}

/// The reach `settings.ini` or the menu asks for, as `f32` bits (0: none).
static REACH: AtomicU32 = AtomicU32::new(0);

/// The most the warp turns a frame, in degrees, from the next frame on (none:
/// [`DEFAULT_REACH`]). `LEONIDA_FRAME_WARP_MAX_DEG` goes first where it holds
/// a number. Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub fn ask_reach(degrees: Option<f32>) {
    let bits = degrees.filter(|d| d.is_finite()).map_or(0, |d| d.clamp(0.5, 15.0).to_bits());
    if REACH.swap(bits, Relaxed) != bits {
        tracing::info!(max_deg = degrees, "frame warp: the reach asked for in the settings");
    }
}

/// The variable's reach, then the settings', then [`DEFAULT_REACH`], within
/// 0.5 to 15.
fn reach_of(variable: Option<f32>, setting: Option<f32>) -> f32 {
    variable.or(setting.filter(|d| d.is_finite())).unwrap_or(DEFAULT_REACH).clamp(0.5, 15.0)
}

/// A reach in degrees, kept within 0.5 to 15; none for no number.
pub fn parse_reach(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|d| d.is_finite())
        .map(|d| d.clamp(0.5, 15.0))
}

/// The most the warp turns a frame, in degrees, before the camera's, frame
/// rate's and zoom's shares.
pub(crate) fn reach_degrees() -> f32 {
    let asked = match REACH.load(Relaxed) {
        0 => None,
        bits => Some(f32::from_bits(bits)),
    };
    reach_of(tuning().reach, asked)
}

/// Output pixels a side (96 unless set; 0: none), in whole compute groups
/// of 8, at most 256. Not a whole number: the default.
fn margin_pixels(value: Option<&str>) -> u32 {
    value
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(DEFAULT_EDGE_PAD)
        .min(256)
        / 8
        * 8
}

// ---------------------------------------------------------------------------
// Why it runs or not.

/// Why the last frame was warped or not, for the settings menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum State {
    /// Nothing to warp on the last frame: a still camera or a reset.
    Ready = 0,
    Active = 1,
    /// NGX or the feature failed: given up for the run.
    Failed = 2,
    /// Leonida's own frame generation, FSR's or XeSS's, or
    /// `LEONIDA_FRAME_WARP_WITH_FG=0` under DLSS's.
    BlockedByFg = 3,
    /// Streamline refused the distortion field (until a resize).
    FieldRefused = 4,
    /// Under frame generation, the picture is scaled or letterboxed to the
    /// window: the field tagged there is the window's.
    Stretched = 5,
    /// The mouse is used and its scale not known yet.
    CalibratingMouse = 6,
    /// The title drew its interface into the picture: warping it would move
    /// the interface too.
    InterfaceInPicture = 7,
    /// A present came without a frame of the title's depth and camera.
    NoFrame = 8,
    /// `LEONIDA_FRAME_WARP_WITH_FG=0` under DLSS frame generation.
    OffWithFg = 9,
    /// `LEONIDA_SL_TAGS=present`: the tags are not on the present's list,
    /// where the warp and its field are.
    TagsAtPresent = 10,
    /// `LEONIDA_FG_HUDLESS=0`: the title's interface is not looked for in its
    /// picture ([`crate::hudless::switched_off`]), so it could be turned too.
    InterfaceUnseen = 11,
    /// [`State::Ready`] for the settings menu: no mouse or stick input of the
    /// player's to turn the picture by.
    NoInput = 12,
    /// The same: the frame does not follow the one before it.
    Cut = 13,
    /// The same: the turn has no distortion field for frame generation.
    NoField = 14,
}

impl State {
    fn from_u8(v: u8) -> State {
        match v {
            1 => State::Active,
            2 => State::Failed,
            3 => State::BlockedByFg,
            4 => State::FieldRefused,
            5 => State::Stretched,
            6 => State::CalibratingMouse,
            7 => State::InterfaceInPicture,
            8 => State::NoFrame,
            9 => State::OffWithFg,
            10 => State::TagsAtPresent,
            11 => State::InterfaceUnseen,
            12 => State::NoInput,
            13 => State::Cut,
            14 => State::NoField,
            _ => State::Ready,
        }
    }

    /// For the log.
    fn said(self) -> &'static str {
        match self {
            State::Ready => "the turn to add is under 0.02 degrees",
            State::Active => "warped",
            State::Failed => "given up for this run (said above)",
            State::BlockedByFg => "leonida's own frame generation, FSR's or XeSS's runs",
            State::FieldRefused => "Streamline refused the distortion field, until a resize",
            State::Stretched => "the picture is scaled or letterboxed to the window under frame generation",
            State::CalibratingMouse => "the mouse's scale is not known yet",
            State::InterfaceInPicture => {
                "the title drew its interface into the picture (as it does at a 3840x2160 output): it would turn too"
            }
            State::NoFrame => "no frame of the title's depth and camera came with the present",
            State::OffWithFg => "LEONIDA_FRAME_WARP_WITH_FG=0 under frame generation",
            State::TagsAtPresent => "LEONIDA_SL_TAGS=present under frame generation",
            State::InterfaceUnseen => "LEONIDA_FG_HUDLESS=0: the interface cannot be told from the picture",
            State::NoInput => "no mouse or stick input of the player's turns the camera",
            State::Cut => "the camera was cut, or a menu or the title holds it",
            State::NoField => "the turn has no distortion field for frame generation",
        }
    }
}

/// [`State`]s, then what the run lacks ([`Lacks::Dll`], [`Lacks::Ngx`]).
const OUTCOMES: usize = 17;

fn outcome_said(outcome: usize) -> &'static str {
    match outcome {
        15 => "no nvngx_latewarp.dll",
        16 => "NGX is not there (no NVIDIA RTX card, or DLSS has not run yet)",
        v => State::from_u8(v as u8).said(),
    }
}

/// The same reason is said again this much later at the soonest.
const SAID_EVERY: Duration = Duration::from_secs(10);
/// Between two counts of the frames warped and not.
const COUNTED_EVERY: Duration = Duration::from_secs(60);

/// What became of each present while Frame Warp is on, for the log.
struct Report {
    counts: [u64; OUTCOMES],
    since: Option<Instant>,
    /// The reason last said, and when each was.
    last: Option<usize>,
    said: [Option<Instant>; OUTCOMES],
}

impl Report {
    const NEW: Report = Report { counts: [0; OUTCOMES], since: None, last: None, said: [None; OUTCOMES] };

    /// One present of `outcome` at `now`: whether to say it (it is not what
    /// was last said, and was not itself said lately: one held back is said
    /// later if it lasts), and the counts when they are due.
    fn present(&mut self, outcome: usize, now: Instant) -> (bool, Option<[u64; OUTCOMES]>) {
        self.counts[outcome] += 1;
        let say = self.last != Some(outcome)
            && self.said[outcome].is_none_or(|at| now.duration_since(at) >= SAID_EVERY);
        if say {
            self.last = Some(outcome);
            self.said[outcome] = Some(now);
        }
        let since = *self.since.get_or_insert(now);
        let due = now.duration_since(since) >= COUNTED_EVERY;
        if due {
            self.since = Some(now);
        }
        (say, due.then(|| std::mem::replace(&mut self.counts, [0; OUTCOMES])))
    }
}

static REPORT: Mutex<Report> = Mutex::new(Report::NEW);

/// The counts as the log has them: "2534 warped; 312 not: 300 (why), 12 (why)".
fn counted(counts: &[u64; OUTCOMES]) -> String {
    let warped = counts[State::Active as usize];
    let mut not: Vec<(u64, usize)> = (0..OUTCOMES)
        .filter(|&i| i != State::Active as usize && counts[i] != 0)
        .map(|i| (counts[i], i))
        .collect();
    not.sort_by_key(|&(n, _)| std::cmp::Reverse(n));
    let all: u64 = not.iter().map(|(n, _)| n).sum();
    let why: Vec<String> = not.iter().map(|&(n, i)| format!("{n} ({})", outcome_said(i))).collect();
    if why.is_empty() {
        format!("{warped} warped; 0 not")
    } else {
        format!("{warped} warped; {all} not: {}", why.join(", "))
    }
}

/// A present is over, warped or not: why is said in the log when it changes,
/// and counted ([`Report`]).
pub(crate) fn present_done() {
    if !active() {
        return;
    }
    let outcome = match lacks() {
        Some(Lacks::Dll) => 15,
        Some(Lacks::Ngx) => 16,
        None if FAILED.load(Relaxed) => State::Failed as usize,
        None => STATE.load(Relaxed) as usize,
    };
    let (say, counts) = REPORT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .present(outcome, Instant::now());
    if say {
        let said = outcome_said(outcome);
        if outcome == State::Active as usize {
            tracing::info!("frame warp: frames are warped now");
        } else {
            tracing::info!("frame warp: not warped now: {said}");
        }
    }
    if let Some(counts) = counts {
        tracing::info!("frame warp: presents of the last minute: {}", counted(&counts));
    }
}

static STATE: AtomicU8 = AtomicU8::new(State::Ready as u8);
/// NGX or the feature failed this run.
static FAILED: AtomicBool = AtomicBool::new(false);
/// Streamline refused a field: paused under DLSS frame generation until a resize.
static FIELD_REFUSED: AtomicBool = AtomicBool::new(false);
static LAST_AGE_MS_X10: AtomicU32 = AtomicU32::new(0);
static LAST_DEG_X100: AtomicU32 = AtomicU32::new(0);
static WARPED: AtomicU64 = AtomicU64::new(0);

/// Why the last frame was (not) warped; nothing while off.
pub(crate) fn note(state: State) {
    if active() {
        STATE.store(state as u8, Relaxed);
    }
}

/// A resize: a refused field may be tried again.
pub(crate) fn resized() {
    FIELD_REFUSED.store(false, Relaxed);
    let _ = STATE.compare_exchange(
        State::FieldRefused as u8,
        State::Ready as u8,
        Relaxed,
        Relaxed,
    );
    before_resize();
}

/// What the run lacks for Frame Warp, whatever is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lacks {
    /// NGX did not start (no NVIDIA RTX card, or DLSS not used).
    Ngx,
    Dll,
}

fn lacks() -> Option<Lacks> {
    // The card first: on one that cannot run it, the menu does not send to the
    // launcher for a DLL its page there does not offer.
    if crate::dlss::ngx().is_none() {
        Some(Lacks::Ngx)
    } else if dll().is_none() {
        Some(Lacks::Dll)
    } else {
        None
    }
}

/// For the settings menu: whether it runs, or why not.
pub fn status() -> String {
    use leonida_core::i18n::{decimal, format, text};
    match lacks() {
        Some(Lacks::Dll) => return text("status.frame_warp_no_dll").to_owned(),
        Some(Lacks::Ngx) => return text("status.frame_warp_needs_ngx").to_owned(),
        None => {}
    }
    if !active() {
        return text("status.frame_warp_off").to_owned();
    }
    if FAILED.load(Relaxed) {
        return text("status.frame_warp_failed").to_owned();
    }
    let key = match State::from_u8(STATE.load(Relaxed)) {
        State::Active => {
            let age = decimal(&format!("{:.1}", f64::from(LAST_AGE_MS_X10.load(Relaxed)) / 10.0));
            let deg = decimal(&format!("{:.2}", f64::from(LAST_DEG_X100.load(Relaxed)) / 100.0));
            return format("status.frame_warp_active", &[&age, &deg]);
        }
        State::Ready | State::NoInput | State::Cut | State::NoField => "status.frame_warp_ready",
        State::Failed => "status.frame_warp_failed",
        State::BlockedByFg => "status.frame_warp_blocked_fg",
        State::FieldRefused => "status.frame_warp_field_refused",
        State::Stretched => "status.frame_warp_stretched",
        State::CalibratingMouse => "status.frame_warp_calibrating",
        State::InterfaceInPicture => "status.frame_warp_interface",
        State::NoFrame => "status.frame_warp_no_frame",
        State::OffWithFg => "status.frame_warp_off_with_fg",
        State::TagsAtPresent => "status.frame_warp_tags_at_present",
        State::InterfaceUnseen => "status.frame_warp_interface_unseen",
    };
    text(key).to_owned()
}

// ---------------------------------------------------------------------------
// Input, from `leonida-hle`.

/// Bumped by every cut of the camera's continuity (a lock, a menu, a
/// discarded mouse, on or off): a frame read across one is not predicted.
static GENERATION: AtomicU64 = AtomicU64::new(1);
static LOOK_LOCKED: AtomicBool = AtomicBool::new(false);
static MENU_LOCKED: AtomicBool = AtomicBool::new(false);
static FIRST_PERSON: AtomicBool = AtomicBool::new(false);
static VEHICLE: AtomicBool = AtomicBool::new(false);

fn locked() -> bool {
    LOOK_LOCKED.load(Relaxed) || MENU_LOCKED.load(Relaxed)
}

fn now_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn pose() -> MutexGuard<'static, PoseTracker> {
    static POSE: OnceLock<Mutex<PoseTracker>> = OnceLock::new();
    POSE.get_or_init(|| Mutex::new(PoseTracker::new(tuning().camera)))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Raw mouse motion in counts (`WM_INPUT`) while the mouse turns the camera.
pub fn record_mouse_counts(dx: i32, dy: i32) {
    if !runs() || (dx == 0 && dy == 0) || locked() {
        return;
    }
    let mut t = pose();
    let (x, y) = t.live_mouse;
    t.push_mouse(now_ns(), x + i64::from(dx), y + i64::from(dy));
}

/// The title took the mouse's motion for its camera, at `scale` radians a
/// count, right and up.
pub fn mark_input_consumed(scale: [f32; 2]) {
    if runs() {
        let mut t = pose();
        t.consumed.scale = scale.map(f64::from);
        t.consume_mouse(now_ns());
    }
}

/// The mouse's motion was dropped, not given to the camera.
pub fn discard_mouse() {
    if runs() {
        let mut t = pose();
        if t.live_mouse != (t.consumed.mouse_x, t.consumed.mouse_y) {
            t.consume_mouse(now_ns());
            GENERATION.fetch_add(1, Relaxed);
        }
    }
}

/// A controller's right stick as polled (`-1..=1`, up positive).
pub fn record_stick(rx: f32, ry: f32) {
    if !runs() || locked() {
        return;
    }
    let ts = now_ns();
    let mut t = pose();
    let (x, y) = t.integrate_stick(ts, rx, ry);
    (t.consumed.stick_x, t.consumed.stick_y, t.consumed.stick_ts) = (x, y, ts);
}

/// The title does not take camera input now (a cutscene, the map).
pub fn set_look_locked(on: bool) {
    if LOOK_LOCKED.swap(on, Relaxed) != on {
        GENERATION.fetch_add(1, Relaxed);
    }
}

/// The settings menu or another overlay of ours takes the input.
pub fn set_menu_locked(on: bool) {
    if MENU_LOCKED.swap(on, Relaxed) != on {
        GENERATION.fetch_add(1, Relaxed);
    }
}

pub fn set_first_person(on: bool) {
    FIRST_PERSON.store(on, Relaxed);
}

pub fn set_vehicle(on: bool) {
    VEHICLE.store(on, Relaxed);
}

/// The input totals beside a frame's camera (at its upscaler dispatch).
pub(crate) fn snapshot_consumed() -> ConsumedInput {
    if !runs() {
        return ConsumedInput::default();
    }
    let t = pose();
    ConsumedInput {
        generation: GENERATION.load(Relaxed),
        first: FIRST_PERSON.load(Relaxed),
        vehicle: VEHICLE.load(Relaxed),
        frame_ns: now_ns(),
        ..t.consumed
    }
}

/// A newer camera the render thread validated (none: the last was cut).
pub(crate) fn publish_view(view: Option<View>, c: ConsumedInput) {
    if runs() {
        pose().latest = view.map(|v| (v, c));
    }
}

// ---------------------------------------------------------------------------
// The DLL and NGX's feature.

/// `nvngx_latewarp.dll`: in `LEONIDA_LATEWARP_DIR`, where NGX takes
/// `nvngx_dlss.dll` from (`LEONIDA_DLSS_PATH` or `dlss\` beside the program),
/// beside the program, in `streamline\` beside it, else anywhere under
/// NVIDIA's own model folder (`C:\ProgramData\NVIDIA\NGX\models\latewarp`,
/// four levels down), as VODKA looks. Looked for once.
fn dll() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let own = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(Path::to_path_buf));
            let named = [named_folder(), crate::dlss::model_folder()]
                .into_iter()
                .flatten()
                .map(PathBuf::from);
            let beside = own
                .into_iter()
                .flat_map(|dir| [dir.clone(), dir.join("streamline")]);
            find_dll(named.chain(beside))
                .or_else(|| find_below(Path::new(r"C:\ProgramData\NVIDIA\NGX\models\latewarp"), 4))
        })
        .as_deref()
}

fn find_dll(mut folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    folders.find_map(|f| Some(f.join(DLL)).filter(|p| p.is_file()))
}

/// The DLL anywhere under `dir`, at most `depth` levels down.
fn find_below(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    let mut below = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(DLL))
        {
            return Some(path);
        }
        if path.is_dir() {
            below.push(path);
        }
    }
    below.iter().find_map(|d| find_below(d, depth - 1))
}

fn named_folder() -> Option<String> {
    std::env::var("LEONIDA_LATEWARP_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
}

/// The folder to add to NGX's at its start: `LEONIDA_LATEWARP_DIR`, or the
/// folder the DLL was found in when NGX does not look there already.
pub(crate) fn folder() -> Option<String> {
    named_folder().or_else(|| {
        let found = dll()?.parent()?.to_path_buf();
        let own = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf));
        let looked = crate::dlss::model_folder().map(PathBuf::from);
        (Some(&found) != own.as_ref() && Some(&found) != looked.as_ref())
            .then(|| found.display().to_string())
    })
}

/// NGX's Latewarp feature for one output size, and its parameter map.
struct Latewarp {
    params: *mut crate::dlss::Params,
    handle: *mut c_void,
    size: [u32; 2],
    frame: u32,
    /// The four matrices NGX reads by pointer at the evaluation.
    matrices: [[f32; 16]; 4],
    failed: bool,
}

// SAFETY: used under its own lock and NGX's.
unsafe impl Send for Latewarp {}

/// The feature, held by whoever made it and by every list that recorded with
/// it until that list has run: the last share releases it.
type SharedLatewarp = Arc<Mutex<Latewarp>>;

fn flat(m: &[[f64; 4]; 4]) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4] as f32)
}

impl Latewarp {
    fn new() -> Option<Latewarp> {
        dll()?;
        let ngx = crate::dlss::ngx()?;
        let _held = crate::dlss::lock();
        let mut params = std::ptr::null_mut();
        // SAFETY: the core's export; it writes the map's pointer.
        let result = unsafe { (ngx.allocate)(&mut params) };
        if !crate::dlss::succeeded(result) || params.is_null() {
            tracing::warn!(
                "frame warp: NGX gave no parameters ({})",
                crate::dlss::result_text(result)
            );
            return None;
        }
        Some(Latewarp {
            params,
            handle: std::ptr::null_mut(),
            size: [0; 2],
            frame: 0,
            matrices: [[0.0; 16]; 4],
            failed: false,
        })
    }

    /// No feature yet, or one for a picture of `size`.
    fn fits(&self, size: [u32; 2]) -> bool {
        self.handle.is_null() || self.size == size
    }

    fn release(&mut self) {
        if !self.handle.is_null()
            && let Some(ngx) = crate::dlss::ngx()
        {
            let _held = crate::dlss::lock();
            // SAFETY: a handle `create` made; no list of ours still uses it
            // (each holds a share, and a resize waits for every submission).
            unsafe { (ngx.release)(self.handle) };
        }
        self.handle = std::ptr::null_mut();
        self.size = [0; 2];
    }

    /// Records the warp of `picture` (non-pixel shader resource) with
    /// `depth` (of which `depth_size` is used) into `output` (unordered
    /// access), from the camera `rendered` to `shown`.
    #[allow(clippy::too_many_arguments)]
    fn evaluate(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        picture: &ID3D12Resource,
        depth: &ID3D12Resource,
        output: &ID3D12Resource,
        size: [u32; 2],
        depth_size: [u32; 2],
        depth_inverted: bool,
        shown: &View,
        rendered: &View,
    ) -> bool {
        if self.failed {
            return false;
        }
        let Some(ngx) = crate::dlss::ngx() else {
            self.failed = true;
            return false;
        };
        let _held = crate::dlss::lock();
        let map = crate::dlss::Map {
            params: self.params,
            layout: ngx.layout,
        };
        debug_assert!(self.fits(size), "a feature is never made again at another size");
        if self.handle.is_null() {
            map.set_u32(c"CreationNodeMask", 1);
            map.set_u32(c"VisibilityNodeMask", 1);
            map.set_u32(c"Latewarp.Output.Width", size[0]);
            map.set_u32(c"Latewarp.Output.Height", size[1]);
            let mut handle = std::ptr::null_mut();
            // SAFETY: an open list, feature 15, a live map and its out pointer.
            let result = unsafe {
                (ngx.create)(
                    list.as_raw(),
                    NGX_FEATURE_LATEWARP,
                    self.params,
                    &mut handle,
                )
            };
            if !crate::dlss::succeeded(result) || handle.is_null() {
                tracing::warn!(
                    width = size[0],
                    height = size[1],
                    "frame warp: NGX made no Latewarp feature ({}); Frame Warp is given up for this run",
                    crate::dlss::result_text(result)
                );
                self.failed = true;
                return false;
            }
            (self.handle, self.size) = (handle, size);
            tracing::info!(
                width = size[0],
                height = size[1],
                "frame warp: NGX Latewarp feature made"
            );
        }
        // Row-major camera matrices; `Latewarp.MatrixBuffer` left null, with
        // which the DLL takes its single-pass gather below 2 degrees.
        self.matrices = [
            flat(&shown.from_world),
            flat(&shown.to_clip),
            flat(&rendered.from_world),
            flat(&rendered.to_clip),
        ];
        map.set_resource(c"Latewarp.HudlessColor", picture.as_raw());
        map.set_resource(c"Depth", depth.as_raw());
        map.set_resource(c"Output", output.as_raw());
        for unused in [
            c"Latewarp.Backbuffer",
            c"Latewarp.UIColorAlpha",
            c"MotionVectors",
            c"Latewarp.NoWarpMask",
            c"Latewarp.MatrixBuffer",
        ] {
            map.set_resource(unused, std::ptr::null_mut());
        }
        map.set_pointer(
            c"Latewarp.WorldToViewMatrix",
            self.matrices[0].as_ptr().cast(),
        );
        map.set_pointer(
            c"Latewarp.ViewToClipMatrix",
            self.matrices[1].as_ptr().cast(),
        );
        map.set_pointer(
            c"Latewarp.PrevRenderedWorldToViewMatrix",
            self.matrices[2].as_ptr().cast(),
        );
        map.set_pointer(
            c"Latewarp.PrevRenderedViewToClipMatrix",
            self.matrices[3].as_ptr().cast(),
        );
        for (what, [w, h]) in [
            ("HudlessColor", size),
            ("Output", size),
            ("Depth", depth_size),
        ] {
            let name = |part: &str| {
                std::ffi::CString::new(format!("Latewarp.{what}.Subrect.{part}"))
                    .unwrap_or_default()
            };
            map.set_u32(&name("Base.X"), 0);
            map.set_u32(&name("Base.Y"), 0);
            map.set_u32(&name("Width"), w);
            map.set_u32(&name("Height"), h);
        }
        map.set_i32(c"Latewarp.DepthInverted", i32::from(depth_inverted));
        map.set_i32(c"Latewarp.IsRenderedFrame", 0);
        map.set_u32(c"Latewarp.EvalFlags", 0);
        map.set_u32(c"Latewarp.UsePremultiplyUIAlpha", 0);
        self.frame = self.frame.wrapping_add(1);
        map.set_u32(c"Latewarp.FrameID", self.frame);
        // SAFETY: an open list, the feature's handle and map; the inputs in a
        // shader-read state, the output in unordered access; the matrices
        // live in `self` through the call.
        let result =
            unsafe { (ngx.evaluate)(list.as_raw(), self.handle, self.params, std::ptr::null()) };
        if !crate::dlss::succeeded(result) {
            tracing::warn!(
                "frame warp: NGX's Latewarp evaluation failed ({}); Frame Warp is given up for this run",
                crate::dlss::result_text(result)
            );
            self.failed = true;
            return false;
        }
        true
    }
}

impl Drop for Latewarp {
    fn drop(&mut self) {
        self.release();
        if !self.params.is_null()
            && let Some(ngx) = crate::dlss::ngx()
        {
            let _held = crate::dlss::lock();
            // SAFETY: a map from `allocate`.
            unsafe { (ngx.destroy)(self.params) };
        }
    }
}

// ---------------------------------------------------------------------------
// The warp.

/// Where the warp goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WarpPath {
    /// Straight to the window, without frame generation.
    Direct,
    /// The picture DLSS frame generation starts from, without a field.
    FrameGeneration,
    /// The same with the distortion field: a pure turn about the eye.
    RotationField,
}

impl WarpPath {
    fn for_generation(field: bool, refused: bool) -> Option<WarpPath> {
        match (field, refused) {
            (false, _) => Some(WarpPath::FrameGeneration),
            (true, false) => Some(WarpPath::RotationField),
            (true, true) => None,
        }
    }

    /// Whether the picture may be scaled or letterboxed to the window after
    /// the warp: a picture given to generation is tagged as the window has it.
    fn scaled(self) -> bool {
        self == WarpPath::Direct
    }

    /// The eye moves round a pivot only where no field describes the warp.
    fn radius(self, radius: f64) -> f64 {
        if self == WarpPath::RotationField {
            0.0
        } else {
            radius
        }
    }
}

/// The path under DLSS frame generation through Streamline; none: paused
/// there (noted).
pub(crate) fn generation_path() -> Option<WarpPath> {
    let s = tuning();
    let path = if s.with_fg {
        WarpPath::for_generation(s.fg_field, FIELD_REFUSED.load(Relaxed))
    } else {
        None
    };
    if path.is_none() {
        note(if s.with_fg {
            State::FieldRefused
        } else {
            State::OffWithFg
        });
    }
    path
}

/// Streamline refused the field: paused under generation until a resize.
pub(crate) fn field_refused() {
    if !FIELD_REFUSED.swap(true, Relaxed) {
        tracing::warn!(
            "frame warp: DLSS frame generation refused the distortion field; paused under it until a resize"
        );
    }
    note(State::FieldRefused);
}

/// A frame's inputs for the warp, from `crate::dlssfg`.
pub(crate) struct WarpFrameInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) depth_size: [u32; 2],
    pub(crate) depth_inverted: bool,
    pub(crate) reset: bool,
    pub(crate) view: View,
    pub(crate) consumed: ConsumedInput,
    /// The motion vectors' scale (the field asks for a usable one).
    pub(crate) vectors_scale: [f32; 2],
    /// Kept until the list that reads them has run.
    pub(crate) _keep: Box<dyn std::any::Any + Send>,
}

/// What a list that recorded a warp keeps until it has run, failed or not.
#[derive(Default)]
pub(crate) struct WarpWork {
    pub(crate) output: Option<ID3D12Resource>,
    margin: Option<margin::Hold>,
    /// The feature of a warp without margins.
    ngx: Option<SharedLatewarp>,
    keep: Option<Box<dyn std::any::Any + Send>>,
}

// SAFETY: COM objects and shares, dropped once the list has run.
unsafe impl Send for WarpWork {}

struct Engine {
    margin: margin::Margin,
    ngx: Option<SharedLatewarp>,
    tried: bool,
    output: Option<(ID3D12Resource, [u32; 2], DXGI_FORMAT)>,
    last_log: Option<Instant>,
}

// SAFETY: used under its lock only.
unsafe impl Send for Engine {}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// Before the swap chain's buffers are made again (every list of ours has
/// run): what depends on the window's size goes.
pub(crate) fn before_resize() {
    if let Some(e) = ENGINE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        e.margin.before_resize();
        if let Some(ngx) = e.ngx.as_ref() {
            ngx.lock().unwrap_or_else(|e| e.into_inner()).release();
        }
        e.output = None;
    }
}

/// A plain format for an sRGB one (the output is written as unordered access).
fn writable(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

pub(crate) fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// Records the warp of `shown` (the picture before the interface planes,
/// `size`, `format`) on `list`: into a texture of ours left in
/// `COPY_SOURCE`, in `work.output`, for the caller to copy where `shown`
/// would have gone. Some: the camera it was warped to (only then is the
/// output the frame's). `work` is kept until the list has run, whatever is
/// returned.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_warp(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
    format: DXGI_FORMAT,
    inputs: WarpFrameInputs,
    path: WarpPath,
    work: &mut WarpWork,
) -> Option<View> {
    if !runs() {
        return None;
    }
    let settings = tuning();
    let now = now_ns();
    let delay = (f64::from(settings.input_delay_ms) * 1e6) as u64;
    let c = inputs.consumed;
    let prediction = {
        let mut t = pose();
        let reset = inputs.reset
            || locked()
            || c.generation != GENERATION.load(Relaxed)
            || c.first != FIRST_PERSON.load(Relaxed)
            || c.vehicle != VEHICLE.load(Relaxed);
        t.predict(&inputs.view, c, now, delay, reset)
    };
    note(if FAILED.load(Relaxed) {
        State::Failed
    } else if prediction.calibrating {
        State::CalibratingMouse
    } else if prediction.cut {
        State::Cut
    } else if !prediction.driven {
        State::NoInput
    } else {
        State::Ready
    });
    let [yaw, pitch] = prediction.turn;
    let degrees = yaw.hypot(pitch).to_degrees();
    LAST_AGE_MS_X10.store((prediction.age_ms * 10.0).round() as u32, Relaxed);
    LAST_DEG_X100.store((degrees * 100.0).round() as u32, Relaxed);
    if settings.trace {
        tracing::info!(
            frame_ns = c.frame_ns,
            mouse_ns = c.mouse_ts,
            stick_ns = c.stick_ts,
            first = c.first,
            vehicle = c.vehicle,
            observed = ?prediction.observed,
            raw = ?prediction.raw,
            applied = ?prediction.turn,
            next_frame_residual = ?prediction.error,
            radius = path.radius(prediction.radius),
            newer = prediction.newer,
            trusted = prediction.trusted,
            age_ms = prediction.age_ms,
            "frame warp: camera (radians)"
        );
    }
    let inputs = &*work
        .keep
        .insert(Box::new(inputs))
        .downcast_ref::<WarpFrameInputs>()?;
    if degrees < 0.02 || FAILED.load(Relaxed) {
        return None;
    }
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    // Turned off meanwhile: what `let_go` took is not made again.
    if !active() {
        return None;
    }
    let e = engine.get_or_insert_with(|| Engine {
        margin: margin::Margin::default(),
        ngx: None,
        tried: false,
        output: None,
        last_log: None,
    });
    // Tried again while NGX is not there yet (FSR first, then DLSS); a
    // refusal of NGX itself gives it up for the run.
    if !e.tried && lacks().is_none() {
        e.tried = true;
        e.ngx = Latewarp::new().map(|ngx| Arc::new(Mutex::new(ngx)));
        if e.ngx.is_none() {
            FAILED.store(true, Relaxed);
        }
    }
    // Made for a picture of another size (the title changes its own without
    // the window's): lists in flight may hold it, so another is made.
    let other_size = e.ngx.as_ref().is_some_and(|ngx| {
        !ngx.lock().unwrap_or_else(|e| e.into_inner()).fits(size)
    });
    if other_size {
        e.ngx = Latewarp::new().map(|ngx| Arc::new(Mutex::new(ngx)));
        if e.ngx.is_none() {
            FAILED.store(true, Relaxed);
        }
    }
    if e.ngx.is_none() {
        note(State::Failed);
        return None;
    }
    if e.output
        .as_ref()
        .is_none_or(|(_, s, f)| (*s, *f) != (size, format))
    {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: writable(format),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let made = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_COPY_SOURCE)?;
        if let Some((old, _, _)) = e.output.replace((made, size, format)) {
            crate::host::retire(old);
        }
    }
    let output = e.output.as_ref()?.0.clone();
    let target = predict::orbit_view(&inputs.view, yaw, pitch, path.radius(prediction.radius));
    work.output = Some(output.clone());
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_textures(list, &read);
    let (rest, written) = (
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    );
    // SAFETY: an open list, live textures; ours goes back to its state of rest.
    unsafe { list.ResourceBarrier(&[transition(&output, rest, written)]) };
    let mirrored = match settings.edge_pad {
        0 => None,
        pad => e
            .margin
            .record(host, list, &shown.texture, &output, &inputs, &target, pad),
    };
    let ok = match mirrored {
        Some((ok, hold)) => {
            work.margin = Some(hold);
            ok
        }
        None => e.ngx.as_ref().is_some_and(|ngx| {
            work.ngx = Some(ngx.clone());
            ngx.lock().unwrap_or_else(|e| e.into_inner()).evaluate(
                list,
                &shown.texture,
                &inputs.depth,
                &output,
                size,
                inputs.depth_size,
                inputs.depth_inverted,
                &target,
                &inputs.view,
            )
        }),
    };
    // SAFETY: as above.
    unsafe { list.ResourceBarrier(&[transition(&output, written, rest)]) };
    crate::barriers::record_textures(list, &unread);
    if !ok {
        // A failed margin falls back to the plain warp at the next frame;
        // a failed plain warp is given up for the run.
        if e.ngx.as_ref().is_some_and(|n| n.lock().unwrap_or_else(|e| e.into_inner()).failed) {
            FAILED.store(true, Relaxed);
            note(State::Failed);
        }
        return None;
    }
    note(State::Active);
    let warped = WARPED.fetch_add(1, Relaxed) + 1;
    if e.last_log.is_none_or(|t| t.elapsed().as_secs() >= 10) {
        e.last_log = Some(Instant::now());
        tracing::info!(
            warped,
            age_ms = format_args!("{:.1}", prediction.age_ms),
            degrees = format_args!("{degrees:.2}"),
            path = ?path,
            "frame warp: warping (every ten seconds)"
        );
    }
    Some(target)
}

/// What the present's list gets from Frame Warp ([`at_present`]).
#[derive(Default)]
pub(crate) struct Presented {
    /// The warped picture, in `COPY_SOURCE`, to copy where the title's
    /// picture would have gone; none: the title's picture as it is.
    pub(crate) picture: Option<ID3D12Resource>,
    /// The distortion field to tag with this frame, its texture in
    /// [`field::REST`]: a share of all the list recorded with (descriptor heap,
    /// root signature, pipeline), so turning Frame Warp off takes none away.
    pub(crate) field: Option<field::Field>,
    work: WarpWork,
}

impl Presented {
    /// To keep until the present's list has run.
    pub(crate) fn keep(self) -> Option<Box<dyn std::any::Any + Send>> {
        let w = &self.work;
        let nothing = w.output.is_none()
            && w.margin.is_none()
            && w.ngx.is_none()
            && w.keep.is_none()
            && self.field.is_none();
        (!nothing).then(|| Box::new((self.work, self.field)) as Box<dyn std::any::Any + Send>)
    }
}

/// The field of the last warp under Streamline's frame generation, written
/// again each frame once made (zero on a still frame, never a stale turn).
static FIELD: Mutex<Option<field::Field>> = Mutex::new(None);

/// At the present of `shown` (`size`, its own, and `format`), on the list
/// that fills the back buffer, before it reads `shown`: the warp, where it runs.
/// `streamline`: the swap chain is Streamline's; `generating`: its frame
/// generation is asked for; `whole`: the picture is copied to the window as
/// it is (not scaled or letterboxed); `xefg`: XeSS's swap chain presents;
/// `plain`: the frame is read back at once.
#[allow(clippy::too_many_arguments)]
pub(crate) fn at_present(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
    format: DXGI_FORMAT,
    streamline: bool,
    generating: bool,
    whole: bool,
    xefg: bool,
    plain: bool,
) -> Presented {
    let out = warp_present(host, list, shown, size, format, streamline, generating, whole, xefg, plain);
    present_done();
    out
}

#[allow(clippy::too_many_arguments)]
fn warp_present(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
    format: DXGI_FORMAT,
    streamline: bool,
    generating: bool,
    whole: bool,
    xefg: bool,
    plain: bool,
) -> Presented {
    let mut out = Presented::default();
    if !runs() || plain {
        return out;
    }
    if xefg {
        note(State::BlockedByFg);
        return out;
    }
    if streamline && generating && !crate::slfg::tags_now() {
        note(State::TagsAtPresent);
        return out;
    }
    let path = if streamline && generating {
        generation_path()
    } else {
        Some(WarpPath::Direct)
    };
    let Some(path) = path else { return out };
    if !whole && !path.scaled() {
        note(State::Stretched);
        return out;
    }
    if crate::hudless::switched_off() {
        note(State::InterfaceUnseen);
        return out;
    }
    if crate::hudless::interface_in_picture() {
        note(State::InterfaceInPicture);
        return out;
    }
    let inputs = if streamline {
        crate::dlssfg::peek_for_framewarp()
    } else {
        crate::dlssfg::take_for_framewarp()
    };
    // No frame of the title's: not warped, and nothing learnt is forgotten.
    let Some(inputs) = inputs else {
        note(State::NoFrame);
        return out;
    };
    let (rendered, vectors_scale) = (inputs.view, inputs.vectors_scale);
    let target = record_warp(host, list, shown, size, format, inputs, path, &mut out.work);
    let mut use_picture = target.is_some();
    if path == WarpPath::RotationField {
        let mut slot = FIELD.lock().unwrap_or_else(|e| e.into_inner());
        // After the first field, a still frame writes zeros: a turn of an
        // earlier frame is never left in it. (Turned off meanwhile: none is
        // made again after `let_go`.)
        let mut recorded = false;
        if active() && (target.is_some() || slot.is_some()) {
            recorded = match field::Field::ensure(&mut slot, &host.device, size) {
                Ok(()) => slot.as_ref().is_some_and(|f| {
                    f.record(list, &rendered, &target.unwrap_or(rendered), vectors_scale)
                }),
                Err(error) => {
                    static SAID: AtomicBool = AtomicBool::new(false);
                    if !SAID.swap(true, Relaxed) {
                        tracing::warn!(%error, "frame warp: no distortion field for DLSS frame generation (said once)");
                    }
                    false
                }
            };
            // A frame without a field (no pure turn, a pole) only goes
            // unwarped; Streamline refusing the field's tag pauses the warp.
            if recorded {
                out.field = slot.clone();
            }
        }
        // A warped picture goes to generation only with its field.
        if use_picture && !recorded {
            note(State::NoField);
        }
        use_picture &= recorded;
    }
    if use_picture {
        out.picture = out.work.output.clone();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paths_keep_the_default_and_a_refused_field_pauses() {
        assert_eq!(
            WarpPath::for_generation(false, false),
            Some(WarpPath::FrameGeneration)
        );
        assert_eq!(
            WarpPath::for_generation(true, false),
            Some(WarpPath::RotationField)
        );
        assert_eq!(WarpPath::for_generation(true, true), None);
        assert_eq!(WarpPath::Direct.radius(2.0), 2.0);
        assert_eq!(WarpPath::FrameGeneration.radius(2.0), 2.0);
        assert_eq!(WarpPath::RotationField.radius(2.0), 0.0);
        // A 16:9 picture letterboxed on a 16:10 screen is warped too, but not
        // for generation, whose tags are the window's.
        assert!(WarpPath::Direct.scaled());
        assert!(!WarpPath::FrameGeneration.scaled() && !WarpPath::RotationField.scaled());
    }

    #[test]
    fn a_reason_is_said_when_it_changes_at_most_every_ten_seconds_and_counted_each_minute() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (ready, active) = (State::Ready as usize, State::Active as usize);
        let mut report = Report::NEW;
        assert_eq!(report.present(ready, at(0)), (true, None));
        assert_eq!(report.present(ready, at(40)), (false, None));
        assert_eq!(report.present(active, at(80)), (true, None));
        // Back and forth: held back, then said once it lasts.
        assert_eq!(report.present(ready, at(120)), (false, None));
        assert_eq!(report.present(ready, at(9_999)), (false, None));
        assert_eq!(report.present(ready, at(10_000)), (true, None));
        assert_eq!(report.present(ready, at(30_000)), (false, None));
        let (say, counts) = report.present(active, at(60_000));
        let counts = counts.expect("the minute's counts");
        assert!(say);
        assert_eq!((counts[ready], counts[active]), (6, 2));
        assert_eq!(counted(&counts), "2 warped; 6 not: 6 (the turn to add is under 0.02 degrees)");
        // Counted anew.
        assert_eq!(report.present(active, at(60_040)), (false, None));
        assert_eq!(report.counts[active], 1);
        assert_eq!(counted(&[0; OUTCOMES]), "0 warped; 0 not");
        // Every outcome is told apart.
        let words: std::collections::HashSet<_> = (0..OUTCOMES).map(outcome_said).collect();
        assert_eq!(words.len(), OUTCOMES);
    }

    #[test]
    fn margins_are_whole_groups_of_eight_up_to_256() {
        for value in [None, Some(""), Some("-96"), Some("NaN"), Some("bad")] {
            assert_eq!(margin_pixels(value), 96, "{value:?}");
        }
        for value in [Some("0"), Some(" 0 "), Some("1"), Some("7")] {
            assert_eq!(margin_pixels(value), 0, "{value:?}");
        }
        assert_eq!(margin_pixels(Some(" 96 ")), 96);
        assert_eq!(margin_pixels(Some("99")), 96);
        assert_eq!(margin_pixels(Some("1024")), 256);
    }

    #[test]
    fn switches_read_on_and_off_and_keep_the_default_otherwise() {
        assert!(switch(None, true) && !switch(None, false));
        for off in ["0", "off", " FALSE ", "no"] {
            assert!(!switch(Some(off), true), "{off}");
        }
        for on in ["1", "on", "True", "yes"] {
            assert!(switch(Some(on), false), "{on}");
        }
        for other in ["", "2", "maybe"] {
            assert!(
                switch(Some(other), true) && !switch(Some(other), false),
                "{other}"
            );
        }
    }

    #[test]
    fn the_defaults_once_on_are_a_pure_turn_of_at_most_1_9_degrees() {
        let s = Settings::read(|_| None);
        assert_eq!((s.camera.orbit, s.camera.stick_pitch), (0.0, 0.0));
        assert_eq!((reach_of(s.reach, None), s.edge_pad, s.input_delay_ms), (1.9, 96, 0.0));
        assert!(s.with_fg && s.fg_field && !s.trace);
        let set = |name: &str, value: &str| {
            let (name, value) = (name.to_owned(), value.to_owned());
            Settings::read(move |n| (n == name).then(|| value.clone()))
        };
        let reach = |value: &str| reach_of(set("LEONIDA_FRAME_WARP_MAX_DEG", value).reach, None);
        assert_eq!([" 2.5 ", "bad", "40", "0.1"].map(reach), [2.5, 1.9, 15.0, 0.5]);
        assert_eq!(
            set("LEONIDA_FRAME_WARP_INPUT_DELAY_MS", "80").input_delay_ms,
            50.0
        );
        assert!(!set("LEONIDA_FRAME_WARP_WITH_FG", "0").with_fg);
        assert!(!set("LEONIDA_FRAME_WARP_FG_FIELD", "off").fg_field);
        assert_eq!(set("LEONIDA_FRAME_WARP_ORBIT", "0.5").camera.orbit, 0.5);
        assert!(set("LEONIDA_FRAME_WARP_TRACE", "1").trace);
    }

    #[test]
    fn reach_prefers_a_valid_variable_then_the_setting_then_1_9() {
        let variable = |text: &str| parse_reach(text);
        assert_eq!(reach_of(None, None), 1.9);
        assert_eq!(reach_of(None, Some(3.0)), 3.0);
        assert_eq!(reach_of(variable(" 2.5 "), Some(3.0)), 2.5);
        assert_eq!(reach_of(variable("bad"), Some(3.0)), 3.0);
        assert_eq!(reach_of(variable("NaN"), None), 1.9);
        assert_eq!(reach_of(None, Some(f32::INFINITY)), 1.9);
        assert_eq!(reach_of(None, Some(0.1)), 0.5);
        assert_eq!(reach_of(variable("40"), None), 15.0);
    }

    #[test]
    fn the_dll_is_found_in_the_first_folder_that_has_it() {
        let root = std::env::temp_dir().join(format!("leonida-framewarp-{}", std::process::id()));
        let (empty, with) = (root.join("empty"), root.join("with"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&with).unwrap();
        std::fs::write(with.join(DLL), b"").unwrap();
        assert_eq!(find_dll([empty.clone()].into_iter()), None);
        assert_eq!(
            find_dll([empty, with.clone()].into_iter()),
            Some(with.join(DLL))
        );
        // Under a folder, a few levels down, as NVIDIA's model folder keeps it.
        let deep = root
            .join("models")
            .join("latewarp")
            .join("versions")
            .join("1");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join(DLL), b"").unwrap();
        assert_eq!(find_below(&root.join("models"), 4), Some(deep.join(DLL)));
        assert_eq!(find_below(&root.join("models"), 3), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Turned off between a list's recording and its submission: the feature
    /// lives until the list has run.
    #[test]
    fn a_list_keeps_the_feature_it_recorded_with_after_the_engine_is_gone() {
        // Null handle and map: nothing of NGX's to release.
        let made: SharedLatewarp = Arc::new(Mutex::new(Latewarp {
            params: std::ptr::null_mut(),
            handle: std::ptr::null_mut(),
            size: [0; 2],
            frame: 0,
            matrices: [[0.0; 16]; 4],
            failed: false,
        }));
        let alive = Arc::downgrade(&made);
        let presented = Presented {
            work: WarpWork {
                ngx: Some(made.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        drop(made);
        let held = presented.keep().expect("the list keeps what it recorded");
        assert_eq!(alive.strong_count(), 1);
        drop(held);
        assert_eq!(alive.strong_count(), 0);
        assert!(Presented::default().keep().is_none());
    }

    #[test]
    fn states_read_back_and_notes_are_dropped_while_off() {
        for v in 0..=15u8 {
            let state = State::from_u8(v);
            assert_eq!(state as u8, if v == 15 { 0 } else { v });
        }
        // Off in the tests: a note changes nothing.
        assert!(!active());
        STATE.store(State::Ready as u8, Relaxed);
        note(State::Stretched);
        assert_eq!(State::from_u8(STATE.load(Relaxed)), State::Ready);
    }
}
