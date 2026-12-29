//! Reflex (NVIDIA's low latency mode): the driver holds the title's update
//! thread at the start of a game tick until the card can take the frame that
//! tick makes, so the frame's input is read as late as it can be and no
//! frame waits in the queue behind another.
//!
//! The driver needs two things from an application: a call in which it may
//! sleep, just before a frame's simulation reads its input, and markers that
//! say where a frame's simulation, its submission and its present begin and
//! end, each with the frame's number. The title has neither (a console has
//! no such driver), so the layer gives both from what it knows of the
//! title's frame:
//!
//! - The sleep and the simulation's markers stand around the title's
//!   in-game tick (`leonida_game::hooks::Hooks::ingame_tick`), on its update
//!   thread: the tick runs the job graph that reads the pads, updates the
//!   game, then waits for the render thread and builds the frame's draws.
//! - The title's submit thread begins a frame at the origin event
//!   ([`crate::frame`]), but its submission begins with the first work of
//!   the frame sent to the card ([`StartPending`]), behind the waits for the
//!   card ahead of it: the driver counts the submission as the
//!   application's time and doses its sleep by it. It ends once the frame's
//!   final list (the present's copy) is sent and signalled ([`submitted`]).
//!   The present's markers stand around the swap chain's call
//!   ([`around_present`]); with frame generation the first picture sent for
//!   the frame carries its number.
//!
//! A frame's number is given at its tick, behind the driver's sleep
//! (through Streamline before it: its sleep takes the number), and has to
//! stand on its present, which another thread makes a tick or two later.
//! It goes there with the frame, by the three places where the title hands
//! a frame on:
//!
//! - The update thread flips the frame heaps once in the tick, when the
//!   render thread has finished the frame before and before it is let into
//!   this one ([`frame_built`]): the tick's number waits there for the
//!   render thread. A number still waiting from an earlier flip is of a
//!   frame the render thread never began.
//! - The render thread begins a frame by posting its token item to the
//!   submit thread ([`frame_posted`], `Hooks::post_frame_token`): the
//!   number joins a queue in the items' order. With no number waiting (a
//!   frame no tick built: the loading screen) the queue gets 0, a frame
//!   without markers; through Streamline, whose frame generation needs a
//!   number on every present, a new one.
//! - The submit thread runs that item as the origin event and takes the
//!   queue's oldest number; the present that follows carries it.
//!
//! A tick that builds no frame (a change of the game's state) marks a
//! simulation whose number no present takes.
//!
//! The calls are NVAPI's (`nvapi64.dll`): the driver's own on Windows, and
//! under Proton dxvk-nvapi's, which hands them to vkd3d-proton's low latency
//! device (`VK_NV_low_latency2`). dxvk-nvapi numbers the frames anew in the
//! order it first sees each; vkd3d-proton takes the number 0 as none,
//! expects the presents' numbers to rise, and gives each submission the
//! lowest number of a simulation start above the last present's end. Numbers
//! from one counter that only ticks draw on, first marked at their ticks and
//! presented in the ticks' order, meet all of it, also where frames of ticks
//! and frames of none mix (into and out of the loading screen). Through
//! Streamline a present can come out of order there.
//!
//! `LEONIDA_REFLEX_MARKERS=legacy` puts the markers back where they were:
//! every frame numbered before the sleep, the submission from the origin
//! event to the title's present. `origin`, which comes with
//! `LEONIDA_FRAME_PACER=steady`, is a third placement ([`Placement::Origin`]).
//!
//! The mode is asked for ([`set`]: off, on, or on with boost, which also
//! holds the card at its highest clock whatever the load) by the layer's
//! settings, at the start and from its menu while the title runs. What is
//! asked for is given to the driver by the title's thread that next comes
//! to a tick, an origin event or a present, so NVAPI is first called where
//! the host device is sure to be there, and is not loaded at all while the
//! mode stays off.
//!
//! The same marks go to a program that measures latency from outside, while one
//! listens ([`leonida_core::pcl`], `LEONIDA_LATENCY_MARKS`), with the mode off
//! and on a card that is not NVIDIA's too: the numbers then come from the same
//! places, and no driver is told ([`MARKS_ONLY`]).
//!
//! While the title draws next to nothing the card is held at its highest clock
//! too, with the mode at on ([`lift`], [`crate::cardawake`]).

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::core::Interface;

/// NVAPI's functions, by their numbers for `nvapi_QueryInterface`.
const INITIALIZE: u32 = 0x0150_E828;
const SET_SLEEP_MODE: u32 = 0xAC1C_A9E0;
const SLEEP: u32 = 0x852C_D1D2;
const SET_LATENCY_MARKER: u32 = 0xD998_4C05;

/// `NV_SET_SLEEP_MODE_PARAMS_V1`.
#[repr(C)]
struct SleepMode {
    version: u32,
    low_latency: u8,
    boost: u8,
    /// The shortest frame the driver's sleep allows, 0 for no limit.
    minimum_interval_us: u32,
    use_markers: u8,
    use_min_queue_time: u8,
    reserved: [u8; 30],
}

/// `NV_LATENCY_MARKER_PARAMS_V1`.
#[repr(C)]
struct Marker {
    version: u32,
    frame: u64,
    kind: u32,
    reserved0: u64,
    reserved: [u8; 56],
}

const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Marker>() == 88);

/// A structure's version word: its size, and version 1 above it.
const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// `NV_LATENCY_MARKER_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Kind {
    SimulationStart = 0,
    SimulationEnd = 1,
    SubmitStart = 2,
    SubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
    /// The first frame to begin behind a ping's arrival ([`leonida_core::pcl`]).
    PcLatencyPing = leonida_core::pcl::PING,
}

struct Api {
    /// There is no driver to tell or to sleep in ([`MARKS_ONLY`]).
    marks_only: bool,
    /// Through Streamline (`crate::slfg`, whose frame generation needs its
    /// Reflex): the NVAPI fields are not used.
    streamline: bool,
    /// The host device (it lives as long as the process), as NVAPI takes it.
    device: usize,
    set_sleep_mode: unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
    sleep: unsafe extern "C" fn(*mut c_void) -> i32,
    marker: unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32,
    /// `NvAPI_D3D_GetLatency`, looked for with `LEONIDA_REFLEX_CPU_BOUND=1`
    /// ([`crate::reflex_cpu`]) or for the log's line ([`reports`]).
    latency: Option<crate::reflex_cpu::GetLatency>,
}

unsafe extern "C" fn no_mode(_: *mut c_void, _: *mut SleepMode) -> i32 {
    -1
}
unsafe extern "C" fn no_sleep(_: *mut c_void) -> i32 {
    -1
}
unsafe extern "C" fn no_marker(_: *mut c_void, _: *mut Marker) -> i32 {
    -1
}

/// For a listener while the driver has no low latency mode on: the frames are
/// numbered and marked for it, and nothing else is called.
static MARKS_ONLY: Api = Api {
    marks_only: true,
    streamline: false,
    device: 0,
    set_sleep_mode: no_mode,
    sleep: no_sleep,
    marker: no_marker,
    latency: None,
};

/// `LEONIDA_LATENCY_MARKS`: the marks go to who listens for them.
fn marks_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_LATENCY_MARKS"))
}

/// `LEONIDA_LATENCY_REPORT`: the log's line of how old frames are.
fn reports() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_LATENCY_REPORT"))
}

/// What the driver's low latency mode is asked to be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Mode {
    Off = 0,
    On = 1,
    /// On, and the card held at its highest clock.
    Boost = 2,
}

/// NVAPI's calls, or why there are none; looked for when the mode is first
/// asked to be on.
static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// The mode asked for, the one last given to the driver (`NONE` before the
/// first), and whether the driver has the mode on.
static WANTED: AtomicU8 = AtomicU8::new(Mode::On as u8);
static GIVEN: AtomicU8 = AtomicU8::new(NONE);
static ACTIVE: AtomicBool = AtomicBool::new(false);
const NONE: u8 = u8::MAX;

/// Asks for `mode`, from any thread at any time.
pub fn set(mode: Mode) {
    WANTED.store(mode as u8, Relaxed);
}

/// For the settings menu: how the mode stands now.
pub fn status() -> String {
    if paused_for_xefg(WANTED.load(Relaxed), crate::xefg::presents(), reflex_with_xefg()) {
        return leonida_core::i18n::text("status.reflex_paused_xefg").to_owned();
    }
    let wanted = wanted_now();
    if GIVEN.load(Relaxed) != wanted {
        return leonida_core::i18n::text("status.reflex_next_frame").to_owned();
    }
    match API.get() {
        Some(Err(why)) if wanted != Mode::Off as u8 => leonida_core::i18n::format("status.not_there", &[why]),
        _ if wanted != Mode::Off as u8 && !ACTIVE.load(Relaxed) => {
            leonida_core::i18n::text("status.reflex_refused").to_owned()
        }
        _ => String::new(),
    }
}

/// The calls while the mode is on. A change of what is asked for is given
/// to the driver first.
/// The mode asked for; at least on while Streamline generates frames,
/// which needs Reflex; off while Intel's XeSS frame generation presents
/// (`crate::xefg`): its latency library (XeLL) sleeps before each frame
/// itself, and two sleepers fight over present counts that differ (Intel's
/// swap chain presents the generated frames too). `LEONIDA_REFLEX_WITH_XEFG=1`
/// keeps both.
fn wanted_now() -> u8 {
    let wanted = WANTED.load(Relaxed);
    if paused_for_xefg(wanted, crate::xefg::presents(), reflex_with_xefg()) {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                "Reflex: paused while XeSS frame generation uses Intel XeLL (LEONIDA_REFLEX_WITH_XEFG=1 keeps both)"
            );
        }
        return Mode::Off as u8;
    }
    if wanted == Mode::Off as u8 && crate::dlssfg::streamline_count() != 0 { Mode::On as u8 } else { wanted }
}

/// Reflex asked for (`wanted` not off) is paused: Intel's XeSS frame
/// generation presents and `LEONIDA_REFLEX_WITH_XEFG=1` is not set.
fn paused_for_xefg(wanted: u8, xefg: bool, both: bool) -> bool {
    wanted != Mode::Off as u8 && xefg && !both
}

/// `LEONIDA_REFLEX_WITH_XEFG=1`: NVIDIA Reflex stays on beside XeLL.
fn reflex_with_xefg() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_REFLEX_WITH_XEFG").is_ok_and(|v| v.trim() == "1"))
}

fn api() -> Option<&'static Api> {
    #[cfg(test)]
    if testing::listens() {
        return Some(&MARKS_ONLY);
    }
    let wanted = wanted_now();
    if GIVEN.load(Relaxed) != wanted {
        give(wanted);
    } else if ACTIVE.load(Relaxed) && WITHIN_GIVEN.load(Relaxed) != within() {
        // (By turns: `crate::turns`.)
        let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(api) = active_api().filter(|api| !api.marks_only) {
            tell(api, told(wanted, crate::reflex_cpu::skips_sleep(), LIFTED.load(Relaxed)));
        }
    }
    active_api()
}

/// Whether frames are numbered and marked: for the driver, or for a listener.
fn marks() -> bool {
    #[cfg(test)]
    if testing::listens() {
        return true;
    }
    ACTIVE.load(Relaxed) || leonida_core::pcl::listened()
}

/// Held while a mode, a pause of it ([`pause_driver`]) or a lift ([`lift`])
/// is given to the driver.
static GIVING: Mutex<()> = Mutex::new(());

/// The card is held at its highest clock whatever the mode asks ([`lift`]).
static LIFTED: AtomicBool = AtomicBool::new(false);

/// What the driver is told for `mode`, `paused` while the processor is the
/// limit ([`pause_driver`]) and `lifted` ([`lift`]): whether its low latency
/// mode is on, and whether the card is held at its highest clock. Neither
/// with the mode off.
const fn told(mode: u8, paused: bool, lifted: bool) -> (bool, bool) {
    let on = mode != Mode::Off as u8;
    (on && !paused, on && (lifted || (!paused && mode == Mode::Boost as u8)))
}

/// Whether the driver's sleep weighs what overlaps within a frame too, and not only from one frame to the next (`LEONIDA_REFLEX_WITHIN`, on;
/// `0`: as before). The title sends a frame in some ten submissions while it still records it. A sleep that knows the frames alone lets the tick
/// begin so late that the card runs dry between two of them. (Origin: native/NOTICE.md.)
static WITHIN: crate::turns::Switch = crate::turns::Switch::on_by_default("LEONIDA_REFLEX_WITHIN");
/// The driver refused a mode for it.
static WITHIN_REFUSED: AtomicBool = AtomicBool::new(false);
/// As the driver has it.
static WITHIN_GIVEN: AtomicBool = AtomicBool::new(false);

fn within() -> bool {
    WITHIN.on() && !WITHIN_REFUSED.load(Relaxed)
}

/// `NvAPI_D3D_SetSleepMode`.
type SetSleepMode = unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32;

/// Streamline has given the driver its mode anew: [`WITHIN`] goes with it at the next frame.
pub(crate) fn given_by_streamline() {
    WITHIN_GIVEN.store(false, Relaxed);
}

/// The mode for the driver, and again without [`WITHIN`] if it refuses it with that.
fn set_mode(set: SetSleepMode, device: usize, mode: &mut SleepMode) -> i32 {
    mode.use_min_queue_time = u8::from(mode.low_latency != 0 && within());
    WITHIN_GIVEN.store(within(), Relaxed);
    // SAFETY: the host device and a structure of the version it names. The
    // mode is the device's: a swap chain made later takes it.
    let status = unsafe { set(device as *mut c_void, mode) };
    if status == 0 || mode.use_min_queue_time == 0 {
        return status;
    }
    mode.use_min_queue_time = 0;
    // SAFETY: as above.
    let without = unsafe { set(device as *mut c_void, mode) };
    if without == 0 {
        WITHIN_REFUSED.store(true, Relaxed);
        tracing::info!(status, "Reflex: the driver weighs the frames alone; it refuses the mode with what overlaps within one");
    }
    without
}

/// Streamline has no word for [`WITHIN`]: the mode it just gave the driver is given once more, with it. If the driver refuses, Streamline's stays.
fn within_behind_streamline(boost: bool, interval_us: u32) {
    if !within() {
        WITHIN_GIVEN.store(false, Relaxed);
        return;
    }
    static NVAPI: OnceLock<Result<Api, String>> = OnceLock::new();
    let Ok(api) = NVAPI.get_or_init(nvapi) else { return };
    let mut mode = SleepMode {
        version: version::<SleepMode>(),
        low_latency: 1,
        boost: u8::from(boost),
        minimum_interval_us: interval_us,
        use_markers: u8::from(crate::slfg::markers_optimize()),
        use_min_queue_time: 0,
        reserved: [0; 30],
    };
    let status = set_mode(api.set_sleep_mode, api.device, &mut mode);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 4 {
        tracing::info!(status, within = mode.use_min_queue_time, "Reflex: Streamline's mode is given again, weighing what overlaps within a frame (LEONIDA_REFLEX_WITHIN)");
    }
}

/// Tells the driver, through Streamline or NVAPI: 0 when it took it.
fn tell(api: &Api, (low_latency, boost): (bool, bool)) -> i32 {
    if api.streamline {
        let status = crate::slfg::reflex_set(if low_latency { 1 + u32::from(boost) } else { 0 });
        if status == 0 && low_latency {
            within_behind_streamline(boost, crate::slfg::frame_limit_us());
        }
        return status;
    }
    let mut mode = SleepMode {
        version: version::<SleepMode>(),
        low_latency: u8::from(low_latency),
        boost: u8::from(boost),
        minimum_interval_us: if low_latency { LIMIT_US.load(Relaxed) } else { 0 },
        use_markers: 1,
        use_min_queue_time: 0,
        reserved: [0; 30],
    };
    set_mode(api.set_sleep_mode, api.device, &mut mode)
}

/// The shortest frame the driver's sleep is to allow, 0 for no limit
/// ([`follow_cap`]).
static LIMIT_US: AtomicU32 = AtomicU32::new(0);

/// The title's frame-rate cap is kept by the driver's sleep too
/// (`LEONIDA_REFLEX_LIMIT=0`: not). By itself the cap holds a finished frame before its present, and
/// the frames behind it in turn, so all of them are that much older when they
/// are seen; the sleep holds the tick before it reads the input. The frame clock
/// stays, and finds next to nothing left to wait for.
fn follow_cap() {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_REFLEX_LIMIT")) {
        return;
    }
    let generated = crate::dlssfg::runs_or_is_wanted() || crate::xefg::presents();
    let limit = limit_us(crate::frame::interval(), generated);
    if LIMIT_US.swap(limit, Relaxed) != limit {
        tracing::info!(limit, "Reflex: the shortest frame its sleep allows, in microseconds (LEONIDA_REFLEX_LIMIT; 0: any)");
        // The mode is given anew with it.
        GIVEN.store(NONE, Relaxed);
    }
}

/// Never shorter than the clock's `interval`, so that the clock does not wait on
/// top. None while pictures are `generated`, which the driver counts too, and
/// none for a cap under 20 frames a second: the sleep cannot be ended early.
fn limit_us(interval: Duration, generated: bool) -> u32 {
    if generated || interval > Duration::from_millis(50) { 0 } else { interval.as_nanos().div_ceil(1000) as u32 }
}

/// Whether frames that come `between` microseconds apart are as many as `limit`
/// lets through (0: no limit). With fewer it is no part of what holds them. While
/// the mode is `paused` they have to come closer to it: a pause may make them a
/// little faster, and one threshold for both would end it for that again and again.
fn at_cap(limit: u32, between: u32, paused: bool) -> bool {
    limit != 0 && between <= limit + limit / if paused { 32 } else { 8 }
}

/// The microseconds from one present to the next, a mean of some 16 frames. To be
/// asked once a frame, by the thread that presents.
fn between_presents() -> u32 {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    static LAST_US: AtomicU64 = AtomicU64::new(0);
    static MEAN_US: AtomicU32 = AtomicU32::new(0);
    let now = BEGAN.get_or_init(Instant::now).elapsed().as_micros() as u64;
    let mean = mean_of(MEAN_US.load(Relaxed), now - LAST_US.swap(now, Relaxed).min(now));
    MEAN_US.store(mean, Relaxed);
    mean
}

/// `mean` with one more frame of `us` in it; one of more than 100 ms, a loading
/// screen's or a hitch's, counts as that.
fn mean_of(mean: u32, us: u64) -> u32 {
    let us = us.min(100_000) as u32;
    if mean == 0 { us } else { (mean * 15 + us) / 16 }
}

/// Whether the driver has its low latency mode on (or paused while the
/// processor is the limit).
pub(crate) fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// Has the driver hold the card at its highest clock whatever the load, or
/// no longer: the boost of the mode beside whatever was asked for, which
/// stays as it is. Only while the mode is on in the driver: nothing is loaded
/// or told for a player who has it off. Called at every present
/// ([`crate::cardawake`]).
pub(crate) fn lift(awake: bool) {
    let awake = awake && ACTIVE.load(Relaxed);
    if LIFTED.load(Relaxed) == awake {
        return;
    }
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    LIFTED.store(awake, Relaxed);
    let Some(api) = active_api().filter(|api| !api.marks_only) else { return };
    let (mode, paused) = (GIVEN.load(Relaxed), crate::reflex_cpu::skips_sleep());
    let now = told(mode, paused, awake);
    if now == told(mode, paused, !awake) {
        return;
    }
    let status = tell(api, now);
    if status != 0 {
        REFUSED.fetch_add(1, Relaxed);
        // Asked again at the next present: the card is not left awake for a
        // refusal. A refused lift waits for the next stretch.
        LIFTED.store(LIFTED.load(Relaxed) || !awake, Relaxed);
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 16 {
        tracing::info!(
            awake,
            status,
            "card clocks: {} (LEONIDA_CARD_AWAKE)",
            if awake { "kept up while the title draws next to nothing" } else { "the driver's again" }
        );
    }
}

/// Gives the mode asked for to the driver: one thread at a time.
#[cold]
fn give(wanted: u8) {
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let on = wanted != Mode::Off as u8;
    // Off with NVAPI never loaded: nothing to tell the driver.
    let api = if on { Some(API.get_or_init(load)) } else { API.get() };
    let active = match api {
        None => false,
        Some(Err(why)) => {
            if on {
                tracing::info!("Reflex: not available: {why}");
            }
            false
        }
        Some(Ok(api)) => {
            let boost = wanted == Mode::Boost as u8;
            let status = tell(api, told(wanted, false, LIFTED.load(Relaxed)));
            if status != 0 {
                tracing::warn!(status, "Reflex: NvAPI_D3D_SetSleepMode refused the low latency mode (status -3: the driver has none)");
                false
            } else if on {
                tracing::info!(
                    boost,
                    "Reflex: low latency mode on; the update thread sleeps before each game tick for as long as the driver says"
                );
                true
            } else {
                tracing::info!("Reflex: low latency mode off");
                false
            }
        }
    };
    if marks_wanted() {
        // (Streamline sends the events itself.)
        leonida_core::pcl::begin(!matches!(api, Some(Ok(api)) if api.streamline), crate::host::shown_window);
    }
    ACTIVE.store(active, Relaxed);
    GIVEN.store(wanted, Relaxed);
    // A new mode: no pause, the CPU-bound verdict starts anew.
    crate::reflex_cpu::given(LAST.load(Relaxed));
}

/// Pauses the driver's low latency mode (`paused`) or gives it back as asked
/// for, through NVAPI, while the CPU-bound verdict of `generation` stands
/// ([`crate::reflex_cpu`]). The markers stay on, so the driver's reports go
/// on. A pause is no new mode: what is asked for and given stays.
#[cold]
fn pause_driver(api: &Api, paused: bool, generation: u64) {
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    if !ACTIVE.load(Relaxed) || crate::reflex_cpu::generation() != generation {
        return;
    }
    let status = tell(api, told(GIVEN.load(Relaxed), paused, LIFTED.load(Relaxed)));
    if status != 0 {
        REFUSED.fetch_add(1, Relaxed);
        // Once: a refused return is asked again at each frame (counted in
        // the minute's line).
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(status, paused, "Reflex: the driver refused the change of the low latency mode while CPU-bound");
        }
    }
    crate::reflex_cpu::applied(paused, generation, status == 0);
}

/// A frame presented through NVAPI's mode ([`around_present`]): the
/// CPU-bound verdict, and the pause it asks for.
fn cpu_bound_frame(api: &Api, frame: u64, present_us: u64) {
    // (A cap the frames reach is kept by the sleep: without it the frame clock holds the frames again.)
    let between = between_presents();
    let held = crate::reflex_cpu::needs_sleep() || at_cap(LIMIT_US.load(Relaxed), between, crate::reflex_cpu::skips_sleep());
    let issued = crate::reflex_cpu::whole().then(|| LAST.load(Relaxed));
    let want = crate::reflex_cpu::presented(frame, crate::reflex_cpu::load(present_us), held, issued, |results| {
        // SAFETY: the host device and a structure of the version it names.
        api.latency.map(|latency| unsafe { latency(api.device as *mut c_void, results) })
    });
    if let Some((paused, generation)) = want {
        pause_driver(api, paused, generation);
    }
}

fn load() -> Result<Api, String> {
    if crate::slfg::reflex_ready() {
        tracing::info!("Reflex: through Streamline (its frame generation needs Streamline's Reflex and PCL markers)");
        return Ok(Api {
            marks_only: false,
            streamline: true,
            device: 0,
            set_sleep_mode: no_mode,
            sleep: no_sleep,
            marker: no_marker,
            latency: None,
        });
    }
    nvapi()
}

/// The driver's own functions, whether or not Streamline has them too.
fn nvapi() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let host = crate::host::host().ok_or("no host device")?;
    let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
    // SAFETY: a terminated name.
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        return Err("no nvapi64.dll: the card's driver is not NVIDIA's".into());
    }
    // SAFETY: a loaded module and a terminated name.
    let query = unsafe { GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()) }
        .ok_or("nvapi64.dll has no nvapi_QueryInterface")?;
    // SAFETY: NVAPI's one export, which takes a function's number and
    // returns the function or null.
    let query: unsafe extern "C" fn(u32) -> *mut c_void = unsafe { std::mem::transmute(query) };
    let find = |id: u32, name: &str| {
        // SAFETY: as above.
        let f = unsafe { query(id) };
        if f.is_null() { Err(format!("NVAPI has no {name}")) } else { Ok(f) }
    };
    // SAFETY: each is NVAPI's function of that number, with its signature
    // from NVAPI's header.
    let (initialize, set_sleep_mode, sleep, marker) = unsafe {
        (
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(find(INITIALIZE, "NvAPI_Initialize")?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32>(find(
                SET_SLEEP_MODE,
                "NvAPI_D3D_SetSleepMode",
            )?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void) -> i32>(find(SLEEP, "NvAPI_D3D_Sleep")?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32>(find(
                SET_LATENCY_MARKER,
                "NvAPI_D3D_SetLatencyMarker",
            )?),
        )
    };
    // SAFETY: NVAPI's initialisation, which takes nothing.
    let status = unsafe { initialize() };
    if status != 0 {
        return Err(format!("NvAPI_Initialize: status {status}"));
    }
    // SAFETY: NVAPI's function of that number, with its signature from
    // NVAPI's header. Optional: without it the sleep stays.
    let latency = (crate::reflex_cpu::enabled() || reports())
        .then(|| find(crate::reflex_cpu::GET_LATENCY, "NvAPI_D3D_GetLatency").ok())
        .flatten()
        .map(|f| unsafe { std::mem::transmute::<*mut c_void, crate::reflex_cpu::GetLatency>(f) });
    if crate::reflex_cpu::enabled() && latency.is_none() {
        tracing::info!("Reflex: NVAPI has no NvAPI_D3D_GetLatency; LEONIDA_REFLEX_CPU_BOUND has no effect");
    }
    Ok(Api { marks_only: false, streamline: false, device: host.device.as_raw() as usize, set_sleep_mode, sleep, marker, latency })
}

/// Where the submission's and the present's markers go
/// (`LEONIDA_REFLEX_MARKERS`, read once).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Placement {
    /// The default: a tick's number drawn behind the driver's sleep (through
    /// Streamline before it), frames no tick built without markers (through
    /// Streamline with a number of their own), the submission from the
    /// frame's first work to the signal behind its last list, the present's
    /// markers around the swap chain's call.
    Work,
    /// `LEONIDA_REFLEX_MARKERS=legacy`: every number drawn before the sleep,
    /// every frame numbered, the submission from the origin event to the
    /// title's present, the present's markers around the layer's present.
    Legacy,
    /// `LEONIDA_REFLEX_MARKERS=origin`, and with `LEONIDA_FRAME_PACER=steady`
    /// unless the variable names another: every frame numbered before the
    /// sleep and its submission from the origin event, as [`Self::Legacy`];
    /// it ends before the first blocking wait for the flip, or else as the
    /// title's present begins ([`submit_end_before_pace`]); the simulation
    /// ends where the update thread flips the frame heaps, before it waits
    /// for the render thread; the present's markers as in [`Self::Work`].
    /// Taken over from the port `docs/credits.md` names, GPL-3.0-or-later.
    Origin,
}

fn parse_placement(value: Option<&str>, steady: bool) -> Placement {
    let is = |word: &str| value.is_some_and(|v| v.trim().eq_ignore_ascii_case(word));
    if is("legacy") {
        Placement::Legacy
    } else if is("origin") || (steady && !is("work")) {
        Placement::Origin
    } else {
        Placement::Work
    }
}

fn placement() -> Placement {
    static PLACEMENT: OnceLock<Placement> = OnceLock::new();
    *PLACEMENT.get_or_init(|| {
        let asked = std::env::var("LEONIDA_REFLEX_MARKERS").ok();
        let placement = parse_placement(asked.as_deref(), crate::frame::steady_asked());
        if placement == Placement::Legacy {
            tracing::info!("Reflex: markers at the origin event and the title's present (LEONIDA_REFLEX_MARKERS=legacy)");
        }
        placement
    })
}

/// Whether the markers are those that come with the steady frame pacer, for
/// the line at the start.
pub(crate) fn from_origin() -> bool {
    placement() == Placement::Origin
}

/// Whether every frame takes a number, a frame no tick built too, and a
/// tick's number is drawn before the driver's sleep: through Streamline,
/// whose frame generation needs a number on every present and whose sleep
/// takes the tick's, and with the placements from the origin event. Otherwise
/// only ticks draw numbers, behind the sleep, so the ticks' numbers have no
/// gaps and no present of a frame without a tick passes one.
fn every_frame(placement: Placement, streamline: bool) -> bool {
    placement != Placement::Work || streamline
}

/// The counter the frames' numbers come from (the first is 1).
static LAST: AtomicU64 = AtomicU64::new(0);

fn number() -> u64 {
    LAST.fetch_add(1, Relaxed) + 1
}

/// The number of a frame no tick built: a new one, or 0 (no markers).
fn own_frame(placement: Placement, streamline: bool) -> Frame {
    (if every_frame(placement, streamline) { number() } else { 0 }, false)
}

fn through_streamline() -> bool {
    matches!(API.get(), Some(Ok(api)) if api.streamline)
}

/// The frame of the tick being run (only the update thread ticks), and the
/// last one whose heaps flipped.
static TICK: AtomicU64 = AtomicU64::new(0);
static FLIPPED: AtomicU64 = AtomicU64::new(0);

/// The frame the update thread has built and the render thread has not
/// begun, 0 for none.
static BUILT: AtomicU64 = AtomicU64::new(0);

/// A frame's number (0: none, the frame goes without markers), and whether
/// a tick gave it.
type Frame = (u64, bool);

/// Frames whose token item the render thread has posted and the submit
/// thread has not run, oldest first, and the frame the submit thread is in.
#[derive(Default)]
struct Submitting {
    posted: VecDeque<Frame>,
    current: Option<Frame>,
    /// The frame the submit thread began whose submission has not started
    /// (no work of it sent to the card yet); 0: none.
    unstarted: u64,
    /// The thread that began the current frame (the system's number; 0: none).
    thread: u32,
    /// The frame whose submission has ended already, before the wait for its
    /// flip ([`submit_end_before_pace`]); 0: none.
    ended: u64,
}

impl Submitting {
    /// The submit thread begins a frame: the oldest posted, else `own`.
    fn begin(&mut self, placement: Placement, own: impl FnOnce() -> Frame) -> Frame {
        let frame = self.posted.pop_front().unwrap_or_else(own);
        self.current = Some(frame);
        self.unstarted = if placement == Placement::Work { frame.0 } else { 0 };
        self.thread = this_thread();
        self.ended = 0;
        frame
    }

    /// The submit thread waits for the flip: the frame it is in whose
    /// submission ends here, 0 for none (another thread, a frame without
    /// markers, or one that has ended).
    fn end_before_wait(&mut self) -> u64 {
        let here = self.thread == this_thread();
        match self.current {
            Some((frame, _)) if here && self.ended != frame => {
                self.ended = frame;
                frame
            }
            _ => 0,
        }
    }

    /// Whether the submission of `frame`, being presented, had ended before
    /// its wait.
    fn had_ended(&mut self, frame: u64) -> bool {
        std::mem::take(&mut self.ended) == frame && frame != 0
    }

    /// The frame whose submission starts now, 0 for none (started already).
    fn start(&mut self) -> u64 {
        std::mem::take(&mut self.unstarted)
    }

    /// Whether `frame`'s submission starts now: it had sent nothing yet.
    fn start_of(&mut self, frame: u64) -> bool {
        frame != 0 && self.unstarted == frame && self.start() == frame
    }

    /// The title's present of `frame` has returned: whether its submission
    /// had started. A frame that sent nothing starts no more.
    fn close(&mut self, frame: u64) -> bool {
        !self.start_of(frame)
    }
}

fn this_thread() -> u32 {
    // SAFETY: takes nothing.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// The render thread ends a frame only when the submit thread has made the
/// present before last (one present is in flight), so more posted frames
/// than this are of items that did not come to the origin event.
const POSTED: usize = 4;

fn submitting() -> std::sync::MutexGuard<'static, Submitting> {
    static SUBMITTING: OnceLock<Mutex<Submitting>> = OnceLock::new();
    SUBMITTING.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Since the last line: sleeps, their microseconds and the longest; presents
/// that carried a tick's number and those that carried their own; built
/// frames the render thread did not begin and posted ones the submit thread
/// did not; calls NVAPI refused.
static SLEEPS: AtomicU64 = AtomicU64::new(0);
static SLEPT_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);
static OF_A_TICK: AtomicU64 = AtomicU64::new(0);
static OF_THEIR_OWN: AtomicU64 = AtomicU64::new(0);
static NOT_BEGUN: AtomicU64 = AtomicU64::new(0);
static NOT_RUN: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

fn mark(api: &Api, frame: u64, kind: Kind) {
    if api.streamline {
        if crate::slfg::pcl_marker(frame, kind as u32) != 0 {
            REFUSED.fetch_add(1, Relaxed);
        }
        return;
    }
    leonida_core::pcl::mark(kind as u32, frame);
    #[cfg(test)]
    testing::marked(frame, kind);
    if api.marks_only {
        return;
    }
    let mut marker = Marker { version: version::<Marker>(), frame, kind: kind as u32, reserved0: 0, reserved: [0; 56] };
    // SAFETY: the host device and a structure of the version it names.
    if unsafe { (api.marker)(api.device as *mut c_void, &mut marker) } != 0 {
        REFUSED.fetch_add(1, Relaxed);
    }
}

/// `LEONIDA_SL_REFLEX_SLEEP`: when the pre-tick sleep goes through
/// Streamline (`slReflexSleep`). The mode and every marker are given in
/// all three cases; only the sleep itself is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlSleep {
    /// Every tick (unset, `1`): as before.
    Always,
    /// `auto`: not while DLSS frame generation runs through an unlocker
    /// (an external MFG Unlocker, or an RTX 20/30, which has DLSS frame
    /// generation only through one), unless Reflex limits the frame rate
    /// for the shown-frame cap. Native DLSS-G on RTX 40/50 keeps it.
    Auto,
    /// `0`: never.
    Off,
}

fn parse_sl_sleep(value: Option<&str>) -> SlSleep {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("auto") => SlSleep::Auto,
        Some("0" | "off" | "false" | "no") => SlSleep::Off,
        _ => SlSleep::Always,
    }
}

const fn sl_sleeps(policy: SlSleep, dlss_fg: bool, unlocked: bool, frame_limit: bool) -> bool {
    match policy {
        SlSleep::Always => true,
        SlSleep::Auto => !(dlss_fg && unlocked) || frame_limit,
        SlSleep::Off => false,
    }
}

fn sl_sleep_now() -> bool {
    static POLICY: OnceLock<SlSleep> = OnceLock::new();
    let policy = *POLICY.get_or_init(|| {
        let policy = parse_sl_sleep(std::env::var("LEONIDA_SL_REFLEX_SLEEP").ok().as_deref());
        tracing::info!(?policy, "Reflex: the sleep through Streamline (LEONIDA_SL_REFLEX_SLEEP)");
        policy
    });
    if policy != SlSleep::Auto {
        return policy == SlSleep::Always;
    }
    let dlss_fg = crate::dlssfg::running() == Some(crate::dlssfg::Generator::Dlss);
    let unlocked = crate::mfg::external_loaded() || crate::mfg::arch() == crate::mfg::Arch::AmpereTuring;
    sl_sleeps(policy, dlss_fg, unlocked, crate::slfg::frame_limit_us() != 0)
}

/// The calls while the mode is on, without giving the driver a change of
/// what is asked for (the queue calls' path: [`queue_turn`]).
/// With the mode off, a listener's ([`MARKS_ONLY`]).
fn active_api() -> Option<&'static Api> {
    #[cfg(test)]
    if testing::listens() {
        return Some(&MARKS_ONLY);
    }
    if ACTIVE.load(Relaxed) { API.get()?.as_ref().ok() } else { leonida_core::pcl::listened().then_some(&MARKS_ONLY) }
}

fn parse_sleep_enabled(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Whether [`tick_begin`] invokes the driver's pre-tick sleep (`LEONIDA_REFLEX_SLEEP`,
/// default `1`). Setting `LEONIDA_REFLEX_SLEEP=0` keeps Reflex initialized and all
/// Streamline PCL frame markers active (required by DLSS Frame Generation) while
/// allowing one queued frame ahead so copy-queue work can overlap with graphics
/// work instead of waiting behind the pre-tick sleep.
fn sleep_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_sleep_enabled(std::env::var("LEONIDA_REFLEX_SLEEP").ok().as_deref());
        if !on {
            tracing::info!(
                "Reflex: pre-tick CPU sleep disabled (LEONIDA_REFLEX_SLEEP=0); Streamline Reflex & PCL markers remain active for frame generation"
            );
        }
        on
    })
}

/// The title's update thread is about to run a game tick: the driver's
/// sleep, then the simulation of a new frame begins. The tick's number is
/// drawn behind the sleep, next to its first marker, except through
/// Streamline (and with the legacy placement), whose sleep takes it.
pub fn tick_begin() {
    follow_cap();
    let Some(api) = api() else { return };
    let mut frame = if every_frame(placement(), api.streamline) { number() } else { 0 };
    if crate::reflex_cpu::whole() && crate::reflex_cpu::skips_sleep() && crate::reflex_cpu::needs_sleep() {
        // Frame generation was asked for since the last present.
        pause_driver(api, false, crate::reflex_cpu::generation());
    }
    if api.marks_only {
        // Nobody to sleep in.
    } else if sleep_enabled() && crate::reflex_cpu::skips_sleep() {
        // The CPU limits the frame rate: the mode is paused, no sleep.
        crate::reflex_cpu::skipped();
    } else if sleep_enabled() {
        let _zone = leonida_tracy::zone!("Reflex: the driver's sleep before the game tick");
        let before = Instant::now();
        let refused = if api.streamline && !sl_sleep_now() {
            false
        } else if api.streamline {
            crate::slfg::reflex_sleep(frame) != 0
        } else {
            // SAFETY: the host device.
            unsafe { (api.sleep)(api.device as *mut c_void) != 0 }
        };
        if refused {
            REFUSED.fetch_add(1, Relaxed);
        }
        let us = before.elapsed().as_micros() as u64;
        slept(us);
        if !api.streamline {
            crate::reflex_cpu::slept(us);
        }
    }
    if frame == 0 {
        frame = number();
    }
    TICK.store(frame, Relaxed);
    mark(api, frame, Kind::SimulationStart);
    if leonida_core::pcl::first_since() {
        mark(api, frame, Kind::PcLatencyPing);
    }
}

/// Counts a sleep before a game tick of `us` microseconds, for [`line`].
fn slept(us: u64) {
    SLEEPS.fetch_add(1, Relaxed);
    SLEPT_US.fetch_add(us, Relaxed);
    LONGEST_US.fetch_max(us, Relaxed);
}

/// The game tick [`tick_begin`] opened has returned.
pub fn tick_end() {
    let frame = TICK.swap(0, Relaxed);
    if frame != 0
        && !ends_at_flip(placement(), FLIPPED.load(Relaxed) == frame)
        && let Some(api) = api()
    {
        mark(api, frame, Kind::SimulationEnd);
    }
}

/// Whether a tick's simulation ends at its heap flip, not at its return:
/// where it `flipped` them, with [`Placement::Origin`].
fn ends_at_flip(placement: Placement, flipped: bool) -> bool {
    placement == Placement::Origin && flipped
}

/// The update thread flips the frame heaps: the tick it is in has a frame
/// for the render thread. Outside a tick (the title's start and end) and at
/// a tick's second flip, nothing.
pub fn frame_built() {
    crate::betweenruns::flipped();
    let frame = TICK.load(Relaxed);
    if frame == 0 || FLIPPED.swap(frame, Relaxed) == frame {
        return;
    }
    if ends_at_flip(placement(), true)
        && let Some(api) = active_api()
    {
        mark(api, frame, Kind::SimulationEnd);
    }
    if BUILT.swap(frame, Relaxed) != 0 {
        NOT_BEGUN.fetch_add(1, Relaxed);
    }
}

/// The render thread posts a frame's token item, with the token the frame's
/// record has: 0 for a new frame, whose item the submit thread runs as the
/// origin event. A record that has its token is shown again with no origin
/// event; its present takes a number of its own, or none ([`own_frame`]).
pub fn frame_posted(token: u64) {
    crate::betweenruns::posted();
    let built = BUILT.swap(0, Relaxed);
    if token != 0 {
        NOT_BEGUN.fetch_add(u64::from(built != 0), Relaxed);
        return;
    }
    if !marks() {
        return;
    }
    // (A frame without a number joins the queue too: it has an item.)
    let frame = if built != 0 { (built, true) } else { own_frame(placement(), through_streamline()) };
    let mut submitting = submitting();
    submitting.posted.push_back(frame);
    while submitting.posted.len() > POSTED {
        submitting.posted.pop_front();
        NOT_RUN.fetch_add(1, Relaxed);
    }
}

/// The title's submit thread begins a frame at the origin event: the oldest
/// posted one, or with none posted one of its own. Its submission starts
/// with its first work sent to the card ([`StartPending`], [`queue_turn`]),
/// behind the waits for the card ahead of it: a wait inside the submission
/// is counted as the application's submitting time, by which the driver
/// doses its sleep. (Legacy and origin placement: here.)
pub(crate) fn submit_begin() {
    let Some(api) = api() else { return };
    let placement = placement();
    let frame = submitting().begin(placement, || own_frame(placement, api.streamline)).0;
    if placement != Placement::Work && frame != 0 {
        mark(api, frame, Kind::SubmitStart);
    }
}

thread_local! {
    /// Submissions of this thread whose first queue call starts the frame
    /// the submit thread is in ([`StartPending`]); plain data.
    static PENDING: Cell<u32> = const { Cell::new(0) };
    /// The frame this thread presents ([`present_begin`] to [`present_end`]),
    /// 0 for none, and the steps of it marked so far; plain data.
    static SHOWING: Cell<(u64, Steps)> = const { Cell::new((0, Steps::new())) };
}

/// While it lives, the next queue call of this thread ([`queue_turn`], made
/// once the queue's turn is ours) starts the submission of the frame not
/// started yet: taken by a submission behind its waits for the flights
/// ahead of it.
pub(crate) struct StartPending(());

impl StartPending {
    /// A submission (`Host::submit`, the present's copy).
    pub(crate) fn enter() -> Self {
        PENDING.with(|p| p.set(p.get() + 1));
        StartPending(())
    }

    /// A list of frame generation's (`Host::run_own`): only on the thread
    /// that presents a frame, not the pacer's, whose pictures are of
    /// frames gone by.
    pub(crate) fn own() -> Option<Self> {
        (SHOWING.with(Cell::get).0 != 0).then(Self::enter)
    }
}

impl Drop for StartPending {
    fn drop(&mut self) {
        PENDING.with(|p| p.set(p.get().saturating_sub(1)));
    }
}

/// A host queue call is about to be made, its turn taken: with a
/// [`StartPending`] of this thread, the frame not started yet starts.
#[inline]
pub(crate) fn queue_turn() {
    if PENDING.with(|p| p.replace(0)) != 0 {
        submit_started();
    }
}

#[cold]
fn submit_started() {
    if placement() != Placement::Work {
        return;
    }
    let Some(api) = active_api() else { return };
    // (The marker under the frames' lock: no end of the frame overtakes it.)
    let mut frames = submitting();
    let frame = frames.start();
    if frame != 0 {
        mark(api, frame, Kind::SubmitStart);
    }
}

/// The steps of the frame a thread presents that are marked.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Steps {
    ended: bool,
    presented: bool,
}

impl Steps {
    const fn new() -> Self {
        Self { ended: false, presented: false }
    }

    /// Whether the submission's end is to be marked now (the first time).
    fn end(&mut self) -> bool {
        !std::mem::replace(&mut self.ended, true)
    }

    /// A swap chain call: None if one was bracketed already (a later
    /// picture of frame generation's), else whether the submission's end
    /// goes before its present's start.
    fn present(&mut self) -> Option<bool> {
        if std::mem::replace(&mut self.presented, true) { None } else { Some(self.end()) }
    }

    /// At the title's present's return, the markers still owed by a frame
    /// whose swap chain call was not seen (frame generation's own presents
    /// it elsewhere) and whose submission `started`. A frame that sent
    /// nothing, or failed before its picture, goes without.
    fn owed(self, started: bool) -> &'static [Kind] {
        match (self.presented, started, self.ended) {
            (true, _, _) | (_, false, _) => &[],
            (false, true, true) => &[Kind::PresentStart, Kind::PresentEnd],
            (false, true, false) => &[Kind::SubmitEnd, Kind::PresentStart, Kind::PresentEnd],
        }
    }
}

/// The submission of `frame` ends: started first if nothing else started it.
fn end_submission(api: &Api, frame: u64) {
    let mut frames = submitting();
    if frames.start_of(frame) {
        mark(api, frame, Kind::SubmitStart);
    }
    mark(api, frame, Kind::SubmitEnd);
}

/// Ends the frame's submission before the first blocking wait for its flip:
/// what the pacer adds there is not the title's submitting time, by which the
/// driver doses its sleep. The picture's copy after the wait then goes without
/// a marker. Only with `LEONIDA_FRAME_PACER=steady` (`crate::frame`).
pub(crate) fn submit_end_before_pace() {
    let Some(api) = api() else { return };
    let mut frames = submitting();
    let frame = frames.end_before_wait();
    if frame == 0 {
        return;
    }
    if frames.start_of(frame) {
        mark(api, frame, Kind::SubmitStart);
    }
    mark(api, frame, Kind::SubmitEnd);
}

/// The title presents: the frame its present carries, for
/// [`present_end`]; 0 without the mode, or for a frame without markers.
pub(crate) fn present_begin() -> u64 {
    let Some(api) = api() else { return 0 };
    let placement = placement();
    let (frame, ticked, ended) = {
        let mut frames = submitting();
        let (frame, ticked) = frames.current.take().unwrap_or_else(|| own_frame(placement, api.streamline));
        (frame, ticked, frames.had_ended(frame))
    };
    if frame == 0 {
        return 0;
    }
    if ticked { &OF_A_TICK } else { &OF_THEIR_OWN }.fetch_add(1, Relaxed);
    if placement != Placement::Work && !ended {
        mark(api, frame, Kind::SubmitEnd);
    }
    if placement == Placement::Legacy {
        mark(api, frame, Kind::PresentStart);
    } else {
        let ended = ended || placement == Placement::Origin;
        SHOWING.with(|s| s.set((frame, Steps { ended, presented: false })));
    }
    PRESENTING.store(frame, Relaxed);
    frame
}

/// The final list of the frame this thread presents has been sent and
/// signalled (the present's copy): its submission ends.
pub(crate) fn submitted() {
    let (frame, mut steps) = SHOWING.with(Cell::get);
    if frame == 0 || !steps.end() {
        return;
    }
    SHOWING.with(|s| s.set((frame, steps)));
    if let Some(api) = active_api() {
        end_submission(api, frame);
    }
}

/// Runs `call`, a swap chain's present: the first of the frame this thread
/// presents goes between its present's markers, behind its submission's
/// end. Others (no frame, a later picture) go unmarked.
pub(crate) fn around_present<R>(call: impl FnOnce() -> R) -> R {
    let (frame, mut steps) = SHOWING.with(Cell::get);
    let Some(end_first) = (frame != 0).then(|| steps.present()).flatten() else { return call() };
    SHOWING.with(|s| s.set((frame, steps)));
    let Some(api) = active_api() else { return call() };
    if end_first {
        end_submission(api, frame);
    }
    mark(api, frame, Kind::PresentStart);
    let cpu_bound = !api.streamline && !api.marks_only && crate::reflex_cpu::enabled();
    let before = cpu_bound.then(Instant::now);
    let result = call();
    mark(api, frame, Kind::PresentEnd);
    if let Some(before) = before {
        cpu_bound_frame(api, frame, before.elapsed().as_micros() as u64);
    }
    if let Some(latency) = api.latency.filter(|_| reports()) {
        report(api, latency, frame);
    }
    result
}

/// The log's line of how old frames are, every ten seconds.
fn report(api: &Api, latency: crate::reflex_cpu::GetLatency, frame: u64) {
    static WATCH: Mutex<leonida_core::latency::Watch> = Mutex::new(leonida_core::latency::Watch::new());
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let line = watch.presented(frame, Instant::now(), |all| {
        // SAFETY: the host device, and the driver's structure in its version
        // (both descriptions of it here have its size).
        unsafe { latency(api.device as *mut c_void, std::ptr::from_mut(all).cast()) }
    });
    if let Some(line) = line {
        tracing::info!("Reflex: {line}");
    }
}

/// The number of the frame being presented (0: none, Reflex inactive), for
/// Streamline's tags of it (`crate::slfg`).
static PRESENTING: AtomicU64 = AtomicU64::new(0);

pub(crate) fn presenting() -> u64 {
    if ACTIVE.load(Relaxed) { PRESENTING.load(Relaxed) } else { 0 }
}

/// The present [`present_begin`] opened has been made: no present carries
/// its number any more (as skuza-oss/vodka's `reflex::present_end`,
/// GPL-3.0-or-later).
pub(crate) fn present_end(frame: u64) {
    PRESENTING.store(0, Relaxed);
    if frame == 0 {
        return;
    }
    let (shown, steps) = SHOWING.with(|s| s.replace((0, Steps::new())));
    let Some(api) = api() else {
        // (Off meanwhile: a frame that sent nothing starts no more.)
        submitting().close(frame);
        return;
    };
    if placement() == Placement::Legacy {
        mark(api, frame, Kind::PresentEnd);
        return;
    }
    if shown != frame {
        return;
    }
    let mut frames = submitting();
    let started = frames.close(frame);
    for &kind in steps.owed(started) {
        mark(api, frame, kind);
    }
}

/// The log's lines of what was counted since the last, while the mode is
/// on, right after the frame line (`crate::host`'s meter): the sleeps for a
/// release build too, indented as that line's continuation, where there
/// were any (none with `LEONIDA_REFLEX_SLEEP=0` or without a game tick).
pub(crate) fn line() {
    // Taken while the mode is off too: sleeps from before it went off are
    // not of the time since the last line once it is on again.
    let sleeps = SLEEPS.swap(0, Relaxed);
    let slept = SLEPT_US.swap(0, Relaxed);
    let longest = LONGEST_US.swap(0, Relaxed);
    if !ACTIVE.load(Relaxed) {
        return;
    }
    if sleeps != 0 {
        tracing::info!(
            "  Reflex: {} sleeps before a game tick since the last line, {:.1} ms on average, the longest {:.1} ms",
            sleeps,
            slept as f64 / 1e3 / sleeps as f64,
            longest as f64 / 1e3,
        );
    }
    tracing::debug!(
        "Reflex since the last line: {} sleeps before a game tick, {:.1} ms on average, the longest {:.1} ms; presents with a tick's frame number {} and with one of their own {}; built frames the render thread did not begin {} and posted ones the submit thread did not {}; calls refused {}",
        sleeps,
        slept as f64 / 1e3 / sleeps.max(1) as f64,
        longest as f64 / 1e3,
        OF_A_TICK.swap(0, Relaxed),
        OF_THEIR_OWN.swap(0, Relaxed),
        NOT_BEGUN.swap(0, Relaxed),
        NOT_RUN.swap(0, Relaxed),
        REFUSED.swap(0, Relaxed),
    );
}

/// For tests of [`line`] through the frame meter (`crate::host`'s
/// `meter_tests`, under their lock: the mode and the counts are
/// process-wide).
#[cfg(test)]
pub(crate) mod testing {
    use super::{ACTIVE, LONGEST_US, Relaxed, SLEEPS, SLEPT_US};

    thread_local! {
        /// What this thread marked, while it is one with a listener.
        static HEARD: std::cell::RefCell<Option<Vec<(u64, u32)>>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn listens() -> bool {
        HEARD.with_borrow(Option::is_some)
    }

    pub(super) fn marked(frame: u64, kind: super::Kind) {
        HEARD.with_borrow_mut(|heard| heard.iter_mut().for_each(|h| h.push((frame, kind as u32))));
    }

    /// The marks this thread makes in `frames`, as a listener gets them while
    /// the mode is off.
    pub(super) fn heard(frames: impl FnOnce()) -> Vec<(u64, u32)> {
        HEARD.set(Some(Vec::new()));
        frames();
        HEARD.take().unwrap_or_default()
    }

    /// The mode on, as if the driver had taken it, until dropped; then off
    /// with no sleeps counted.
    pub(crate) struct On;

    impl On {
        pub(crate) fn new() -> Self {
            ACTIVE.store(true, Relaxed);
            On
        }
    }

    impl Drop for On {
        fn drop(&mut self) {
            ACTIVE.store(false, Relaxed);
            for count in [&SLEEPS, &SLEPT_US, &LONGEST_US] {
                count.store(0, Relaxed);
            }
        }
    }

    /// A sleep before a game tick of `us` microseconds, counted as
    /// `tick_begin` counts the driver's.
    pub(crate) fn slept(us: u64) {
        super::slept(us);
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Mode, Placement, Steps, Submitting, ends_at_flip, every_frame, parse_placement, parse_sleep_enabled, paused_for_xefg};
    use super::{Api, SleepMode, SlSleep, parse_sl_sleep, sl_sleeps, tell, told};

    #[test]
    fn the_streamline_sleep_policy_defaults_to_every_tick() {
        assert_eq!(parse_sl_sleep(None), SlSleep::Always);
        assert_eq!(parse_sl_sleep(Some("1")), SlSleep::Always);
        assert_eq!(parse_sl_sleep(Some("bogus")), SlSleep::Always);
        assert_eq!(parse_sl_sleep(Some(" AUTO ")), SlSleep::Auto);
        for off in ["0", "off", "false", "no"] {
            assert_eq!(parse_sl_sleep(Some(off)), SlSleep::Off, "{off}");
        }
    }

    /// `auto` leaves the sleep out only while unlocked DLSS-G runs with no
    /// frame limit of Reflex's; the other two ignore the state.
    #[test]
    fn auto_skips_the_sleep_only_under_unlocked_dlss_fg() {
        for dlss_fg in [false, true] {
            for unlocked in [false, true] {
                for limit in [false, true] {
                    assert!(sl_sleeps(SlSleep::Always, dlss_fg, unlocked, limit));
                    assert!(!sl_sleeps(SlSleep::Off, dlss_fg, unlocked, limit));
                    let skip = dlss_fg && unlocked && !limit;
                    assert_eq!(sl_sleeps(SlSleep::Auto, dlss_fg, unlocked, limit), !skip);
                }
            }
        }
    }

    /// A lift adds the highest clock to the mode the player has, also while
    /// the mode is paused for the processor's sake, and takes nothing from
    /// it; with the mode off it asks for nothing.
    #[test]
    fn a_lift_adds_the_highest_clock_to_whatever_mode_is_on() {
        let [off, on, boost] = [Mode::Off, Mode::On, Mode::Boost].map(|m| m as u8);
        for lifted in [false, true] {
            assert_eq!(told(off, false, lifted), (false, false));
            assert_eq!(told(on, false, lifted), (true, lifted));
            assert_eq!(told(boost, false, lifted), (true, true));
            assert_eq!(told(on, true, lifted), (false, lifted));
            assert_eq!(told(boost, true, lifted), (false, lifted));
        }
    }

    #[test]
    fn the_driver_is_told_both_apart() {
        static SEEN: std::sync::Mutex<Vec<(u8, u8)>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn mode(_: *mut std::ffi::c_void, mode: *mut SleepMode) -> i32 {
            // SAFETY: the structure `tell` made.
            let mode = unsafe { &*mode };
            SEEN.lock().unwrap().push((mode.low_latency, mode.boost));
            // (With the mode on it is the cap's, which another test's frames may have set.)
            assert!(mode.low_latency != 0 || mode.minimum_interval_us == 0);
            assert_eq!(mode.use_markers, 1);
            0
        }
        unsafe extern "C" fn sleep(_: *mut std::ffi::c_void) -> i32 {
            0
        }
        unsafe extern "C" fn marker(_: *mut std::ffi::c_void, _: *mut super::Marker) -> i32 {
            0
        }
        let api = Api { marks_only: false, streamline: false, device: 0, set_sleep_mode: mode, sleep, marker, latency: None };
        for (low_latency, boost) in [(true, false), (true, true), (false, true), (false, false)] {
            assert_eq!(tell(&api, (low_latency, boost)), 0);
        }
        assert_eq!(*SEEN.lock().unwrap(), [(1, 0), (1, 1), (0, 1), (0, 0)]);
    }

    #[test]
    fn a_mode_the_driver_refuses_for_what_overlaps_within_a_frame_is_given_without_it() {
        static SEEN: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn takes_neither(_: *mut std::ffi::c_void, mode: *mut SleepMode) -> i32 {
            // SAFETY: the structure below.
            SEEN.lock().unwrap().push(unsafe { &*mode }.use_min_queue_time);
            -5
        }
        assert_eq!(std::mem::offset_of!(SleepMode, use_min_queue_time), 13);
        let mode = |low_latency| SleepMode {
            version: super::version::<SleepMode>(),
            low_latency,
            boost: 0,
            minimum_interval_us: 0,
            use_markers: 1,
            use_min_queue_time: 0,
            reserved: [0; 30],
        };
        assert_eq!([1, 0].map(|on| super::set_mode(takes_neither, 0, &mut mode(on))), [-5, -5]);
        assert_eq!(*SEEN.lock().unwrap(), [1, 0, 0]);
        assert!(!super::WITHIN_REFUSED.load(std::sync::atomic::Ordering::Relaxed), "refused either way: that says nothing of it");
    }

    /// Two frames on their way at once, as the title's threads have them: each
    /// has its own number from its tick to its present, its marks come in the
    /// order of the driver's numbers, and only the first tick behind a ping has
    /// the ping.
    #[test]
    fn a_listeners_marks_follow_each_frame_from_its_tick_to_its_present() {
        use super::{around_present, frame_built, frame_posted, present_begin, present_end, submit_begin, submitted, testing, tick_begin, tick_end};
        use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
        let tick = || {
            tick_begin();
            frame_built();
            tick_end();
            frame_posted(0);
        };
        let shows = || {
            submit_begin();
            let frame = present_begin();
            submitted();
            around_present(|| ());
            around_present(|| ()); // a generated picture
            present_end(frame);
        };
        leonida_core::pcl::begin(false, || 0);
        // SAFETY: a terminated name; the one name gives the one number.
        let ping = unsafe { RegisterWindowMessageW(windows::core::w!("PC_Latency_Stats_Ping")) };
        let heard = testing::heard(|| {
            tick();
            assert!(leonida_core::pcl::arrived(ping));
            tick();
            shows();
            tick();
            shows();
            shows();
        });
        let numbers: Vec<u64> = heard.iter().filter(|m| m.1 == 0).map(|m| m.0).collect();
        assert_eq!(numbers.len(), 3);
        assert!(numbers.is_sorted_by(|a, b| a < b), "{numbers:?}");
        let of = |n: u64| heard.iter().filter(|m| m.0 == n).map(|m| m.1).collect::<Vec<_>>();
        assert_eq!(numbers.iter().map(|&n| of(n)).collect::<Vec<_>>(), [vec![0, 1, 2, 3, 4, 5], vec![0, 8, 1, 2, 3, 4, 5], vec![0, 1, 2, 3, 4, 5]]);
        let shown: Vec<u64> = heard.iter().filter(|m| m.1 == 4).map(|m| m.0).collect();
        assert_eq!(shown, numbers, "presented in the ticks' order");
        assert_eq!(heard.len(), 19, "nothing else is marked: {heard:?}");
    }

    #[test]
    fn the_drivers_limit_is_the_caps_and_never_shorter() {
        use std::time::Duration;
        let us = Duration::from_micros;
        assert_eq!(super::limit_us(Duration::from_secs(1) / 60, false), 16_667);
        assert_eq!(super::limit_us(us(25_000), false), 25_000);
        assert_eq!(super::limit_us(us(16_667), true), 0, "the driver counts generated pictures too");
        assert_eq!(super::limit_us(us(200_000), false), 0, "a game that rests");
    }

    #[test]
    fn a_cap_holds_only_the_frames_that_reach_it() {
        for paused in [false, true] {
            assert!(super::at_cap(16_667, 16_700, paused) && super::at_cap(16_667, 15_000, paused));
            assert!(!super::at_cap(16_667, 20_000, paused), "the processor holds them, and the driver may rest");
            assert!(!super::at_cap(0, 0, paused) && !super::at_cap(0, 16_667, paused));
        }
        // 18.0 ms a frame with the driver's sleep and 17.5 without: no to and fro.
        assert!(super::at_cap(16_667, 18_000, false) && !super::at_cap(16_667, 17_500, true));
        let slowed = (0..40).fold(16_667, |mean, _| super::mean_of(mean, 25_000));
        assert!((23_500..=25_000).contains(&slowed), "{slowed}");
        assert_eq!((super::mean_of(0, 8_000), super::mean_of(0, u64::MAX)), (8_000, 100_000));
    }

    #[test]
    fn reflex_markers_default_to_work_and_legacy_is_read() {
        assert_eq!(parse_placement(None, false), Placement::Work);
        assert_eq!(parse_placement(Some(""), false), Placement::Work);
        assert_eq!(parse_placement(Some("1"), false), Placement::Work);
        for steady in [false, true] {
            assert_eq!(parse_placement(Some("legacy"), steady), Placement::Legacy);
            assert_eq!(parse_placement(Some(" LEGACY "), steady), Placement::Legacy);
            assert_eq!(parse_placement(Some("origin"), steady), Placement::Origin);
            assert_eq!(parse_placement(Some("Work"), steady), Placement::Work);
        }
        // With the steady frame pacer, unless the variable names another.
        assert_eq!(parse_placement(None, true), Placement::Origin);
        assert_eq!(parse_placement(Some(""), true), Placement::Origin);
    }

    /// Only ticks draw numbers, behind the sleep, except through Streamline
    /// (its sleep takes the number, its generation needs one on every
    /// present) and with the legacy placement.
    #[test]
    fn reflex_only_ticks_number_frames_without_streamline() {
        assert!(!every_frame(Placement::Work, false));
        assert!(every_frame(Placement::Work, true));
        assert!(every_frame(Placement::Legacy, false));
        assert!(every_frame(Placement::Legacy, true));
        assert!(every_frame(Placement::Origin, false));
        assert!(every_frame(Placement::Origin, true));
        // Only there does a tick's simulation end at its heap flip.
        assert!(ends_at_flip(Placement::Origin, true));
        assert!(!ends_at_flip(Placement::Origin, false), "a tick that built no frame");
        assert!(!ends_at_flip(Placement::Work, true) && !ends_at_flip(Placement::Legacy, true));
    }

    /// A frame's submission starts once: at the first queue call behind its
    /// waits, else right before its end; a frame without a number never.
    #[test]
    fn reflex_submission_starts_at_first_work_once() {
        let mut frames = Submitting::default();
        frames.posted.extend([(7, true), (0, false)]);
        assert_eq!(frames.begin(Placement::Work, || unreachable!()), (7, true));
        assert_eq!(frames.unstarted, 7, "not started at the origin event");
        assert_eq!(frames.start(), 7, "first queue call");
        assert_eq!(frames.start(), 0, "later queue calls");
        assert!(!frames.start_of(7), "already started before its end");
        assert!(frames.close(7));
        // A loading frame: number 0, nothing to start.
        assert_eq!(frames.begin(Placement::Work, || unreachable!()), (0, false));
        assert_eq!(frames.start(), 0);
        // Only the present's copy: started right before the end.
        assert_eq!(frames.begin(Placement::Work, || (9, false)), (9, false));
        assert!(frames.start_of(9));
        assert!(!frames.start_of(9));
        // A frame that sent nothing: its stale start is dropped at close.
        assert_eq!(frames.begin(Placement::Work, || (10, false)), (10, false));
        assert!(!frames.close(10));
        assert_eq!(frames.start(), 0);
        // Legacy: marked at the origin event, nothing left pending.
        assert_eq!(frames.begin(Placement::Legacy, || (11, false)), (11, false));
        assert_eq!(frames.start(), 0);
        assert_eq!(frames.begin(Placement::Origin, || (12, false)), (12, false));
        assert_eq!(frames.start(), 0);
        assert!(frames.close(12), "started where it began");
    }

    /// Before the wait for the flip the submission ends once, on the thread
    /// that began the frame; the present then does not end it again.
    #[test]
    fn reflex_a_submission_ended_before_the_flip_wait_is_not_ended_again() {
        let mut frames = Submitting::default();
        assert_eq!(frames.end_before_wait(), 0, "no frame begun");
        frames.begin(Placement::Work, || (7, true));
        assert_eq!(frames.end_before_wait(), 7);
        assert!(frames.start_of(7), "it had sent nothing: started right before its end");
        assert_eq!(frames.end_before_wait(), 0, "a second wait before the present");
        assert_eq!(frames.current.take(), Some((7, true)));
        assert!(frames.had_ended(7));
        assert!(!frames.had_ended(7));
        // The copy after the wait marks nothing; the present only itself.
        let mut steps = Steps { ended: true, presented: false };
        assert!(!steps.end());
        assert_eq!(steps.owed(true), &[Kind::PresentStart, Kind::PresentEnd]);
        assert_eq!(steps.present(), Some(false));
        // A frame that did not wait, and one without markers.
        frames.begin(Placement::Work, || (8, true));
        assert!(!frames.had_ended(8));
        frames.begin(Placement::Work, || (0, false));
        assert_eq!(frames.end_before_wait(), 0);
        assert!(!frames.had_ended(0));
        // Another thread's wait for an event ends nothing.
        frames.begin(Placement::Work, || (9, true));
        let frames = std::thread::spawn(move || {
            assert_eq!(frames.end_before_wait(), 0);
            frames
        });
        assert_eq!(frames.join().unwrap().end_before_wait(), 9);
    }

    /// The submission ends once, before the first swap chain call's
    /// markers; a later picture goes unmarked; a frame whose present the
    /// layer did not see owes what it has not marked, if it started.
    #[test]
    fn reflex_submit_end_precedes_one_bracketed_present() {
        let mut steps = Steps::new();
        assert!(steps.end(), "after the copy's signal");
        assert!(!steps.end());
        assert_eq!(steps.present(), Some(false), "end already marked");
        assert_eq!(steps.present(), None, "a later picture");
        assert_eq!(steps.owed(true), &[] as &[Kind]);

        let mut steps = Steps::new();
        assert_eq!(steps.present(), Some(true), "no copy: end right before the present");
        assert!(!steps.end());

        let mut steps = Steps::new();
        assert_eq!(steps.owed(false), &[] as &[Kind], "sent nothing");
        assert_eq!(steps.owed(true), &[Kind::SubmitEnd, Kind::PresentStart, Kind::PresentEnd]);
        steps.end();
        assert_eq!(steps.owed(true), &[Kind::PresentStart, Kind::PresentEnd]);
    }

    /// Two latency sleepers fight: NVIDIA Reflex pauses while Intel's XeSS
    /// frame generation presents (with its XeLL), unless both are asked for.
    #[test]
    fn reflex_pauses_only_while_xefg_presents() {
        for mode in [Mode::On, Mode::Boost] {
            assert!(paused_for_xefg(mode as u8, true, false));
            assert!(!paused_for_xefg(mode as u8, true, true));
            assert!(!paused_for_xefg(mode as u8, false, false));
        }
        // Off stays off, nothing to pause.
        assert!(!paused_for_xefg(Mode::Off as u8, true, false));
    }

    #[test]
    fn reflex_sleep_defaults_on_and_honors_disable_values() {
        assert!(parse_sleep_enabled(None));
        assert!(parse_sleep_enabled(Some("")));
        assert!(parse_sleep_enabled(Some("1")));
        assert!(parse_sleep_enabled(Some("true")));
        assert!(!parse_sleep_enabled(Some("0")));
        assert!(!parse_sleep_enabled(Some("off")));
        assert!(!parse_sleep_enabled(Some("FALSE")));
        assert!(!parse_sleep_enabled(Some(" no ")));
    }
}
