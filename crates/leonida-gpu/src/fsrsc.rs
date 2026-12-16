//! FSR frame generation shown by AMD's own swap chain: FidelityFX's frame interpolation swap chain
//! (`dx12/ffx_api_framegeneration_dx12.h`, `frame-interpolation-swap-chain.md`) in place of ours, which presents from
//! a queue and threads of its own and paces the generated frames and the title's itself. Off unless
//! `LEONIDA_FSR_FG_SWAPCHAIN=1`, and then only where FSR is what generates as the first swap chain is made
//! ([`choice`]); whether the run has it is fixed there. It is made again with the window if that changes, and is there
//! only while it generates (below).
//!
//! Why: [`crate::dlssfg`]'s pacer presents on the graphics queue, so where the card is the limit the title's own
//! picture waits behind the next frame's rendering, and the pictures come in pairs.
//!
//! The runtime is the one [`crate::ffx`] loads and the generation context is [`crate::fsrfg`]'s. Each of the title's
//! frames, on the list that fills the back buffer ([`frame`]): the configuration (frame number, the picture without
//! the interface, the part of the back buffer the picture has), then the preparation from the copies the upscaler's
//! dispatch gives frame generation ([`crate::dlssfg::take_for_fsrsc`]). AMD's swap chain calls [`generate`] from its
//! `Present`, on the presenting thread, to have the generation recorded into a list of its own. The interface stays in
//! the back buffer: with the picture without it, the runtime keeps it still in the generated frame.
//!
//! What is done here about its behaviour is from AMD's source of it (`FrameInterpolationSwapchainDX12.cpp`, MIT, of the
//! SDK the launcher installs, version 3.1.7). A card may be given a newer one by its driver, whose source is not public.
//!
//! - Turning it on or off waits for every present and starts or ends its threads, so a frame without inputs is not a
//!   reason to: it stays on, is told of the frame, and [`generate`] answers with no frame. (An error there instead
//!   would leave the title's picture shown without a wait for its rendering.)
//! - It calls back through the generation context, so the context outlives its being on ([`turn_off`]).
//! - It reads the picture without the interface in its `Present`, after our list: a frame's is kept until the
//!   generation has run ([`KEPT`]).
//! - `ResizeBuffers` sets its fences back to 0 on the CPU: nothing of the graphics queue may still wait for one of their
//!   values, so the queue is let run empty first ([`crate::host`]).
//! - It always presents with tearing where the system has it ([`Start::tearing_off`]).
//!
//! While it does not generate, a present through it still costs a copy on its queue, a wait of the graphics queue for
//! it and its wait for the frame before: so it is there only while FSR's frames are asked of it. Once given up
//! ([`give_up`]), at the next present, or with frame generation off or another generator of the layer's picked in the
//! menu for [`SETTLED`] presents in a row, the presenter is let go and a plain swap chain made for the window
//! ([`at_boundary`], [`change`]); it is made again the same way once FSR's frames have been asked for as long. Until
//! then its generation is off and [`crate::dlssfg`] presents on it as on ours, as on Streamline's. A change that
//! finds the graphics queue still running is put off, longer each time ([`again_after`]). Where its generation could
//! not be turned off ([`NOT_OFF`]) its swap chain stays while its window does: AMD's shutdown wants the generation off
//! before the swap chain's context is destroyed.

use std::any::Any;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicU32,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_STATE_COPY_DEST, ID3D12CommandQueue, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGISwapChain3, IDXGISwapChain4};
use windows::core::Interface;

use crate::ffx::{self, Header, Library, OK, Resource};
use crate::fsrfg::{self, ForSwapChain, Generate};
use crate::xefg::HudlessSource;

/// `FFX_FRAMEGENERATION_SWAPCHAIN_DX12_VERSION`: the headers these descriptions are from (4.0.0).
const HEADERS_VERSION: u32 = 4 << 22;

/// `ffxCreateContextDescFrameGenerationSwapChainForHwndDX12`.
#[repr(C)]
struct ForHwnd {
    header: Header,
    swap_chain: *mut *mut c_void,
    hwnd: *mut c_void,
    desc: *mut DXGI_SWAP_CHAIN_DESC1,
    fullscreen: *mut c_void,
    factory: *mut c_void,
    queue: *mut c_void,
}

/// `ffxCreateContextDescFrameGenerationSwapChainVersionDX12`.
#[repr(C)]
struct MadeFor {
    header: Header,
    version: u32,
}

// The headers' layouts on x64; a wait for presents is a header alone
// (`ffxDispatchDescFrameGenerationSwapChainWaitForPresentsDX12`).
const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<Header>() == 16);
    assert!(size_of::<ForHwnd>() == 64);
    assert!(offset_of!(ForHwnd, swap_chain) == 16);
    assert!(offset_of!(ForHwnd, hwnd) == 24);
    assert!(offset_of!(ForHwnd, desc) == 32);
    assert!(offset_of!(ForHwnd, fullscreen) == 40);
    assert!(offset_of!(ForHwnd, factory) == 48);
    assert!(offset_of!(ForHwnd, queue) == 56);
    assert!(size_of::<MadeFor>() == 24);
    assert!(offset_of!(MadeFor, version) == 16);
};

/// Generations that fail in a row before AMD's swap chain is given up for the run.
const FAILURES_TO_GIVE_UP: u32 = 8;

/// Presents in a row that should have asked for a generation and did not, before it is given up.
const SILENT_TO_GIVE_UP: u32 = 120;

/// The frames whose textures are kept: the generation of one has run by the end of the next one's present.
const KEPT: usize = 3;

/// Whether a switch's value turns it on.
fn says_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// What decides whether AMD's swap chain is made, as the first swap chain is.
struct Start {
    /// `LEONIDA_FSR_FG_SWAPCHAIN=1`.
    asked: bool,
    wine: bool,
    /// OptiScaler is next to `leonida.exe`: it stands in for swap chains and for this runtime itself.
    optiscaler: bool,
    streamline: bool,
    xefg: bool,
    /// FSR is the generator: named, or the default where DLSS cannot generate.
    fsr: bool,
    /// The frames it is asked to generate to each of the title's, or why it cannot.
    frames: Result<u32, String>,
    /// The system has presents with tearing and ours are made without (`LEONIDA_NO_TEARING`, a swap chain larger
    /// than the monitor): AMD's would tear all the same.
    tearing_off: bool,
    /// The picture lies between black bars in the back buffer ([`barred`]).
    bars: bool,
}

const BARS: &str = "the picture lies between black bars, the window's shape not being the output's";

/// Whether a back buffer of `size` has the picture between black bars in a window of client size `window`. The
/// generation maps the depth and the motion vectors on the picture from its top left corner, and takes none that lies
/// inside a larger one (the runtime's documentation, "Letterboxing or pillarboxing"). (The ghost FSR draws under a
/// moving car is stronger with bars, but is there without them and through leonida's own pacer too: they are not its
/// one cause.)
fn barred(size: [u32; 2], window: Option<[u32; 2]>) -> bool {
    window.is_some_and(|window| crate::planes::aspect_viewport_in(size, window).is_some())
}

/// The rule of it: `Ok`, or why not; none where it is not asked for.
fn choice(s: &Start) -> Result<(), Option<String>> {
    if !s.asked {
        return Err(None);
    }
    let no = |why: &str| Err(Some(why.to_owned()));
    if s.wine {
        return no("not under Wine or Proton");
    }
    if s.optiscaler {
        return no("OptiScaler is next to leonida.exe");
    }
    if s.xefg {
        return no("XeSS frame generation was chosen");
    }
    if s.streamline {
        return no("Streamline has the swap chain");
    }
    if !s.fsr {
        return no("FSR is not the frame generator");
    }
    match &s.frames {
        Err(why) => Err(Some(format!("FSR generates none: {why}"))),
        Ok(0) => no("frame generation is off at the start"),
        Ok(_) if s.tearing_off => {
            no("presents without tearing are needed (LEONIDA_NO_TEARING, or an output larger than the monitor)")
        }
        Ok(_) if s.bars => no(BARS),
        Ok(_) => Ok(()),
    }
}

/// What a generation context is made for; one is made again when a frame does not fit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    /// The back buffer's size and format.
    size: [u32; 2],
    format: i32,
    /// The largest render size it takes.
    render: [u32; 2],
    flags: u32,
}

impl Made {
    /// Whether a context made for `self` takes a frame that wants `want`.
    fn takes(&self, want: &Made) -> bool {
        (self.size, self.format, self.flags) == (want.size, want.format, want.flags)
            && want.render[0] <= self.render[0]
            && want.render[1] <= self.render[1]
    }
}

/// What is done with a frame about to be presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Presented as it is; the generation is off.
    Plain,
    /// The generation goes off first, then as [`Step::Plain`].
    TurnOff,
    /// It stays on and generates nothing for this frame.
    Skip,
    /// A frame is generated; with a context made first (and the one there let go).
    Generate { make: bool },
}

/// The rule of [`Step`]: `wanted` frames are asked of it, `inputs` what this frame wants of a context (none without
/// inputs), `made` what the context there was made for (none: off).
fn step(wanted: bool, inputs: Option<Made>, made: Option<Made>) -> Step {
    match (wanted, inputs, made) {
        (false, _, None) | (true, None, None) => Step::Plain,
        (false, _, Some(_)) => Step::TurnOff,
        (true, None, Some(_)) => Step::Skip,
        (true, Some(want), made) => Step::Generate { make: !made.is_some_and(|m| m.takes(&want)) },
    }
}

/// Where a frame's picture without the interface comes from, by what the present has (`copy`, `copy_fits`, `planes`
/// and `whole` as for [`crate::xefg::hudless_source`]); none where no interface is known to lie in the picture, or
/// `off` (`LEONIDA_FG_HUDLESS=0`). AMD's swap chain reads it in its present, after our list: never the title's own
/// texture, and with `beside` (the generation on the compute queue, beside the next frame's lists) only one of ours.
pub(crate) fn hudless_source(
    copy: bool,
    copy_fits: bool,
    planes: bool,
    whole: bool,
    off: bool,
    beside: bool,
) -> Option<HudlessSource> {
    match (copy, planes) {
        _ if off => None,
        (_, true) => Some(HudlessSource::BackBuffer),
        (true, false) if copy_fits && whole && !beside => Some(HudlessSource::Copy),
        (true, false) => Some(HudlessSource::CopyDrawn),
        (false, false) => None,
    }
}

/// What [`generate`] reads and answers: AMD's swap chain calls it inside our `Present`, which holds no lock of this
/// module's.
struct Call {
    /// The generation context; null: there is none.
    context: AtomicPtr<c_void>,
    /// No frame is generated for this present.
    skip: AtomicBool,
    /// The generation starts anew.
    reset: AtomicBool,
    /// The back buffer is linear scRGB.
    scrgb: AtomicBool,
    generated: AtomicU32,
    refused: AtomicU32,
    /// The runtime's answer to the last one refused.
    code: AtomicU32,
}

static CALL: Call = Call {
    context: AtomicPtr::new(null_mut()),
    skip: AtomicBool::new(true),
    reset: AtomicBool::new(true),
    scrgb: AtomicBool::new(false),
    generated: AtomicU32::new(0),
    refused: AtomicU32::new(0),
    code: AtomicU32::new(0),
};

/// What AMD's swap chain calls in its present (`frameGenerationCallback`).
unsafe extern "C" fn generate(asked: *mut Generate, _: *mut c_void) -> u32 {
    // SAFETY: the runtime's description, ours for the call.
    let Some(asked) = (unsafe { asked.as_mut() }) else { return ffx::PARAMETER };
    answer(&CALL, asked, |context, asked| match ffx::api(Library::Amd) {
        // SAFETY: the context made for this swap chain, used by the presenting thread alone, and its description.
        Some(api) => unsafe { (api.dispatch)(context, &asked.header) },
        None => ffx::ERROR,
    })
}

/// [`generate`], with `dispatch` the runtime's call. The answer is always that it went well: the swap chain then runs
/// its list and signals behind it, which is what makes its present queue wait for the title's rendering. Where there
/// is nothing to show, no frame is said to be generated.
fn answer(call: &Call, asked: &mut Generate, dispatch: impl FnOnce(&mut ffx::Context, &Generate) -> u32) -> u32 {
    let mut context = call.context.load(Acquire);
    if context.is_null() || call.skip.load(Relaxed) {
        asked.count = 0;
        return OK;
    }
    asked.reset |= call.reset.load(Relaxed);
    if call.scrgb.load(Relaxed) {
        (asked.transfer, asked.luminance) = (fsrfg::TRANSFER_SCRGB, fsrfg::SCRGB_LUMINANCE);
    }
    let code = dispatch(&mut context, asked);
    if code == OK {
        call.generated.fetch_add(1, Relaxed);
    } else {
        call.code.store(code, Relaxed);
        call.refused.fetch_add(1, Relaxed);
        asked.count = 0;
    }
    OK
}

/// AMD's swap chain as it runs, used under [`RUNNING`]'s lock by the presenting thread.
struct Running {
    /// The swap chain's context, which holds a reference to the proxy.
    chain: ffx::Context,
    /// The proxy (`IDXGISwapChain4`), as the configuration names it.
    proxy: *mut c_void,
    /// The generation runs on the compute queue, beside the next frame's lists (`LEONIDA_FSR_FG_ASYNC=1`).
    beside: bool,
    context: Option<(fsrfg::Context, Made)>,
    /// The swap chain was told of the context: it may call back through it.
    told: bool,
    /// A generation is expected of this present.
    expected: bool,
    /// Why a call for the frame being presented failed: acted on behind its present ([`after_present`]). Its list may
    /// name the context already, which is let go only once the list has run.
    broken: Option<String>,
    anew: bool,
    failures: u32,
    silent: u32,
    last: Option<Instant>,
    /// Our pictures without the interface, and which was used last.
    hudless: [Option<ID3D12Resource>; 2],
    turn: usize,
    /// What the last frames' generations read ([`KEPT`]).
    kept: VecDeque<Option<ID3D12Resource>>,
    meter: Meter,
}

// SAFETY: used under the lock of [`RUNNING`], one thread at a time.
unsafe impl Send for Running {}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

static PRESENTS: AtomicBool = AtomicBool::new(false);
static WANTS: AtomicBool = AtomicBool::new(false);
static GAVE_UP: AtomicBool = AtomicBool::new(false);
static SHOWN_EACH: AtomicU32 = AtomicU32::new(0);

/// AMD's swap chain presents in this run.
pub(crate) fn presents() -> bool {
    PRESENTS.load(Acquire)
}

/// Its generation was given up for the run: the layer's own generators have the frames, on a plain swap chain from
/// the next present ([`at_boundary`]), or still through AMD's where its generation could not be turned off
/// ([`NOT_OFF`]).
pub(crate) fn gave_up() -> bool {
    GAVE_UP.load(Acquire)
}

/// Frames are asked of it, as of the last present.
#[inline]
pub(crate) fn wants() -> bool {
    WANTS.load(Relaxed)
}

/// The frames shown to each of the title's as it generates now (0: it does not).
pub(crate) fn shown_each() -> u32 {
    SHOWN_EACH.load(Relaxed)
}

/// What a log line every 5 s says of the presents.
struct Meter {
    start: Instant,
    last: Option<Instant>,
    /// When the present under way was called.
    called: Option<Instant>,
    /// The swap chain's own count of presents at the last one.
    count: Option<u32>,
    presents: u32,
    shown: u64,
    generated: u32,
    refused: u32,
    skipped: u32,
    hudless: u32,
    longest_ms: f32,
    in_present_ms: f64,
    in_present_longest_ms: f32,
}

impl Meter {
    fn new() -> Meter {
        Meter {
            start: Instant::now(),
            last: None,
            called: None,
            count: None,
            presents: 0,
            shown: 0,
            generated: 0,
            refused: 0,
            skipped: 0,
            hudless: 0,
            longest_ms: 0.0,
            in_present_ms: 0.0,
            in_present_longest_ms: 0.0,
        }
    }

    /// One of the title's presents, behind it: `count` the swap chain's own count, `generated` and `refused` what it
    /// asked of us in it.
    fn presented(&mut self, count: Option<u32>, generated: u32, refused: u32) {
        let now = Instant::now();
        if let Some(called) = self.called.take() {
            let ms = now.duration_since(called).as_secs_f32() * 1000.0;
            self.in_present_ms += f64::from(ms);
            self.in_present_longest_ms = self.in_present_longest_ms.max(ms);
        }
        if let Some(last) = self.last.replace(now) {
            self.longest_ms = self.longest_ms.max(now.duration_since(last).as_secs_f32() * 1000.0);
        }
        self.presents += 1;
        self.shown += u64::from(presents_since(self.count, count));
        self.count = count;
        self.generated += generated;
        self.refused += refused;
        let secs = now.duration_since(self.start).as_secs_f64();
        if secs < 5.0 {
            return;
        }
        let (waits, waited_ms, waited_longest_ms) = HELD_UP.take();
        let taken = HELD_UP.taken.swap(0, Relaxed);
        tracing::info!(
            "FSR frame generation, AMD's swap chain: {:.1} presents a second, {:.1} pictures shown (its own count); {} generated, {} refused, {} without inputs, {} with a HUD-less picture; between presents longest {:.1} ms; in its Present {:.1} ms each, longest {:.1}; the graphics queue taken {:.1} times a present, other threads held up by it {:.1} times, {:.2} ms a present, longest {:.1}",
            f64::from(self.presents) / secs,
            self.shown as f64 / secs,
            self.generated,
            self.refused,
            self.skipped,
            self.hudless,
            self.longest_ms,
            self.in_present_ms / f64::from(self.presents.max(1)),
            self.in_present_longest_ms,
            f64::from(taken) / f64::from(self.presents.max(1)),
            f64::from(waits) / f64::from(self.presents.max(1)),
            waited_ms / f64::from(self.presents.max(1)),
            waited_longest_ms,
        );
        *self = Meter { last: self.last, count: self.count, ..Meter::new() };
    }
}

/// What other threads waited for the graphics queue's lock while AMD's swap chain was in its `Present`, which spins
/// under it: since the last line.
struct HeldUp {
    presenting: AtomicBool,
    /// The times it was taken at all: none of them waited for is then known from none seen.
    taken: AtomicU32,
    times: AtomicU32,
    us: AtomicU32,
    longest_us: AtomicU32,
}

impl HeldUp {
    const fn new() -> HeldUp {
        HeldUp { presenting: AtomicBool::new(false), taken: AtomicU32::new(0), times: AtomicU32::new(0), us: AtomicU32::new(0), longest_us: AtomicU32::new(0) }
    }

    /// `lock`, with the time it was waited for counted where the present had it as the wait began.
    fn lock<'a>(&self, lock: &'a Mutex<()>) -> MutexGuard<'a, ()> {
        self.taken.fetch_add(1, Relaxed);
        match lock.try_lock() {
            Ok(guard) => return guard,
            Err(TryLockError::Poisoned(e)) => return e.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        let by_present = self.presenting.load(Relaxed);
        let from = Instant::now();
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if by_present {
            let us = u32::try_from(from.elapsed().as_micros()).unwrap_or(u32::MAX);
            self.times.fetch_add(1, Relaxed);
            self.us.fetch_add(us, Relaxed);
            self.longest_us.fetch_max(us, Relaxed);
        }
        guard
    }

    /// How often, how long in all and the longest, in ms; counted anew from here.
    fn take(&self) -> (u32, f64, f64) {
        let ms = |us: &AtomicU32| f64::from(us.swap(0, Relaxed)) / 1000.0;
        (self.times.swap(0, Relaxed), ms(&self.us), ms(&self.longest_us))
    }
}

static HELD_UP: HeldUp = HeldUp::new();

/// The graphics queue's lock, where AMD's swap chain presents ([`HeldUp`]).
pub(crate) fn held_up(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    HELD_UP.lock(lock)
}

/// A present under the graphics queue's lock, for [`HeldUp`].
pub(crate) struct Presenting;

impl Presenting {
    pub(crate) fn new() -> Presenting {
        HELD_UP.presenting.store(true, Relaxed);
        Presenting
    }
}

impl Drop for Presenting {
    fn drop(&mut self) {
        HELD_UP.presenting.store(false, Relaxed);
    }
}

/// The presents between two of a swap chain's counts (`GetLastPresentCount`, a little behind: its presents are made
/// by a thread of its own); none where one is missing or it was set back.
fn presents_since(before: Option<u32>, now: Option<u32>) -> u32 {
    match (before, now) {
        (Some(before), Some(now)) => Some(now.wrapping_sub(before)).filter(|n| *n < 1000).unwrap_or(0),
        _ => 0,
    }
}

/// The swap chain a window's presents go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chain {
    /// The layer's own.
    Plain,
    /// AMD's, which generates and shows FSR's frames.
    Amd,
}

/// What says which one a present should go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    /// The run has AMD's swap chain ([`choice`], decided as the first swap chain that is neither Intel's nor
    /// Streamline's was made), and its generation could be turned off whenever that was asked ([`NOT_OFF`]).
    chosen: bool,
    gave_up: bool,
    /// FSR is the generator frames are asked of.
    fsr: bool,
    /// Frames are asked of FSR and it can generate them (`crate::dlssfg::fsr_count` above 0), whichever generator
    /// is picked.
    frames: bool,
}

/// What is done about the swap chain at a present, before anything of it is recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Keep,
    /// AMD's is let go and a plain one made for the window.
    ToPlain,
    /// The plain one is let go and AMD's made for the window.
    ToAmd,
    /// AMD's was asked back and another was made: it is not asked for again in this run.
    NotAgain,
}

/// Presents in a row that should go through the other swap chain before it is made: turning frame generation off and
/// on in the menu, or stepping through its generators, makes none.
const SETTLED: u32 = 120;

/// What [`change`] keeps from one present to the next.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settling {
    /// The presents in a row that should have gone through the other swap chain.
    differs: u32,
    /// AMD's was asked back at the last present: it presents by now, or never will.
    awaited: bool,
    /// The presents left before a presenter that could not be let go is asked for again ([`again_after`]).
    wait: u32,
    /// The times in a row the presenter could not be let go.
    refused: u32,
}

/// The presents a change waits before it is asked again, once the presenter could not be let go `refused` times in
/// a row: twice as long each time, to 32 times [`SETTLED`]. (Each time takes up to 2 s under the presenter's lock.)
fn again_after(refused: u32) -> u32 {
    SETTLED << (refused.clamp(1, 6) - 1)
}

/// What is asked, from what the run says and the menu says now. `chosen`: [`CHOSEN`]; `not_off`: [`NOT_OFF`];
/// `fsr`: FSR is the generator frames are asked of; `count`: the frames asked of FSR, or why it generates none.
/// Unless the run has AMD's swap chain, nothing else counts.
fn asks(chosen: Option<bool>, gave_up: bool, not_off: bool, fsr: bool, count: &Result<u32, String>) -> Asked {
    let chosen = chosen == Some(true) && !not_off;
    Asked {
        chosen,
        gave_up: chosen && gave_up,
        fsr: chosen && fsr,
        frames: chosen && count.as_ref().is_ok_and(|n| *n > 0),
    }
}

/// AMD's swap chain's generation could not be turned off ([`turn_off`]): its context is kept, and so is its swap
/// chain while its window lives, as AMD's shutdown asks for the generation to be off before the swap chain's context
/// is destroyed.
static NOT_OFF: AtomicBool = AtomicBool::new(false);

/// The swap chain a present should go through: AMD's only while FSR's frames are asked of it.
fn wanted_chain(asked: Asked) -> Chain {
    if asked.chosen && !asked.gave_up && asked.fsr && asked.frames { Chain::Amd } else { Chain::Plain }
}

/// The rule of [`Change`], at a present that would go through `current`. Given up, AMD's goes at once: that is for
/// the run. Otherwise only once the other one has been wanted for [`SETTLED`] presents in a row. Either way not
/// while a presenter that could not be let go is waited for ([`Settling::wait`]).
fn change(current: Chain, asked: Asked, settling: &mut Settling) -> Change {
    if !asked.chosen {
        return Change::Keep;
    }
    let awaited = std::mem::take(&mut settling.awaited);
    let wanted = wanted_chain(asked);
    if wanted == current {
        *settling = Settling::default();
        return Change::Keep;
    }
    if awaited && current == Chain::Plain {
        *settling = Settling::default();
        return Change::NotAgain;
    }
    if settling.wait > 0 {
        settling.wait -= 1;
        return Change::Keep;
    }
    settling.differs += 1;
    if settling.differs < SETTLED && !asked.gave_up {
        return Change::Keep;
    }
    settling.differs = 0;
    match wanted {
        Chain::Plain => Change::ToPlain,
        Chain::Amd => Change::ToAmd,
    }
}

/// [`change`], and what it asks for done: `let_go` lets the presenter go, so that the next one is made with the
/// swap chain wanted (false: it could not, and is asked again [`again_after`] as many presents, while the other
/// swap chain is still the one wanted); `not_again` gives AMD's up.
fn act(
    current: Chain,
    asked: Asked,
    settling: &mut Settling,
    not_again: impl FnOnce(),
    let_go: impl FnOnce() -> bool,
) -> Change {
    let change = change(current, asked, settling);
    match change {
        Change::Keep => {}
        Change::NotAgain => not_again(),
        Change::ToPlain | Change::ToAmd => {
            if let_go() {
                settling.awaited = change == Change::ToAmd;
                settling.refused = 0;
            } else {
                settling.refused = settling.refused.saturating_add(1);
                settling.wait = again_after(settling.refused);
                settling.differs = SETTLED - 1;
            }
        }
    }
    change
}

/// The swap chain to make for a presenter after the first: AMD's only while it is wanted; `Err` where it would be
/// and cannot ([`Start::tearing_off`] and [`Start::bars`], which the first one's [`choice`] refused too), given up for
/// the run.
fn made_now(asked: Asked, tearing_off: bool, bars: bool) -> Result<Chain, &'static str> {
    match wanted_chain(asked) {
        Chain::Amd if tearing_off => {
            Err("presents without tearing are needed now (LEONIDA_NO_TEARING, or an output larger than the monitor)")
        }
        Chain::Amd if bars => Err(BARS),
        chain => Ok(chain),
    }
}

/// Whether the run has AMD's swap chain, decided as the first swap chain that is neither Intel's nor Streamline's
/// is made ([`swap_chain`]); not decided before, nor in a run where every swap chain is one of theirs.
static CHOSEN: OnceLock<bool> = OnceLock::new();

static SETTLING: Mutex<Settling> = Mutex::new(Settling { differs: 0, awaited: false, wait: 0, refused: 0 });

/// What is asked now ([`asks`]). (Off, nothing else is read.)
fn asked_now() -> Asked {
    match CHOSEN.get().copied() {
        chosen @ Some(true) => asks(
            chosen,
            gave_up(),
            NOT_OFF.load(Acquire),
            crate::dlssfg::chosen_is_fsr(),
            &crate::dlssfg::fsr_count(),
        ),
        chosen => asks(chosen, false, false, false, &Ok(0)),
    }
}

/// At each present with a presenter, before anything of it is recorded and outside every call of AMD's: whether the
/// window's swap chain is still the one wanted ([`change`]). `let_go` lets the presenter and its swap chain go, as
/// before a resize, for the caller to make the next one ([`swap_chain`] then gives AMD's or leaves the plain one);
/// false where it could not. Nothing where the run never had AMD's swap chain, nor where its generation could not
/// be turned off.
pub(crate) fn at_boundary(let_go: impl FnOnce() -> bool) {
    let asked = asked_now();
    if !asked.chosen {
        return;
    }
    let current = if presents() { Chain::Amd } else { Chain::Plain };
    let mut settling = SETTLING.lock().unwrap_or_else(|e| e.into_inner());
    let not_again = || {
        GAVE_UP.store(true, Release);
        not_used("it was asked back for FSR's frames and another swap chain was made");
    };
    let mut gone = false;
    let change = act(current, asked, &mut settling, not_again, || {
        gone = let_go();
        gone
    });
    match change {
        Change::ToPlain | Change::ToAmd if !gone => tracing::warn!(
            "FSR frame generation: the swap chain could not be let go for the other one (the graphics queue did not run empty); it stays, and is asked again in {} presents",
            settling.wait
        ),
        Change::ToPlain => tracing::info!(
            "FSR frame generation: AMD's swap chain is let go ({}); a plain swap chain presents from this present",
            if asked.gave_up {
                "given up for the run"
            } else if !asked.fsr {
                "another generator has the frames"
            } else {
                "no frames are asked of FSR"
            }
        ),
        Change::ToAmd => tracing::info!(
            "FSR frame generation: FSR's frames are asked for again; the plain swap chain is let go for AMD's"
        ),
        Change::Keep | Change::NotAgain => {}
    }
}

/// AMD's swap chain for `hwnd` on `queue` in place of a plain one, where this run has it ([`choice`], said once where
/// it was asked for and is not); none leaves the plain one to the caller. `tearing_off`: [`Start::tearing_off`].
pub(crate) fn swap_chain(
    factory: &IDXGIFactory2,
    queue: &ID3D12CommandQueue,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
    tearing_off: bool,
) -> Option<IDXGISwapChain3> {
    let chosen = *CHOSEN.get_or_init(|| {
        let asked = says_on(std::env::var("LEONIDA_FSR_FG_SWAPCHAIN").ok().as_deref());
        // (Off, nothing else is asked.)
        let start = Start {
            asked,
            wine: asked && crate::host::on_wine(),
            optiscaler: asked && crate::xefg::optiscaler(),
            streamline: asked && crate::slfg::ready(),
            xefg: asked && crate::xefg::on(),
            fsr: asked && crate::dlssfg::chosen_is_fsr(),
            frames: if asked { crate::dlssfg::fsr_count() } else { Ok(0) },
            tearing_off,
            bars: asked && barred([desc.Width, desc.Height], crate::host::client_area(hwnd)),
        };
        match choice(&start) {
            Ok(()) => true,
            Err(why) => {
                if let Some(why) = why {
                    not_used(&why);
                }
                false
            }
        }
    });
    if !chosen {
        return None;
    }
    // One at a time on a window: the one before, if the presenter could not be finished with it, whichever swap
    // chain is made now.
    let_go();
    if gave_up() {
        return None;
    }
    // After the first: only while FSR's frames are asked of it, and not where it would tear against what is asked.
    let bars = barred([desc.Width, desc.Height], crate::host::client_area(hwnd));
    match made_now(asked_now(), tearing_off, bars) {
        Ok(Chain::Amd) => {}
        Ok(Chain::Plain) => return None,
        Err(why) => {
            GAVE_UP.store(true, Release);
            not_used(why);
            return None;
        }
    }
    match make(factory, queue, hwnd, desc) {
        Ok(swap_chain) => Some(swap_chain),
        Err(why) => {
            GAVE_UP.store(true, Release);
            not_used(&why);
            None
        }
    }
}

fn not_used(why: &str) {
    tracing::warn!(
        "FSR frame generation: AMD's swap chain asked for (LEONIDA_FSR_FG_SWAPCHAIN) and not used ({why}); the swap chain and frame generation are as without it"
    );
}

fn make(
    factory: &IDXGIFactory2,
    queue: &ID3D12CommandQueue,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Result<IDXGISwapChain3, String> {
    let api = ffx::api(Library::Amd).ok_or("no FidelityFX runtime")?;
    fsrfg::refuse_removed()?;
    let mut raw = null_mut();
    let mut desc = *desc;
    let mut version = MadeFor { header: Header::new(ffx::CREATE_SWAPCHAIN_VERSION), version: HEADERS_VERSION };
    let mut create = ForHwnd {
        header: Header { kind: ffx::CREATE_SWAPCHAIN_FOR_HWND, next: &mut version.header },
        swap_chain: &mut raw,
        hwnd: hwnd.0,
        desc: &mut desc,
        fullscreen: null_mut(),
        factory: factory.as_raw(),
        queue: queue.as_raw(),
    };
    let mut chain: ffx::Context = null_mut();
    // SAFETY: a chain of descriptions and what they name live until the call returns; no allocation callbacks.
    let code = unsafe { (api.create)(&mut chain, &mut create.header, null()) };
    if code != OK || chain.is_null() || raw.is_null() {
        return Err(format!("it could not be made (FidelityFX {code})"));
    }
    // SAFETY: the runtime hands out the proxy with a reference for us.
    let proxy = unsafe { IDXGISwapChain4::from_raw(raw) };
    // Its buffers are made when one is first asked for: here, while ours can still be made instead.
    // SAFETY: a live swap chain.
    let ready = proxy.cast::<IDXGISwapChain3>().and_then(|s| unsafe { s.GetBuffer::<ID3D12Resource>(0) }.map(|_| s));
    drop(proxy);
    let swap_chain = match ready {
        Ok(swap_chain) => swap_chain,
        Err(e) => {
            // SAFETY: the context made above, which holds the last reference to its swap chain.
            unsafe { (api.destroy)(&mut chain, null()) };
            return Err(format!("its buffers could not be made ({e})"));
        }
    };
    let beside = says_on(std::env::var("LEONIDA_FSR_FG_ASYNC").ok().as_deref());
    tracing::info!(
        version = ffx::provider(Library::Amd, &mut chain).as_deref().unwrap_or("?"),
        width = desc.Width,
        height = desc.Height,
        format = desc.Format.0,
        buffers = desc.BufferCount,
        card_memory_mb = ffx::memory(Library::Amd, &mut chain, ffx::QUERY_SWAPCHAIN_GPU_MEMORY_USAGE) / (1 << 20),
        generation = if beside { "on its compute queue (LEONIDA_FSR_FG_ASYNC)" } else { "on the graphics queue" },
        "FSR frame generation: AMD's swap chain presents, from a queue of its own"
    );
    *held() = Some(Running {
        chain,
        proxy: raw,
        beside,
        context: None,
        told: false,
        expected: false,
        broken: None,
        anew: true,
        failures: 0,
        silent: 0,
        last: None,
        hudless: [None, None],
        turn: 0,
        kept: VecDeque::new(),
        meter: Meter::new(),
    });
    SHOWN_EACH.store(0, Relaxed);
    PRESENTS.store(true, Release);
    Ok(swap_chain)
}

/// Waits until it has presented everything it was given.
fn wait(r: &mut Running) {
    let Some(api) = ffx::api(Library::Amd) else { return };
    let header = Header::new(ffx::DISPATCH_SWAPCHAIN_WAIT_FOR_PRESENTS);
    // SAFETY: the swap chain's context and a description that is its header alone.
    let code = unsafe { (api.dispatch)(&mut r.chain, &header) };
    if code != OK {
        tracing::warn!(code, "FSR frame generation: AMD's swap chain did not wait for its presents");
    }
}

/// Its generation goes off; what it read and the context are let go, once nothing of it runs.
fn turn_off(r: &mut Running) {
    (r.expected, r.anew) = (false, true);
    SHOWN_EACH.store(0, Relaxed);
    CALL.skip.store(true, Relaxed);
    let Some((context, _)) = r.context.take() else { return };
    let off = ForSwapChain {
        swap_chain: r.proxy,
        enabled: false,
        allow_async: r.beside,
        hudless: Resource::NONE,
        rect: [0; 4],
    };
    let off = if r.told { context.configure_swap_chain(generate, &off).map(|_| ()) } else { Ok(()) };
    r.told = false;
    wait(r);
    CALL.context.store(null_mut(), Release);
    if let Err(why) = off {
        // It may still call back through the context: that is never let go, and its swap chain stays for its
        // window ([`NOT_OFF`]).
        tracing::error!(
            "FSR frame generation: AMD's swap chain was not turned off ({why}); its context is kept, and its swap chain stays while its window does"
        );
        std::mem::forget(context);
        NOT_OFF.store(true, Release);
        GAVE_UP.store(true, Release);
        WANTS.store(false, Relaxed);
        return;
    }
    drop(context);
    r.kept.clear();
    r.hudless = [None, None];
    tracing::info!("FSR frame generation: AMD's swap chain generates none now; its context is let go");
}

/// Its generation is off for the rest of the run: from the next present the layer's own pacer has FSR's frames, on a
/// plain swap chain ([`at_boundary`]; through AMD's still where it could not be turned off, [`NOT_OFF`]).
fn give_up(r: &mut Running, why: &str) {
    GAVE_UP.store(true, Release);
    WANTS.store(false, Relaxed);
    tracing::error!(
        "FSR frame generation: AMD's swap chain generates no more in this run ({why}); leonida's own pacer shows FSR's frames, on a plain swap chain from the next present"
    );
    turn_off(r);
}

/// A frame whose generation failed for `why`; behind its present.
fn failed(r: &mut Running, why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!("FSR frame generation: {why}; the frame is presented as it is (said once; counted)");
    }
    r.anew = true;
    r.failures += 1;
    if r.failures >= FAILURES_TO_GIVE_UP {
        give_up(r, &format!("{} failures in a row, the last: {why}", r.failures));
    }
}

/// At each present, before anything of it is recorded: whether AMD's swap chain has the frame (FSR generates and it
/// was not given up); else the layer's own generators have it.
pub(crate) fn at_present() -> bool {
    if !presents() {
        return false;
    }
    let its = crate::dlssfg::left_to_amd();
    WANTS.store(its && crate::dlssfg::fsr_count().is_ok_and(|n| n > 0), Relaxed);
    its
}

/// Another generator of the layer's has the present: its own generation is off. (Its swap chain goes once that has
/// lasted, [`at_boundary`].)
pub(crate) fn stand_aside() {
    if !presents() {
        return;
    }
    if let Some(r) = held().as_mut() {
        turn_off(r);
    }
}

/// The generation runs on its compute queue, beside the next frame's lists.
pub(crate) fn beside() -> bool {
    held().as_ref().is_some_and(|r| r.beside)
}

/// A texture of ours for this frame's picture without the interface, at the back buffer's size; it rests in
/// `COPY_DEST`. One is enough where the generation runs on the graphics queue, in order with the lists that write it;
/// two in turn where it runs beside them.
pub(crate) fn hudless_target(size: [u32; 2], format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let mut running = held();
    let r = running.as_mut()?;
    if r.beside {
        r.turn ^= 1;
    }
    let slot = &mut r.hudless[r.turn];
    let fits = |t: &ID3D12Resource| {
        // SAFETY: a live texture.
        let d = unsafe { t.GetDesc() };
        (d.Width, d.Height, d.Format) == (u64::from(size[0]), size[1], format)
    };
    if !slot.as_ref().is_some_and(fits) {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        // (What the slot had is in [`Running::kept`] until it is read no more.)
        *slot = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_COPY_DEST);
    }
    slot.clone()
}

/// The frame about to be presented, on `list` (the one that fills the back buffer, of `size` and `format`): its
/// configuration and preparation, where it has inputs. `hudless`: its picture without the interface, if it has one,
/// in `COPY_DEST`.
///
/// Returns what the list names, for the caller to hold until it has run.
#[must_use]
pub(crate) fn frame(
    list: &ID3D12GraphicsCommandList,
    hudless: Option<ID3D12Resource>,
    size: [u32; 2],
    format: DXGI_FORMAT,
) -> Box<dyn Any + Send> {
    // Taken each frame (with none asked of it too), so an earlier frame's inputs never reach a later one.
    let inputs = crate::dlssfg::take_for_fsrsc().filter(|_| wants());
    let keep = Box::new((inputs.as_ref().map(|i| i.keep()), hudless.clone()));
    let mut running = held();
    let Some(r) = running.as_mut() else { return keep };
    (r.expected, r.broken) = (false, None);
    CALL.skip.store(true, Relaxed);
    let now = Instant::now();
    let frame_ms = r.last.replace(now).map_or(33.3, |last| now.duration_since(last).as_secs_f32() * 1000.0);
    let want = inputs.as_ref().map(|i| Made {
        size,
        format: format.0,
        render: i.render,
        flags: fsrfg::flags(i.depth_inverted, i.vectors_jittered, i.vectors_at_output, format)
            | if crate::hdr::hdr_active() { fsrfg::HIGH_DYNAMIC_RANGE } else { 0 }
            | if r.beside { fsrfg::ASYNC_WORKLOADS } else { 0 },
    });
    let mut told = ForSwapChain {
        swap_chain: r.proxy,
        enabled: true,
        allow_async: r.beside,
        hudless: Resource::NONE,
        rect: [0, 0, size[0] as i32, size[1] as i32],
    };
    let made = r.context.as_ref().map(|(_, made)| *made);
    let (inputs, want) = match (step(wants(), want, made), &inputs, want) {
        (Step::Plain, ..) => return keep,
        (Step::TurnOff, ..) => {
            turn_off(r);
            return keep;
        }
        (Step::Generate { .. }, ..) if barred(size, crate::host::shown_client_size()) => {
            give_up(r, BARS);
            return keep;
        }
        (Step::Generate { make }, Some(inputs), Some(want)) => {
            if make && let Err(why) = remake(r, want) {
                give_up(r, &why);
                return keep;
            }
            (inputs, want)
        }
        // Without inputs: told of the frame, so that its numbers go on.
        _ => {
            r.meter.skipped += 1;
            r.anew = true;
            SHOWN_EACH.store(0, Relaxed);
            r.told = true;
            r.broken = r.context.as_ref().and_then(|(c, _)| c.configure_swap_chain(generate, &told).err());
            return keep;
        }
    };
    if let Some(t) = &hudless {
        told.hudless = ffx::resource(t, ffx::STATE_COPY_DEST);
    }
    let reset = r.anew || inputs.reset;
    // The runtime names it from here on, whatever comes of the calls.
    if r.kept.len() >= KEPT {
        r.kept.pop_front();
    }
    r.kept.push_back(hudless.clone());
    r.told = true;
    let recorded = match &r.context {
        Some((context, _)) => context
            .configure_swap_chain(generate, &told)
            .and_then(|number| context.prepare_for_swap_chain(list, number, &inputs.prepared(frame_ms, reset))),
        None => return keep,
    };
    if let Err(why) = recorded {
        r.broken = Some(why);
        return keep;
    }
    r.meter.hudless += u32::from(hudless.is_some());
    static FIRST: AtomicBool = AtomicBool::new(false);
    if !FIRST.swap(true, Relaxed) {
        tracing::info!(
            back_buffer = format_args!("{}x{} format {}", size[0], size[1], format.0),
            render = format_args!("{}x{}", want.render[0], want.render[1]),
            picture = ?told.rect,
            hudless = hudless.is_some(),
            "FSR frame generation: first frame given to AMD's swap chain"
        );
    }
    CALL.reset.store(reset, Relaxed);
    CALL.scrgb.store(fsrfg::hdr(format), Relaxed);
    CALL.skip.store(false, Relaxed);
    r.expected = true;
    keep
}

/// A generation context for `want`, in place of the one there.
fn remake(r: &mut Running, want: Made) -> Result<(), String> {
    turn_off(r);
    if gave_up() {
        return Err("it could not be turned off".to_owned());
    }
    let context = fsrfg::Context::make(Library::Amd, want.size, DXGI_FORMAT(want.format), want.render, want.flags)?;
    tracing::info!(
        picture = format_args!("{}x{} format {}", want.size[0], want.size[1], want.format),
        render = format_args!("{}x{}", want.render[0], want.render[1]),
        flags = format_args!("{:#x}", want.flags),
        version = %context.provider,
        card_memory_mb = context.memory / (1 << 20),
        "FSR frame generation: context made for AMD's swap chain"
    );
    crate::dlssfg::fsr_made(&context);
    CALL.context.store(context.handle(), Release);
    r.context = Some((context, want));
    Ok(())
}

/// Right before the present call.
pub(crate) fn before_present() {
    if let Some(r) = held().as_mut() {
        r.meter.called = Some(Instant::now());
    }
}

/// Right after it: what its swap chain asked of us and showed.
pub(crate) fn after_present(swap_chain: &IDXGISwapChain3) {
    let (generated, refused) = (CALL.generated.swap(0, Relaxed), CALL.refused.swap(0, Relaxed));
    // SAFETY: a live swap chain.
    let count = unsafe { swap_chain.GetLastPresentCount() }.ok();
    let mut running = held();
    let Some(r) = running.as_mut() else { return };
    r.meter.presented(count, generated, refused);
    if let Some(why) = r.broken.take() {
        SHOWN_EACH.store(0, Relaxed);
        failed(r, &why);
        return;
    }
    if !r.expected {
        return;
    }
    if generated > 0 {
        (r.anew, r.failures, r.silent) = (false, 0, 0);
        SHOWN_EACH.store(2, Relaxed);
        crate::host::frames_generated();
        static FIRST: AtomicBool = AtomicBool::new(false);
        if !FIRST.swap(true, Relaxed) {
            tracing::info!("FSR frame generation: generating through AMD's swap chain (first generated frame recorded)");
        }
        return;
    }
    SHOWN_EACH.store(0, Relaxed);
    if refused > 0 {
        failed(r, &format!("the generation returned FidelityFX {}", CALL.code.load(Relaxed)));
        return;
    }
    r.anew = true;
    r.silent += 1;
    if r.silent >= SILENT_TO_GIVE_UP {
        give_up(r, &format!("it asked for no frame in {} presents", r.silent));
    }
}

/// Its buffers are about to be made again: nothing of it runs and nothing of ours is named by it. True where it
/// presents: the graphics queue is then let run empty before its `ResizeBuffers` (module comment).
#[must_use]
pub(crate) fn resizing() -> bool {
    let mut running = held();
    let Some(r) = running.as_mut() else { return false };
    turn_off(r);
    wait(r);
    true
}

/// Its swap chain is let go (its window went, or a plain one takes its place): the context's reference here, the
/// presenter's by the caller after.
pub(crate) fn let_go() {
    let Some(mut r) = held().take() else { return };
    turn_off(&mut r);
    wait(&mut r);
    PRESENTS.store(false, Release);
    WANTS.store(false, Relaxed);
    if let Some(api) = ffx::api(Library::Amd) {
        // SAFETY: the context made with the swap chain, behind the generation's (`turn_off`), not used after.
        let code = unsafe { (api.destroy)(&mut r.chain, null()) };
        if code != OK {
            tracing::warn!(code, "FSR frame generation: AMD's swap chain context could not be destroyed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Start {
        Start {
            asked: true,
            wine: false,
            optiscaler: false,
            streamline: false,
            xefg: false,
            fsr: true,
            frames: Ok(1),
            tearing_off: false,
            bars: false,
        }
    }

    /// A thread's wait for the lock while this one holds it for 200 ms, as a present or not.
    fn waited(presenting: bool) -> (u32, f64, f64) {
        let (held_up, lock) = (HeldUp::new(), Mutex::new(()));
        drop(held_up.lock(&lock));
        assert_eq!(held_up.take(), (0, 0.0, 0.0), "a free lock is no wait");
        std::thread::scope(|s| {
            let guard = lock.lock().unwrap();
            held_up.presenting.store(presenting, Relaxed);
            let (asks, asked) = std::sync::mpsc::channel();
            let (held_up, lock) = (&held_up, &lock);
            let other = s.spawn(move || {
                asks.send(()).unwrap();
                drop(held_up.lock(lock));
            });
            asked.recv().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(guard);
            other.join().unwrap();
        });
        let first = held_up.take();
        assert_eq!(held_up.take(), (0, 0.0, 0.0), "counted anew");
        first
    }

    #[test]
    fn a_wait_behind_the_present_is_counted_and_one_behind_another_list_is_not() {
        let (times, ms, longest) = waited(true);
        assert_eq!(times, 1);
        assert!(ms > 0.0 && ms == longest, "{ms} {longest}");
        assert_eq!(waited(false), (0, 0.0, 0.0));
    }

    #[test]
    fn the_switch_is_off_unless_it_says_on() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("no"), Some("2")] {
            assert!(!says_on(v), "{v:?}");
        }
        for v in ["1", " 1 ", "on", "TRUE", "yes"] {
            assert!(says_on(Some(v)), "{v:?}");
        }
    }

    /// Off, nothing is made and nothing is said, whatever else holds.
    #[test]
    fn it_is_never_made_nor_spoken_of_unless_asked_for() {
        assert_eq!(choice(&Start { asked: false, ..start() }), Err(None));
        assert_eq!(choice(&Start { asked: false, wine: true, fsr: false, ..start() }), Err(None));
    }

    #[test]
    fn it_is_made_only_where_fsr_generates_at_the_start() {
        assert_eq!(choice(&start()), Ok(()));
        let refused = |s: Start, word: &str| {
            let why = choice(&s).unwrap_err().expect("a reason, since it was asked for");
            assert!(why.contains(word), "{why}");
        };
        refused(Start { wine: true, ..start() }, "Wine");
        refused(Start { optiscaler: true, ..start() }, "OptiScaler");
        refused(Start { streamline: true, ..start() }, "Streamline");
        refused(Start { xefg: true, ..start() }, "XeSS");
        refused(Start { fsr: false, ..start() }, "not the frame generator");
        refused(Start { frames: Ok(0), ..start() }, "off at the start");
        refused(Start { frames: Err("no fsr folder".into()), ..start() }, "no fsr folder");
        refused(Start { tearing_off: true, ..start() }, "tearing");
        refused(Start { bars: true, ..start() }, "black bars");
    }

    #[test]
    fn a_window_of_another_shape_than_the_output_has_bars() {
        assert!(!barred([2560, 1440], Some([1920, 1080])));
        assert!(barred([2560, 1440], Some([2560, 1600])));
        assert!(barred([2560, 1440], Some([3440, 1440])));
        assert!(!barred([3440, 1440], Some([3440, 1440])));
        assert!(!barred([2560, 1440], None), "no window to say so");
    }

    fn made(size: [u32; 2], render: [u32; 2], flags: u32) -> Made {
        Made { size, format: 24, render, flags }
    }

    #[test]
    fn a_context_takes_the_frames_up_to_its_render_size() {
        let there = made([2560, 1440], [1707, 960], 8);
        assert!(there.takes(&there));
        assert!(there.takes(&made([2560, 1440], [1280, 720], 8)));
        assert!(!there.takes(&made([2560, 1440], [2560, 1440], 8)));
        assert!(!there.takes(&made([2560, 1440], [1280, 961], 8)));
        assert!(!there.takes(&made([3840, 2160], [1280, 720], 8)));
        assert!(!there.takes(&made([2560, 1440], [1280, 720], 40)));
        assert!(!there.takes(&Made { format: 10, ..there }));
    }

    /// On, off and on again in the menu, frames without inputs, another size.
    #[test]
    fn the_steps_through_a_run() {
        let a = made([2560, 1440], [1280, 720], 8);
        let b = made([3840, 2160], [1920, 1080], 8);
        // Before the first frame with inputs: as it is, with nothing made.
        assert_eq!(step(true, None, None), Step::Plain);
        assert_eq!(step(true, Some(a), None), Step::Generate { make: true });
        assert_eq!(step(true, Some(a), Some(a)), Step::Generate { make: false });
        // A gap (a menu of the title's): it stays on, no wait and no threads made again.
        assert_eq!(step(true, None, Some(a)), Step::Skip);
        // Off in the menu: once, then nothing.
        assert_eq!(step(false, Some(a), Some(a)), Step::TurnOff);
        assert_eq!(step(false, None, Some(a)), Step::TurnOff);
        assert_eq!(step(false, None, None), Step::Plain);
        // On again (its context went when it went off), and for another size.
        assert_eq!(step(true, Some(a), None), Step::Generate { make: true });
        assert_eq!(step(true, Some(b), Some(a)), Step::Generate { make: true });
    }

    #[test]
    fn the_hudless_picture_is_never_the_titles_own_texture() {
        use HudlessSource::*;
        for bits in 0..64u32 {
            let b = |n: u32| bits & (1 << n) != 0;
            let source = hudless_source(b(0), b(1), b(2), b(3), b(4), b(5));
            assert_ne!(source, Some(FirstPlane), "{bits:#b}");
            // Beside the next frame's lists, only a texture of ours used in turn.
            assert!(!(b(5) && source == Some(Copy)), "{bits:#b}");
            assert!(!b(4) || source.is_none(), "{bits:#b}");
        }
        assert_eq!(hudless_source(true, true, false, true, false, false), Some(Copy));
        assert_eq!(hudless_source(true, true, false, true, false, true), Some(CopyDrawn));
        assert_eq!(hudless_source(true, true, false, false, false, false), Some(CopyDrawn));
        assert_eq!(hudless_source(true, false, false, true, false, false), Some(CopyDrawn));
        assert_eq!(hudless_source(false, false, true, true, false, false), Some(BackBuffer));
        assert_eq!(hudless_source(true, true, true, true, false, false), Some(BackBuffer));
        // No interface known in the picture: none is named.
        assert_eq!(hudless_source(false, false, false, true, false, false), None);
    }

    fn call(context: usize, skip: bool) -> Call {
        Call {
            context: AtomicPtr::new(context as *mut c_void),
            skip: AtomicBool::new(skip),
            reset: AtomicBool::new(false),
            scrgb: AtomicBool::new(false),
            generated: AtomicU32::new(0),
            refused: AtomicU32::new(0),
            code: AtomicU32::new(0),
        }
    }

    fn asked() -> Generate {
        // SAFETY: a description of integers, floats and pointers, for which zeros are values.
        let mut asked: Generate = unsafe { std::mem::zeroed() };
        (asked.count, asked.transfer) = (1, 1);
        asked
    }

    #[test]
    fn a_frame_is_generated_with_the_context_and_counted() {
        let call = call(0x40, false);
        let mut asked = asked();
        let said = answer(&call, &mut asked, |context, asked| {
            assert_eq!(*context as usize, 0x40);
            assert!(!asked.reset);
            OK
        });
        assert_eq!((said, asked.count, asked.transfer), (OK, 1, 1));
        assert_eq!((call.generated.into_inner(), call.refused.into_inner()), (1, 0));
    }

    /// With nothing to generate the swap chain is not told of an error, which would leave the title's picture shown
    /// without a wait for its rendering; and the runtime is not called.
    #[test]
    fn a_frame_without_a_generation_is_no_error() {
        for call in [call(0x40, true), call(0, false)] {
            let mut asked = asked();
            let said = answer(&call, &mut asked, |_, _| panic!("the runtime is not called"));
            assert_eq!((said, asked.count), (OK, 0));
            assert_eq!((call.generated.into_inner(), call.refused.into_inner()), (0, 0));
        }
    }

    #[test]
    fn a_refused_generation_shows_no_frame_and_is_counted() {
        let call = call(0x40, false);
        let mut asked = asked();
        assert_eq!(answer(&call, &mut asked, |_, _| 3), OK);
        assert_eq!(asked.count, 0);
        assert_eq!((call.generated.into_inner(), call.refused.into_inner(), call.code.into_inner()), (0, 1, 3));
    }

    #[test]
    fn a_reset_and_scrgb_reach_the_generation() {
        let call = call(0x40, false);
        call.reset.store(true, Relaxed);
        call.scrgb.store(true, Relaxed);
        let mut asked = asked();
        answer(&call, &mut asked, |_, asked| {
            assert!(asked.reset);
            assert_eq!((asked.transfer, asked.luminance), (2, [0.0, 80.0]));
            OK
        });
        // The swap chain's own reset is never taken back.
        call.reset.store(false, Relaxed);
        asked.reset = true;
        answer(&call, &mut asked, |_, asked| {
            assert!(asked.reset);
            OK
        });
    }

    fn fsr_on() -> Asked {
        Asked { chosen: true, gave_up: false, fsr: true, frames: true }
    }

    /// What is asked, by its bits: 1 the run has AMD's swap chain, 2 given up, 4 FSR is the generator, 8 frames are
    /// asked of it. (13: all that AMD's swap chain needs.)
    fn of(bits: u32) -> Asked {
        Asked { chosen: bits & 1 != 0, gave_up: bits & 2 != 0, fsr: bits & 4 != 0, frames: bits & 8 != 0 }
    }

    /// Every combination of what is asked.
    fn every_asked() -> impl Iterator<Item = Asked> {
        (0..16u32).map(of)
    }

    /// Frame generation off in the menu, another generator picked, given up, or never chosen: the plain one.
    #[test]
    fn amds_swap_chain_is_wanted_only_while_it_generates() {
        assert_eq!(of(13), fsr_on());
        for bits in 0..16u32 {
            assert_eq!(wanted_chain(of(bits)) == Chain::Amd, bits == 13, "{:?}", of(bits));
        }
        assert_eq!(wanted_chain(fsr_on()), Chain::Amd);
        assert_eq!(wanted_chain(Asked { frames: false, ..fsr_on() }), Chain::Plain);
        assert_eq!(wanted_chain(Asked { fsr: false, ..fsr_on() }), Chain::Plain);
        assert_eq!(wanted_chain(Asked { gave_up: true, ..fsr_on() }), Chain::Plain);
        assert_eq!(wanted_chain(Asked { chosen: false, ..fsr_on() }), Chain::Plain);
    }

    /// What the run and the menu say, as the rules take it: the frames are asked of FSR only with a count above 0,
    /// and where the run does not have AMD's swap chain (the switch unset or refused, no swap chain of ours made
    /// yet, or its generation not turned off) nothing is asked at all.
    #[test]
    fn what_is_asked_is_what_the_run_and_the_menu_say() {
        let count = |n: u32| Ok::<u32, String>(n);
        let none = || Err::<u32, String>("FSR generates none in this run".to_owned());
        let on = Asked { chosen: true, gave_up: false, fsr: true, frames: true };
        assert_eq!(asks(Some(true), false, false, true, &count(1)), on);
        assert_eq!(asks(Some(true), false, false, true, &count(3)), on);
        // Off in the menu, and FSR unable to generate: no frames are asked of it.
        assert_eq!(asks(Some(true), false, false, true, &count(0)), Asked { frames: false, ..on });
        assert_eq!(asks(Some(true), false, false, true, &none()), Asked { frames: false, ..on });
        // Another generator picked, FSR's count still above 0.
        assert_eq!(asks(Some(true), false, false, false, &count(1)), Asked { fsr: false, ..on });
        assert_eq!(asks(Some(true), true, false, true, &count(1)), Asked { gave_up: true, ..on });
        assert_eq!(
            asks(Some(true), true, false, false, &count(0)),
            Asked { chosen: true, gave_up: true, fsr: false, frames: false }
        );
        // Without AMD's swap chain in the run nothing is asked, whatever else holds: no change is ever made.
        let nothing = Asked { chosen: false, gave_up: false, fsr: false, frames: false };
        for bits in 0..8u32 {
            let (gave_up, fsr, frames) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            for count in [count(u32::from(frames)), none()] {
                for chosen in [None, Some(false)] {
                    for not_off in [false, true] {
                        assert_eq!(asks(chosen, gave_up, not_off, fsr, &count), nothing, "{chosen:?} {bits:#b}");
                    }
                }
                // Its generation could not be turned off: its swap chain stays as it is.
                assert_eq!(asks(Some(true), gave_up, true, fsr, &count), nothing, "{bits:#b}");
            }
        }
    }

    /// The switch unset (or refused at the start): nothing is ever changed and nothing is counted.
    #[test]
    fn nothing_changes_where_amds_swap_chain_was_never_chosen() {
        let there = || Settling { differs: SETTLED, awaited: true, wait: 3, refused: 2 };
        for a in every_asked().filter(|a| !a.chosen) {
            for current in [Chain::Plain, Chain::Amd] {
                let mut s = there();
                assert_eq!(change(current, a, &mut s), Change::Keep, "{a:?}");
                assert_eq!(s, there());
            }
        }
    }

    #[test]
    fn given_up_amds_swap_chain_goes_at_the_next_present() {
        for a in every_asked().filter(|a| a.chosen && a.gave_up) {
            let mut s = Settling::default();
            assert_eq!(change(Chain::Amd, a, &mut s), Change::ToPlain, "{a:?}");
            assert_eq!(s, Settling::default());
            // And the plain one stays, whatever is asked after.
            for _ in 0..3 * SETTLED {
                assert_eq!(change(Chain::Plain, a, &mut s), Change::Keep, "{a:?}");
            }
        }
    }

    /// Off in the menu, or another generator picked: the plain one once that has lasted, not at the first present.
    #[test]
    fn off_or_another_generator_amds_swap_chain_goes_once_settled() {
        for a in [Asked { frames: false, ..fsr_on() }, Asked { fsr: false, ..fsr_on() }] {
            let mut s = Settling::default();
            for n in 1..SETTLED {
                assert_eq!(change(Chain::Amd, a, &mut s), Change::Keep, "{a:?} at {n}");
            }
            assert_eq!(change(Chain::Amd, a, &mut s), Change::ToPlain, "{a:?}");
            assert_eq!(s, Settling::default());
            assert_eq!(change(Chain::Plain, a, &mut s), Change::Keep, "{a:?}");
        }
    }

    #[test]
    fn amds_swap_chain_comes_back_once_fsr_generating_has_settled() {
        let mut s = Settling::default();
        for n in 1..SETTLED {
            assert_eq!(change(Chain::Plain, fsr_on(), &mut s), Change::Keep, "at {n}");
        }
        assert_eq!(change(Chain::Plain, fsr_on(), &mut s), Change::ToAmd);
        assert_eq!(s, Settling::default());
        assert_eq!(change(Chain::Amd, fsr_on(), &mut s), Change::Keep);
    }

    /// The count the documentation gives (docs/frame-generation.md), in its own numbers: 119 presents in a row
    /// change nothing, the 120th does; and one present as it was starts the count again.
    #[test]
    fn the_other_swap_chain_is_made_at_the_120th_present_in_a_row() {
        assert_eq!(SETTLED, 120);
        let off = Asked { frames: false, ..fsr_on() };
        let other = Asked { fsr: false, ..fsr_on() };
        for (current, asked, then) in [
            (Chain::Amd, off, Change::ToPlain),
            (Chain::Amd, other, Change::ToPlain),
            (Chain::Plain, fsr_on(), Change::ToAmd),
        ] {
            let mut s = Settling::default();
            for n in 1..=119 {
                assert_eq!(change(current, asked, &mut s), Change::Keep, "{asked:?} at {n}");
                assert_eq!(s.differs, n);
            }
            assert_eq!(change(current, asked, &mut s), then, "{asked:?}");
        }
        let mut s = Settling::default();
        for _ in 0..119 {
            assert_eq!(change(Chain::Amd, off, &mut s), Change::Keep);
        }
        assert_eq!(change(Chain::Amd, fsr_on(), &mut s), Change::Keep);
        for n in 1..=119 {
            assert_eq!(change(Chain::Amd, off, &mut s), Change::Keep, "at {n} after the present as it was");
        }
        assert_eq!(change(Chain::Amd, off, &mut s), Change::ToPlain);
    }

    /// Off and on in the menu, or a walk through the generators: the count starts again each time it is as it was.
    #[test]
    fn a_flicker_makes_no_swap_chain() {
        let off = Asked { frames: false, ..fsr_on() };
        let mut s = Settling::default();
        for _ in 0..10 {
            for _ in 1..SETTLED {
                assert_eq!(change(Chain::Amd, off, &mut s), Change::Keep);
            }
            assert_eq!(change(Chain::Amd, fsr_on(), &mut s), Change::Keep);
            assert_eq!(s.differs, 0);
        }
        for _ in 0..10 {
            for _ in 1..SETTLED {
                assert_eq!(change(Chain::Plain, fsr_on(), &mut s), Change::Keep);
            }
            assert_eq!(change(Chain::Plain, off, &mut s), Change::Keep);
            assert_eq!(s.differs, 0);
        }
    }

    /// [`change`] for every swap chain there, everything asked, AMD's awaited or not, at the first differing
    /// present and at the one that settles it. A row is what is asked by its bits ([`of`], 0 to 15): `-` nothing
    /// is touched (never chosen), `K` kept and the count starts again, `k` kept and one more present counted, `P`
    /// to the plain one, `A` to AMD's, `N` AMD's not asked for again.
    #[test]
    fn the_change_for_every_swap_chain_and_everything_asked() {
        let table = [
            (Chain::Plain, false, 0, "-K-K-K-K-K-K-k-K"),
            (Chain::Plain, false, 119, "-K-K-K-K-K-K-A-K"),
            (Chain::Plain, true, 0, "-K-K-K-K-K-K-N-K"),
            (Chain::Plain, true, 119, "-K-K-K-K-K-K-N-K"),
            (Chain::Amd, false, 0, "-k-P-k-P-k-P-K-P"),
            (Chain::Amd, false, 119, "-P-P-P-P-P-P-K-P"),
            // Awaited, made and already not wanted: let go as any other, settled or given up.
            (Chain::Amd, true, 0, "-k-P-k-P-k-P-K-P"),
            (Chain::Amd, true, 119, "-P-P-P-P-P-P-K-P"),
        ];
        for (current, awaited, differs, row) in table {
            assert_eq!(row.len(), 16);
            for (bits, want) in row.chars().enumerate() {
                let asked = of(bits as u32);
                let before = || Settling { differs, awaited, ..Settling::default() };
                let mut s = before();
                let got = change(current, asked, &mut s);
                let want = match want {
                    '-' => (Change::Keep, before()),
                    'K' => (Change::Keep, Settling::default()),
                    'k' => (Change::Keep, Settling { differs: differs + 1, ..Settling::default() }),
                    'P' => (Change::ToPlain, Settling::default()),
                    'A' => (Change::ToAmd, Settling::default()),
                    'N' => (Change::NotAgain, Settling::default()),
                    other => panic!("{other}"),
                };
                assert_eq!((got, s), want, "{current:?}, awaited {awaited}, differs {differs}, {asked:?}");
            }
        }
    }

    /// Asked back and another swap chain made in its place (Streamline's, Intel's): not asked for every [`SETTLED`]
    /// presents for the rest of the run.
    #[test]
    fn asked_back_and_not_made_amds_swap_chain_is_not_asked_for_again() {
        let awaited = || Settling { awaited: true, ..Settling::default() };
        let mut s = awaited();
        assert_eq!(change(Chain::Plain, fsr_on(), &mut s), Change::NotAgain);
        assert_eq!(s, Settling::default());
        // Made: nothing to say.
        let mut s = awaited();
        assert_eq!(change(Chain::Amd, fsr_on(), &mut s), Change::Keep);
        assert_eq!(s, Settling::default());
        // Given up as it was made (said there): the plain one stays.
        let mut s = awaited();
        assert_eq!(change(Chain::Plain, Asked { gave_up: true, ..fsr_on() }, &mut s), Change::Keep);
        assert_eq!(s, Settling::default());
    }

    /// What [`act`] did: the change, how often the presenter was let go, how often it was given up.
    fn acted(current: Chain, a: Asked, s: &mut Settling, lets_go: bool) -> (Change, u32, u32) {
        let (mut let_go, mut not_again) = (0, 0);
        let change = act(current, a, s, || not_again += 1, || {
            let_go += 1;
            lets_go
        });
        (change, let_go, not_again)
    }

    /// The presenter is let go exactly at a change, once, and at no other present.
    #[test]
    fn a_change_lets_the_presenter_go_once() {
        let off = Asked { frames: false, ..fsr_on() };
        let mut s = Settling::default();
        for _ in 1..SETTLED {
            assert_eq!(acted(Chain::Amd, off, &mut s, true), (Change::Keep, 0, 0));
        }
        assert_eq!(acted(Chain::Amd, off, &mut s, true), (Change::ToPlain, 1, 0));
        assert_eq!(s, Settling::default());
        assert_eq!(acted(Chain::Plain, off, &mut s, true), (Change::Keep, 0, 0));
        // Given up: at once.
        let gave_up = Asked { gave_up: true, ..fsr_on() };
        assert_eq!(acted(Chain::Amd, gave_up, &mut Settling::default(), true), (Change::ToPlain, 1, 0));
        // Back to AMD's: let go once, and AMD's is awaited at the next present.
        let mut s = Settling { differs: SETTLED - 1, ..Settling::default() };
        assert_eq!(acted(Chain::Plain, fsr_on(), &mut s, true), (Change::ToAmd, 1, 0));
        assert_eq!(s, Settling { awaited: true, ..Settling::default() });
        assert_eq!(acted(Chain::Amd, fsr_on(), &mut s, true), (Change::Keep, 0, 0));
        // Not made then: given up, the presenter left alone.
        let mut s = Settling { awaited: true, ..Settling::default() };
        assert_eq!(acted(Chain::Plain, fsr_on(), &mut s, true), (Change::NotAgain, 0, 1));
    }

    /// How long a change waits once the presenter could not be let go, in presents.
    #[test]
    fn a_change_that_could_not_be_made_waits_twice_as_long_each_time() {
        for (refused, presents) in [(1, 120), (2, 240), (3, 480), (4, 960), (5, 1920), (6, 3840), (7, 3840), (u32::MAX, 3840)]
        {
            assert_eq!(again_after(refused), presents, "{refused}");
        }
    }

    /// The presenter could not be let go (the graphics queue did not run empty, which takes 2 s to find out): the
    /// change is asked again, not at the next present but 120 presents later, then 240, then 480; given up too,
    /// which waits for nothing otherwise. AMD's is not awaited meanwhile.
    #[test]
    fn a_presenter_that_could_not_be_let_go_is_asked_again_later_each_time() {
        let off = Asked { frames: false, ..fsr_on() };
        let gave_up = Asked { gave_up: true, ..fsr_on() };
        for (current, asked, change) in [
            (Chain::Amd, off, Change::ToPlain),
            (Chain::Amd, gave_up, Change::ToPlain),
            (Chain::Plain, fsr_on(), Change::ToAmd),
        ] {
            let mut s = Settling { differs: 119, ..Settling::default() };
            assert_eq!(acted(current, asked, &mut s, false), (change, 1, 0), "{asked:?}");
            for wait in [120, 240, 480] {
                for n in 0..wait {
                    assert_eq!(acted(current, asked, &mut s, false), (Change::Keep, 0, 0), "{asked:?}: {n} of {wait}");
                    assert!(!s.awaited);
                }
                assert_eq!(acted(current, asked, &mut s, false), (change, 1, 0), "{asked:?} after {wait}");
            }
            // Let go at last: as after any change.
            for n in 0..960 {
                assert_eq!(acted(current, asked, &mut s, true), (Change::Keep, 0, 0), "{asked:?}: {n} of 960");
            }
            assert_eq!(acted(current, asked, &mut s, true), (change, 1, 0), "{asked:?}");
            assert_eq!(s, Settling { awaited: change == Change::ToAmd, ..Settling::default() });
        }
        // Unless what is asked changed back meanwhile: nothing is kept of it.
        let mut s = Settling { differs: 119, ..Settling::default() };
        assert_eq!(acted(Chain::Amd, off, &mut s, false), (Change::ToPlain, 1, 0));
        assert_eq!(acted(Chain::Amd, fsr_on(), &mut s, true), (Change::Keep, 0, 0));
        assert_eq!(s, Settling::default());
        // And the next time it is asked, it is at its 120th present in a row, as the first time.
        for n in 1..=119 {
            assert_eq!(acted(Chain::Amd, off, &mut s, false), (Change::Keep, 0, 0), "at {n}");
        }
        assert_eq!(acted(Chain::Amd, off, &mut s, false), (Change::ToPlain, 1, 0));
        assert_eq!((s.wait, s.refused), (120, 1));
    }

    /// A swap chain made later in the run (the window made again, a change back): AMD's only while it is wanted, and
    /// given up where presents without tearing are needed by then. (13: chosen, FSR, frames, not given up.)
    #[test]
    fn a_swap_chain_made_later_is_amds_only_while_wanted_and_never_against_tearing_or_with_bars() {
        for bits in 0..16u32 {
            let a = of(bits);
            if bits == 13 {
                assert_eq!(made_now(a, false, false), Ok(Chain::Amd));
                assert!(made_now(a, true, false).is_err_and(|why| why.contains("tearing")));
                assert_eq!(made_now(a, false, true), Err(BARS));
            } else {
                // Neither is looked at where the plain one is made anyway: nothing is given up for it.
                for (tearing_off, bars) in [(false, false), (true, false), (false, true), (true, true)] {
                    assert_eq!(made_now(a, tearing_off, bars), Ok(Chain::Plain), "{a:?}");
                }
            }
        }
        assert_eq!(made_now(fsr_on(), false, false), Ok(Chain::Amd));
        assert!(made_now(fsr_on(), true, false).is_err());
    }

    /// The rules are what the module acts on: a swap chain is made through [`made_now`] behind the one there being
    /// let go, a present's change is [`act`]'s for the swap chain that presents, what is asked is [`asks`]'s, and
    /// the swap chain that presents is said as it is made and as it goes.
    #[test]
    fn the_rules_are_the_ones_acted_on() {
        let source = include_str!("fsrsc.rs").replace("\r\n", "\n");
        let body = |from: &str, to: &str| {
            let at = source.find(&format!("fn {from}(")).expect("the function");
            &source[at..at + source[at..].find(&format!("fn {to}(")).expect("its end")]
        };
        let in_order = |body: &str, steps: &[&str]| {
            let mut from = 0;
            for step in steps {
                let at = body[from..].find(step).unwrap_or_else(|| panic!("`{step}` is missing, or out of order"));
                from += at + step.len();
            }
        };
        // AMD's swap chain that may still be there goes first, whatever is made after.
        in_order(
            body("swap_chain", "not_used"),
            &[
                "if !chosen {\n        return None;\n    }\n",
                "    let_go();\n",
                "if gave_up() {\n        return None;\n    }\n",
                "let bars = barred([desc.Width, desc.Height], crate::host::client_area(hwnd));",
                "match made_now(asked_now(), tearing_off, bars) {",
                "Ok(Chain::Amd) => {}",
                "Ok(Chain::Plain) => return None,",
                "GAVE_UP.store(true, Release);",
                "return None;",
                "match make(factory, queue, hwnd, desc) {",
            ],
        );
        in_order(
            body("asked_now", "at_boundary"),
            &[
                "match CHOSEN.get().copied() {",
                "chosen @ Some(true) => asks(\n            chosen,\n            gave_up(),\n            NOT_OFF.load(Acquire),\n            crate::dlssfg::chosen_is_fsr(),\n            &crate::dlssfg::fsr_count(),\n        ),",
                "chosen => asks(chosen, false, false, false, &Ok(0)),",
            ],
        );
        in_order(
            body("at_boundary", "swap_chain"),
            &[
                "let asked = asked_now();",
                "if !asked.chosen {",
                "return;",
                "let current = if presents() { Chain::Amd } else { Chain::Plain };",
                "GAVE_UP.store(true, Release);",
                "act(current, asked, &mut settling, not_again, || {",
                "gone = let_go();\n        gone\n    });",
            ],
        );
        // What says which swap chain presents ([`presents`]).
        in_order(body("make", "wait"), &["*held() = Some(Running {", "PRESENTS.store(true, Release);", "Ok(swap_chain)"]);
        in_order(
            body("let_go", "of"),
            &["held().take()", "turn_off(&mut r);", "wait(&mut r);", "PRESENTS.store(false, Release);", "(api.destroy)("],
        );
        // A generation that could not be turned off keeps its swap chain ([`asks`]).
        in_order(
            body("turn_off", "give_up"),
            &["if let Err(why) = off {", "std::mem::forget(context);", "NOT_OFF.store(true, Release);", "return;"],
        );
    }

    #[test]
    fn the_shown_pictures_are_the_swap_chains_own_count() {
        assert_eq!(presents_since(Some(10), Some(12)), 2);
        assert_eq!(presents_since(Some(u32::MAX), Some(1)), 2);
        assert_eq!(presents_since(None, Some(5)), 0);
        assert_eq!(presents_since(Some(5), None), 0);
        // Set back by new buffers.
        assert_eq!(presents_since(Some(500), Some(0)), 0);
    }
}
