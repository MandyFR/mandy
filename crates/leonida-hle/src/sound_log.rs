//! What the sound did in the last minute, said in one line: whether its
//! threads were late or its output went without, and what the title's mixer
//! was at when it was late (`LEONIDA_SOUND_LOG`, on by default).
//!
//! "The sound crackles" has two kinds of cause that a list of long holes does
//! not tell apart: blocks that came a little late, each a click, and a sound
//! that comes in time and is wrong (its format, its rate, its mix). So the
//! line gives both sides:
//! - **the output**: the title gives Windows a buffer each time the playback
//!   device asks (`ISpatialAudioObjectRenderStream::BeginUpdatingAudioObjects`,
//!   every 10 ms on most devices). A buffer not asked for in time is silence
//!   ([`Clock`]). None missed: what is heard is what the title mixed;
//! - **the mix**: each block the title's mixer hands to its output is counted
//!   (187.5 a second: fewer, and the output ran dry), and its samples are
//!   looked at. The title cuts what is over full scale flat, a crackle that is
//!   never late; and samples that jump more often from one block to the next
//!   than inside a block are blocks that do not follow each other, a voice
//!   decoded wrong or short ([`Heard`]);
//! - **the mixer**: the title's threads that make sound work, then `Sleep` a
//!   few milliseconds, a block of 5.3 ms at a time. A pass that took longer
//!   is counted with its share of Opus decoding, of convolution, of waits for
//!   the layer's locks and of the rest (the title's own mix and its own locks,
//!   or a processor given to another thread), as is a `Sleep` that came back
//!   late;
//! - **XMA voices** whose ring stood empty for a block or more, and those the
//!   mixer went without: it makes two blocks one behind the other when the
//!   device takes 10 ms at a time, so a ring filled a millisecond too late is
//!   a hole that no time tells. Counted by the blocks made meanwhile;
//! - **the input**: sound the title gave us late. A voice that used up its
//!   input and was given more afterwards, a stream left without a packet for
//!   three packets' time. Nothing we decode is late then: who fills the inputs
//!   is (the title's streaming, or a frame that takes long).
//!
//! The device's format and period, and the stream the title makes on it, are
//! said when it sets its output up.
//!
//! Nothing here waits, and the lines are written by a thread of its own: the
//! sound's threads only add to counts. A clock is read twice a pass and
//! around work of tens of microseconds; a lock is timed only when another
//! thread had it.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::Release, Ordering::Acquire};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{
    ISpatialAudioObjectRenderStreamBase_Vtbl, SpatialAudioObjectRenderStreamActivationParams, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::VT_BLOB;

use crate::modules::audiothreads::makes_sound;

/// `LEONIDA_SOUND_LOG`, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_SOUND_LOG"))
}

/// The title's mixer makes 256 samples at 48 kHz at a time.
const BLOCK: Duration = Duration::from_micros(5333);
/// An XMA ring empty for two of the mixer's blocks was asked and had nothing.
const XMA_HOLE: Duration = Duration::from_millis(11);
/// A convolution's blocks are 21.3 ms of sound, and they come with the
/// device's buffers, 20 or 30 ms apart: later than this is late.
const CONVOLUTION_LATE: Duration = Duration::from_millis(32);
/// Two of them in a row later than this left the output without one.
const CONVOLUTION_HOLE: Duration = Duration::from_millis(43);
/// The title keeps two packets of 20 ms given ahead of what it plays.
const PACKETS_LATE: Duration = Duration::from_millis(60);
/// A longer wait is a voice, a mixer or an output that stood, not a hole.
const STOOD: Duration = Duration::from_secs(1);
/// A `Sleep` that lasts this much longer than asked came back late (a
/// millisecond is the timer's own).
const LATE_WAKE: Duration = Duration::from_millis(2);

/// How often something was, how long in all, and the longest (microseconds).
struct Tally {
    n: AtomicU64,
    us: AtomicU64,
    longest: AtomicU64,
}

impl Tally {
    const NEW: Tally = Tally { n: AtomicU64::new(0), us: AtomicU64::new(0), longest: AtomicU64::new(0) };

    /// Whether this one is the longest.
    fn add(&self, time: Duration) -> bool {
        let us = time.as_micros() as u64;
        self.n.fetch_add(1, Relaxed);
        self.us.fetch_add(us, Relaxed);
        self.longest.fetch_max(us, Relaxed) < us
    }

    fn take(&self) -> Taken {
        let ms = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / 1000.0;
        Taken { n: self.n.swap(0, Relaxed), ms: ms(&self.us), longest_ms: ms(&self.longest) }
    }
}

struct Taken {
    n: u64,
    ms: f64,
    longest_ms: f64,
}

static XMA_SHORT: Tally = Tally::NEW;
/// Rings filled again after the mixer had made a whole block without.
static XMA_WITHOUT: Tally = Tally::NEW;
static XMA_FILLED: AtomicU64 = AtomicU64::new(0);
/// XMA voices given more input once theirs was used up; Opus streams given a
/// packet long after the one before.
static XMA_STARVED: Tally = Tally::NEW;
static OPUS_STARVED: Tally = Tally::NEW;
static CONVOLUTIONS_LATE: Tally = Tally::NEW;
static PASSES: Tally = Tally::NEW;
static LONG_PASSES: Tally = Tally::NEW;
/// Of the longest pass: Opus, convolution, the layer's locks.
static LONGEST_PARTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static LATE_WAKES: Tally = Tally::NEW;
static OPUS: Tally = Tally::NEW;
/// Packets decoded on threads of ours, each from the title's call to its result.
static OPUS_BESIDE: Tally = Tally::NEW;
static CONVOLUTION: Tally = Tally::NEW;
static LOCKS: [Tally; WAITS.len()] = [const { Tally::NEW }; WAITS.len()];
static BUFFERS: AtomicU64 = AtomicU64::new(0);
static BUFFERS_REFUSED: AtomicU64 = AtomicU64::new(0);
static BUFFERS_MISSED: AtomicU64 = AtomicU64::new(0);
static BUFFER_GAPS: Tally = Tally::NEW;
/// Holes since the start and the longest: of XMA voices, of the mixer.
static XMA_HOLES: Tally = Tally::NEW;
static MIXER_HOLES: Tally = Tally::NEW;

/// What a title thread that makes sound waited for: a lock of the layer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    /// The audio heap's (allocations, addresses, notification words).
    Heap,
    /// An XMA voice's, which its decoder holds for a block.
    Voice,
    /// An XMA voice's ring.
    Ring,
    /// The coprocessor object's.
    Coprocessor,
    /// The Opus decoder's queue.
    Opus,
}

const WAITS: [&str; 5] = ["audio heap", "XMA voice", "XMA ring", "coprocessor", "Opus queue"];

/// What a mixer's pass was at so far, in microseconds.
#[derive(Clone, Copy)]
struct Pass {
    began: Option<Instant>,
    parts: [u64; 3],
}

const NO_PASS: Pass = Pass { began: None, parts: [0; 3] };
const OPUS_PART: usize = 0;
const CONVOLUTION_PART: usize = 1;
const LOCK_PART: usize = 2;

thread_local! {
    static PASS: Cell<Pass> = const { Cell::new(NO_PASS) };
}

fn part(of: usize, time: Duration) {
    let mut pass = PASS.get();
    pass.parts[of] += time.as_micros() as u64;
    PASS.set(pass);
}

fn timed<T>(tally: &Tally, of: usize, work: impl FnOnce() -> T) -> T {
    if !on() {
        return work();
    }
    let began = Instant::now();
    let done = work();
    let time = began.elapsed();
    tally.add(time);
    part(of, time);
    done
}

/// Decodes Opus in a title thread's own call.
pub(crate) fn opus<T>(work: impl FnOnce() -> T) -> T {
    timed(&OPUS, OPUS_PART, work)
}

/// A command given to the Opus decoder's threads at `sent` is done.
pub(crate) fn opus_beside(sent: Instant) {
    if on() {
        OPUS_BESIDE.add(sent.elapsed());
    }
}

/// Runs a convolution in a title thread's own call.
pub(crate) fn convolution<T>(work: impl FnOnce() -> T) -> T {
    timed(&CONVOLUTION, CONVOLUTION_PART, work)
}

/// Takes a lock of the layer's that title threads take too: a wait for it is
/// timed on a thread that makes sound.
pub(crate) fn lock<T>(m: &Mutex<T>, what: Wait) -> MutexGuard<'_, T> {
    match m.try_lock() {
        Ok(guard) => return guard,
        Err(TryLockError::Poisoned(e)) => return e.into_inner(),
        Err(TryLockError::WouldBlock) => {}
    }
    let began = (makes_sound() && on()).then(Instant::now);
    let guard = m.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(began) = began {
        let time = began.elapsed();
        LOCKS[what as usize].add(time);
        part(LOCK_PART, time);
    }
    guard
}

/// The title's `Sleep(ms)`, made by `sleep`: on a thread that makes sound it
/// ends a pass and begins the next.
#[inline]
pub(crate) fn title_sleep(ms: u32, sleep: impl FnOnce()) {
    if !makes_sound() || !on() {
        return sleep();
    }
    let slept = Instant::now();
    pass_ends(PASS.get(), slept);
    sleep();
    let woken = Instant::now();
    let late = (woken - slept).saturating_sub(Duration::from_millis(ms.into()));
    if (1..=20).contains(&ms) && (LATE_WAKE..STOOD).contains(&late) {
        LATE_WAKES.add(late);
    }
    PASS.set(Pass { began: Some(woken), ..NO_PASS });
}

fn pass_ends(pass: Pass, now: Instant) {
    let Some(time) = pass.began.map(|began| now.saturating_duration_since(began)).filter(|&t| t < STOOD) else {
        return;
    };
    PASSES.add(time);
    if time >= BLOCK && LONG_PASSES.add(time) {
        for (kept, part) in LONGEST_PARTS.iter().zip(pass.parts) {
            kept.store(part, Relaxed);
        }
    }
}

fn between(waited: Duration, least: Duration) -> bool {
    (least..STOOD).contains(&waited)
}

/// When a voice's ring was read empty, and the mixer's blocks made till then.
#[derive(Clone, Copy)]
pub(crate) struct Emptied {
    at: Instant,
    blocks: u64,
}

impl Emptied {
    pub(crate) fn now() -> Self {
        Emptied { at: Instant::now(), blocks: MIXED.load(Relaxed) }
    }
}

/// Blocks the title's mixer has handed to its output ([`mixed`]).
static MIXED: AtomicU64 = AtomicU64::new(0);

/// Whether a voice read empty when `then` blocks were made went without at
/// `now` of them. The block it was read for ends first, and the voice may be
/// served before its turn in the next: only a second end is sure.
fn went_without(then: u64, now: u64) -> bool {
    now.wrapping_sub(then) >= 2
}

/// An XMA voice's ring, read empty at `emptied`, has a block again.
pub(crate) fn xma_gap(emptied: Emptied) {
    let waited = emptied.at.elapsed();
    XMA_FILLED.fetch_add(1, Relaxed);
    if waited < STOOD && went_without(emptied.blocks, MIXED.load(Relaxed)) {
        XMA_WITHOUT.add(waited);
    }
    if between(waited, BLOCK) {
        XMA_SHORT.add(waited);
    }
    if between(waited, XMA_HOLE) {
        XMA_HOLES.add(waited);
    }
}

/// An XMA voice that had used up its input at `ended` has more.
pub(crate) fn xma_fed(ended: Instant) {
    let waited = ended.elapsed();
    if waited < STOOD {
        XMA_STARVED.add(waited);
    }
}

/// The title gives the Opus stream `stream` a packet, or (`begins`) starts it
/// anew.
pub(crate) fn opus_fed(stream: usize, begins: bool) {
    static LAST: [AtomicU64; 256] = [const { AtomicU64::new(0) }; 256];
    if let (true, Some(last)) = (on(), LAST.get(stream)) {
        let now = now_us();
        if let Some(waited) = packet_gap(last.swap(if begins { 0 } else { now }, Relaxed), now, begins) {
            OPUS_STARVED.add(waited);
        }
    }
}

/// The time between a stream's packet and the one before it at `last` (0:
/// none), if it left the stream without.
fn packet_gap(last: u64, now: u64, begins: bool) -> Option<Duration> {
    let waited = Duration::from_micros(now.saturating_sub(last));
    (last != 0 && !begins && between(waited, PACKETS_LATE)).then_some(waited)
}

/// A convolution stream's block comes, the one before it at `last`. The
/// streams of one mix are late together: counted once.
pub(crate) fn mixer_gap(last: Instant) {
    static COUNTED: AtomicU64 = AtomicU64::new(0);
    let waited = last.elapsed();
    if !between(waited, CONVOLUTION_LATE) || !apart(&COUNTED, now_us()) {
        return;
    }
    CONVOLUTIONS_LATE.add(waited);
    if between(waited, CONVOLUTION_HOLE) {
        MIXER_HOLES.add(waited);
    }
}

/// Whether `now` is later than what was `counted` last by more than the
/// streams of one mix are apart; it is the last then.
fn apart(counted: &AtomicU64, now: u64) -> bool {
    const ONE_MIX_US: u64 = 15_000;
    let last = counted.swap(now, Relaxed);
    last == 0 || now.saturating_sub(last) > ONE_MIX_US
}

/// Microseconds since the first call; never 0.
fn now_us() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

/// When an output's buffers are due, told by when they are asked for: the
/// device asks once a period, and a title that comes too late finds the next
/// one, so buffers fall behind the time by one period for each it missed. An
/// early or late turn that is made up for is no miss.
#[derive(Clone, Copy)]
struct Clock {
    /// When buffer 0 would have been asked for at the earliest.
    origin: f64,
    count: u64,
    last: f64,
}

impl Clock {
    fn new(now: f64) -> Self {
        Clock { origin: now, count: 0, last: now }
    }

    /// A buffer of `period` microseconds is asked for at `now`, `ahead` of them
    /// being kept: how many were missed before it, and the time since the one
    /// before.
    fn asked(&mut self, now: f64, period: f64, ahead: f64) -> (u64, f64) {
        let gap = now - self.last;
        if gap >= STOOD.as_micros() as f64 {
            *self = Clock::new(now);
            return (0, 0.0);
        }
        self.last = now;
        self.count += 1;
        // The device's clock and the processor's differ by some millionths: a
        // little more than that is let go.
        self.origin += gap / 5000.0;
        let due = now - self.count as f64 * period;
        self.origin = self.origin.min(due);
        // A missed one makes the next late by a whole period, give or take the
        // time of a wake.
        let missed = ((due - self.origin) / period - ahead + 0.1).floor().max(0.0) as u64;
        self.count += missed;
        (missed, gap)
    }
}

/// The streams the title made last (one, and another after a change of
/// device): address, samples a second, clock.
struct Output {
    stream: AtomicUsize,
    rate: AtomicU64,
    clock: Mutex<Option<Clock>>,
}

static OUTPUTS: [Output; 4] =
    [const { Output { stream: AtomicUsize::new(0), rate: AtomicU64::new(0), clock: Mutex::new(None) } }; 4];
static MADE: AtomicUsize = AtomicUsize::new(0);

const BEGIN: usize = offset_of!(ISpatialAudioObjectRenderStreamBase_Vtbl, BeginUpdatingAudioObjects) / size_of::<usize>();

type Begin = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32;

/// The slots of streams' method tables that lead to [`begin`], and what was in
/// them: read without a lock on the thread that feeds the device.
static BEGINS: [(AtomicUsize, AtomicUsize); 4] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 4];

fn begin_before(at: usize) -> Option<usize> {
    BEGINS.iter().find(|b| b.0.load(Acquire) == at).map(|b| b.1.load(Relaxed))
}

/// The stream the title made on its playback device, with the parameters it
/// asked for it with: said, and its buffers counted from now on.
///
/// # Safety
/// `stream` is a live `ISpatialAudioObjectRenderStream` just made, and
/// `params` null or its activation's parameters.
pub(crate) unsafe fn stream_made(stream: *mut c_void, params: *const PROPVARIANT) {
    if !on() {
        return;
    }
    // SAFETY: the caller's parameters.
    let asked = unsafe { stream_params(params) };
    let rate = asked.map_or(48_000, |a| a.0);
    let made = MADE.fetch_add(1, Relaxed);
    let output = &OUTPUTS[made % OUTPUTS.len()];
    *output.clock.lock().unwrap_or_else(PoisonError::into_inner) = None;
    output.rate.store(u64::from(rate), Relaxed);
    output.stream.store(stream as usize, Release);
    // SAFETY: a live COM object of this interface.
    let counted = unsafe {
        let at = crate::rear_speakers::slot(stream, BEGIN);
        begin_before(at as usize).is_some()
            || match BEGINS.iter().find(|b| b.0.load(Acquire) == 0) {
                Some(free) => {
                    // Known before a call can come through the slot.
                    free.1.store(at.read_volatile(), Relaxed);
                    free.0.store(at as usize, Release);
                    crate::rear_speakers::hook(at, begin as Begin as usize)
                }
                None => false,
            }
    };
    let (rate, objects, dynamic, category) = asked.unwrap_or_default();
    tracing::info!(
        stream = made + 1,
        rate,
        objects = format_args!("{objects:#x}"),
        dynamic,
        category,
        counted,
        "audio: the title's output stream"
    );
    start();
}

/// Of an activation's parameters: samples a second, the static objects' mask,
/// the most dynamic objects, the stream's category.
///
/// # Safety
/// `params` is null or an activation's parameters.
unsafe fn stream_params(params: *const PROPVARIANT) -> Option<(u32, i32, u32, i32)> {
    // SAFETY: a `VT_BLOB` points at `cbSize` bytes, those of the parameters if they are as many; the format they
    // name is the caller's for the time of the call.
    unsafe {
        let inner = &*params.as_ref()?.Anonymous.Anonymous;
        let blob = (inner.vt == VT_BLOB).then_some(inner.Anonymous.blob)?;
        if blob.pBlobData.is_null() || (blob.cbSize as usize) < size_of::<SpatialAudioObjectRenderStreamActivationParams>() {
            return None;
        }
        let at = blob.pBlobData.cast::<SpatialAudioObjectRenderStreamActivationParams>();
        let format: *const WAVEFORMATEX = std::ptr::addr_of!((*at).ObjectFormat).read_unaligned();
        let rate = if format.is_null() { 0 } else { std::ptr::addr_of!((*format).nSamplesPerSec).read_unaligned() };
        Some((
            rate,
            std::ptr::addr_of!((*at).StaticObjectTypeMask).read_unaligned().0,
            std::ptr::addr_of!((*at).MaxDynamicObjectCount).read_unaligned(),
            std::ptr::addr_of!((*at).Category).read_unaligned().0,
        ))
    }
}

/// The title asks the device for a buffer to fill.
unsafe extern "system" fn begin(this: *mut c_void, dynamic: *mut u32, frames: *mut u32) -> i32 {
    // SAFETY: only a render stream's slot leads here, so these are its method's arguments, handed on; `frames` is
    // read after the call that writes it.
    unsafe {
        let Some(to) = begin_before(crate::rear_speakers::slot(this, BEGIN) as usize) else {
            return 0x8000_4005_u32 as i32;
        };
        let hr = std::mem::transmute::<usize, Begin>(to)(this, dynamic, frames);
        buffer_asked(this as usize, hr, if hr >= 0 && !frames.is_null() { frames.read_unaligned() } else { 0 });
        hr
    }
}

fn buffer_asked(stream: usize, hr: i32, frames: u32) {
    if hr < 0 {
        BUFFERS_REFUSED.fetch_add(1, Relaxed);
        return;
    }
    let Some(output) = OUTPUTS.iter().find(|o| o.stream.load(Acquire) == stream) else { return };
    let rate = output.rate.load(Relaxed);
    if frames == 0 || rate == 0 {
        return;
    }
    // One thread feeds a stream: never contended.
    let Ok(mut clock) = output.clock.try_lock() else { return };
    let (now, period) = (now_us() as f64, f64::from(frames) * 1e6 / rate as f64);
    let (missed, gap) = clock.get_or_insert_with(|| Clock::new(now - period)).asked(now, period, 0.0);
    BUFFERS.fetch_add(1, Relaxed);
    BUFFERS_MISSED.fetch_add(missed, Relaxed);
    BUFFER_GAPS.add(Duration::from_micros(gap as u64));
}

/// Starts the thread that writes the lines, once.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if !on() {
        return;
    }
    ONCE.call_once(|| {
        let made = std::thread::Builder::new().name("leonida-sound-log".into()).spawn(|| {
            let mut minute = Instant::now();
            let mut holes = 0;
            loop {
                std::thread::sleep(Duration::from_secs(5));
                say_holes(&mut holes);
                if minute.elapsed() >= Duration::from_secs(60) {
                    let seconds = minute.elapsed().as_secs_f64();
                    say_mix(seconds);
                    say_minute(seconds);
                    minute = Instant::now();
                }
            }
        });
        if let Err(error) = made {
            tracing::warn!(%error, "audio: no thread for the sound's log");
        }
    });
}

/// What the blocks of a minute had in them.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Heard {
    samples: u64,
    /// Over full scale: the title cuts them flat.
    over: u64,
    /// The loudest, as a share of full scale.
    peak: f32,
    /// Steps of [`JUMP`] or more from one sample to the next: inside a block,
    /// and from a block's last to the next one's first.
    inside: u64,
    edges: u64,
}

/// A step a sound does take now and then: how often is compared, not whether.
const JUMP: f32 = 0.08;

impl Heard {
    /// Adds a block of one channel, whose last sample before it was `last`;
    /// gives its own last one.
    fn block(&mut self, block: &[f32], last: f32) -> f32 {
        let (mut peak, mut over, mut inside) = (self.peak, 0u32, 0u32);
        for &sample in block {
            let size = sample.abs();
            peak = peak.max(size);
            over += u32::from(size > 1.0);
        }
        for pair in block.windows(2) {
            inside += u32::from((pair[1] - pair[0]).abs() >= JUMP);
        }
        let (Some(&first), Some(&end)) = (block.first(), block.last()) else { return last };
        self.samples += block.len() as u64;
        self.peak = peak;
        self.over += u64::from(over);
        self.inside += u64::from(inside);
        self.edges += u64::from((first - last).abs() >= JUMP);
        end
    }
}

/// Of the title's mix: what it had in it since the last line, the last sample
/// of its first two channels, when its blocks are due. The thread that mixes
/// has it but for the moment the line is made.
struct Mix {
    heard: Heard,
    last: [f32; 2],
    clock: Option<Clock>,
    blocks: u64,
    short: u64,
}

static MIX: Mutex<Mix> =
    Mutex::new(Mix { heard: Heard { samples: 0, over: 0, peak: 0.0, inside: 0, edges: 0 }, last: [0.0; 2], clock: None, blocks: 0, short: 0 });

/// The mixer's block: samples a channel, and how long they last.
const BLOCK_SAMPLES: usize = 256;
const BLOCK_US: f64 = 256e6 / 48_000.0;
/// The blocks the title keeps ahead of its output (its ring holds four, and it
/// starts with three).
const BLOCKS_AHEAD: f64 = 3.0;

/// Entered where the title's mixer hands a block to its output
/// (`leonida_game::hooks::AudioMixUnlock::mix`): `rcx` its stream manager,
/// `rdx` the blocks, the first output's mix group after two counts.
///
/// # Safety
/// As the hook calls it: the title's own arguments, alive during the call.
unsafe extern "C" fn mixed(regs: *mut leonida_loader::callhook::Regs) {
    // SAFETY: the thunk's saved registers; the function reads these fields itself next, on this thread.
    let blocks = unsafe {
        let params = (*regs).rdx as *const usize;
        if params.is_null() {
            return;
        }
        mix_blocks(params.add(1).read_unaligned())
    };
    MIXED.fetch_add(1, Relaxed);
    // Held by another only while the minute's line takes it.
    let Ok(mut mix) = MIX.try_lock() else { return };
    let mix = &mut *mix;
    let now = now_us() as f64;
    mix.blocks += 1;
    mix.short += mix.clock.get_or_insert_with(|| Clock::new(now - BLOCK_US)).asked(now, BLOCK_US, BLOCKS_AHEAD).0;
    for (channel, block) in blocks.into_iter().enumerate() {
        if let Some(block) = block {
            mix.last[channel] = mix.heard.block(block, mix.last[channel]);
        }
    }
}

/// The blocks of the first two channels of the mix group at `group` (0: none,
/// the title gives its output silence, as for a group without a buffer).
///
/// # Safety
/// `group` is 0 or a mix group of the title's, not changed meanwhile.
unsafe fn mix_blocks<'a>(group: usize) -> [Option<&'a [f32]>; 2] {
    // In a mix group: each channel's buffer by number (none: 0xffff) and by address, a block each, and how many
    // channels (as `modules::gameinput::haptics` has them).
    const NUMBERS: usize = 0x628;
    const BUFFERS: usize = 0x670;
    const CHANNELS: usize = 0x7d0;
    if group == 0 {
        return [None; 2];
    }
    // SAFETY: the caller's group; a buffer it has is a block, aligned for the title's own loads of 32 bytes.
    unsafe {
        let channels = ((group + CHANNELS) as *const u32).read_unaligned() as usize;
        std::array::from_fn(|channel| {
            if channel >= channels || ((group + NUMBERS) as *const u16).add(channel).read_unaligned() == u16::MAX {
                return None;
            }
            let buffer = ((group + BUFFERS) as *const *const f32).add(channel).read_unaligned();
            (!buffer.is_null() && buffer.is_aligned()).then(|| std::slice::from_raw_parts(buffer, BLOCK_SAMPLES))
        })
    }
}

/// Has the blocks of the title's mixer looked at ([`mixed`]).
///
/// # Safety
/// `base` is the mapped image `mix` is of, and no title code runs yet.
pub unsafe fn watch_mix(base: usize, mix: &leonida_game::hooks::Function) -> bool {
    if !on() {
        return false;
    }
    // SAFETY: the caller's.
    match unsafe { leonida_loader::callhook::hook_entry(base + mix.rva, &mix.entry, mixed) } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("audio: the title's mix at title+{:#x} is not watched: {e}", mix.rva);
            false
        }
    }
}

fn say_mix(seconds: f64) {
    let (heard, blocks, short) = {
        let mut mix = MIX.lock().unwrap_or_else(PoisonError::into_inner);
        (std::mem::take(&mut mix.heard), std::mem::take(&mut mix.blocks), std::mem::take(&mut mix.short))
    };
    if blocks == 0 || heard.samples == 0 {
        return;
    }
    let edges = heard.samples / BLOCK_SAMPLES as u64;
    // Of ten thousand steps, those that jump.
    let share = |jumps: u64, steps: u64| jumps as f64 * 1e4 / steps.max(1) as f64;
    tracing::info!(
        "audio: the mix, the last {seconds:.0} s: {blocks} blocks (of {:.0}), {short} short at the output; the loudest \
         sample {:.2} of full scale, {} over it and cut flat ({:.3} %); steps of {JUMP} or more, of ten thousand: \
         {:.1} inside blocks, {:.1} from a block to the next (LEONIDA_SOUND_LOG)",
        seconds * 1e6 / BLOCK_US,
        heard.peak,
        heard.over,
        heard.over as f64 * 100.0 / heard.samples as f64,
        share(heard.inside, heard.samples - edges),
        share(heard.edges, edges),
    );
}

/// The holes since the start, when their number has doubled since last said.
fn say_holes(said: &mut u64) {
    let read = |t: &Tally| (t.n.load(Relaxed), t.longest.load(Relaxed) as f64 / 1000.0);
    let ((xma_voices, xma_longest_ms), (mixer_late, mixer_longest_ms)) = (read(&XMA_HOLES), read(&MIXER_HOLES));
    let holes = xma_voices + mixer_late;
    if holes == 0 || holes < *said * 2 {
        return;
    }
    *said = holes;
    tracing::info!(xma_voices, xma_longest_ms, mixer_late, mixer_longest_ms, "audio: holes in the sound so far");
}

fn say_minute(seconds: f64) {
    let (buffers, missed, refused) =
        (BUFFERS.swap(0, Relaxed), BUFFERS_MISSED.swap(0, Relaxed), BUFFERS_REFUSED.swap(0, Relaxed));
    let gaps = BUFFER_GAPS.take();
    let (passes, long, wakes) = (PASSES.take(), LONG_PASSES.take(), LATE_WAKES.take());
    let parts = LONGEST_PARTS.each_ref().map(|p| p.swap(0, Relaxed) as f64 / 1000.0);
    let (opus, convolution, short, late) = (OPUS.take(), CONVOLUTION.take(), XMA_SHORT.take(), CONVOLUTIONS_LATE.take());
    let (without, filled) = (XMA_WITHOUT.take(), XMA_FILLED.swap(0, Relaxed));
    let (xma_starved, opus_starved) = (XMA_STARVED.take(), OPUS_STARVED.take());
    let beside = OPUS_BESIDE.take();
    let locks: Vec<String> = LOCKS
        .iter()
        .zip(WAITS)
        .filter_map(|(tally, name)| {
            let t = tally.take();
            (t.n > 0).then(|| format!("{name} {} ({:.1} ms, the longest {:.2})", t.n, t.ms, t.longest_ms))
        })
        .collect();
    if buffers + refused + passes.n == 0 {
        return;
    }
    let rest = (long.longest_ms - parts.iter().sum::<f64>()).max(0.0);
    tracing::info!(
        "audio: the last {seconds:.0} s: output buffers {buffers}, missed {missed}, refused {refused}, the longest time \
         between two {:.1} ms; mixer passes {} ({:.1} ms a second), over a block's 5.3 ms {} (the longest {:.1} ms: Opus \
         {:.1}, convolution {:.1}, our locks {:.1}, the rest {rest:.1}), woken 2 ms late or more {} (the longest {:.1}); \
         on its threads a second, Opus {:.1} ms, convolution {:.1} ms; Opus packets beside them {} (the longest from the \
         title's call to its result {:.1} ms); waits for our locks: {}; convolution blocks late \
         {} (the longest {:.1} ms); XMA rings read empty {filled}, \
         of which the mixer made a block without {} (the longest {:.1} ms), empty for 5.3 ms or more {} (the longest \
         {:.1} ms); input the title gave late: XMA voices {} (the longest {:.1} ms), Opus streams {} (the longest {:.1} ms) (LEONIDA_SOUND_LOG)",
        gaps.longest_ms,
        passes.n,
        passes.ms / seconds,
        long.n,
        long.longest_ms,
        parts[OPUS_PART],
        parts[CONVOLUTION_PART],
        parts[LOCK_PART],
        wakes.n,
        wakes.longest_ms,
        opus.ms / seconds,
        convolution.ms / seconds,
        beside.n,
        beside.longest_ms,
        if locks.is_empty() { "none".to_owned() } else { locks.join(", ") },
        late.n,
        late.longest_ms,
        without.n,
        without.longest_ms,
        short.n,
        short.longest_ms,
        xma_starved.n,
        xma_starved.longest_ms,
        opus_starved.n,
        opus_starved.longest_ms,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_is_longer_than_two_blocks_and_shorter_than_a_stand() {
        let ms = Duration::from_millis;
        assert!(!between(ms(5), BLOCK) && between(ms(6), BLOCK));
        assert!(!between(ms(10), XMA_HOLE) && between(ms(11), XMA_HOLE));
        assert!(!between(ms(30), CONVOLUTION_LATE) && between(ms(33), CONVOLUTION_LATE));
        assert!(!between(ms(42), CONVOLUTION_HOLE) && between(ms(90), CONVOLUTION_HOLE));
        assert!(!between(STOOD, XMA_HOLE) && !between(ms(5000), CONVOLUTION_HOLE));
    }

    #[test]
    fn a_tally_counts_with_the_longest_and_begins_again() {
        let tally = Tally::NEW;
        assert!(tally.add(Duration::from_millis(20)));
        assert!(tally.add(Duration::from_millis(90)));
        assert!(!tally.add(Duration::from_millis(30)));
        let taken = tally.take();
        assert_eq!((taken.n, taken.ms, taken.longest_ms), (3, 140.0, 90.0));
        assert_eq!(tally.take().n, 0);
    }

    #[test]
    fn the_streams_of_one_mix_are_late_once() {
        let counted = AtomicU64::new(0);
        // Eight streams of a mix, half a millisecond apart, then the next mix's.
        let times = (0..8).map(|i| 1000 + i * 500).chain([26_000, 26_400]);
        assert_eq!(times.filter(|&t| apart(&counted, t)).count(), 2);
    }

    #[test]
    fn a_voice_goes_without_once_the_mixer_has_ended_a_second_block() {
        // Read during block 7, whose end makes 7; filled in it, before its turn in 8, after 8 has ended.
        assert_eq!([6, 7, 8, 9].map(|now| went_without(6, now)), [false, false, true, true]);
    }

    #[test]
    fn a_stream_is_without_a_packet_only_between_two_of_the_same_run() {
        let ms = Duration::from_millis;
        // Two packets at a time, 40 ms apart; then one 65 ms late; then a stop.
        assert_eq!(packet_gap(1_000, 41_000, false), None);
        assert_eq!(packet_gap(1_000, 66_000, false), Some(ms(65)));
        assert_eq!(packet_gap(1_000, 1_001_000, false), None);
        // The first of a run, and one begun anew.
        assert_eq!([packet_gap(0, 66_000, false), packet_gap(1_000, 66_000, true)], [None, None]);
    }

    const PERIOD: f64 = 10_000.0;

    #[test]
    fn buffers_in_time_or_made_up_for_are_not_missed() {
        let mut clock = Clock::new(0.0);
        // Turns up to 6 ms late, each after one in time.
        let missed: u64 = (1..6000).map(|i| clock.asked(f64::from(i) * PERIOD + f64::from(i % 3) * 3000.0, PERIOD, 0.0).0).sum();
        assert_eq!(missed, 0);
        // A device whose clock is 100 millionths slower than ours, ten minutes long.
        let mut clock = Clock::new(0.0);
        let missed: u64 = (1..60_000).map(|i| clock.asked(f64::from(i) * PERIOD * 1.0001, PERIOD, 0.0).0).sum();
        assert_eq!(missed, 0);
    }

    #[test]
    fn a_turn_a_period_late_misses_one_buffer_and_a_stand_none() {
        let mut clock = Clock::new(0.0);
        let mut now = 0.0;
        let mut ask = |after: f64| {
            now += after;
            clock.asked(now, PERIOD, 0.0).0
        };
        assert_eq!((1..100).map(|_| ask(PERIOD)).sum::<u64>(), 0);
        assert_eq!(ask(2.0 * PERIOD), 1);
        assert_eq!(ask(1.95 * PERIOD), 1, "the wake before it a little late");
        assert_eq!(ask(1.05 * PERIOD), 0);
        assert_eq!((1..100).map(|_| ask(PERIOD)).sum::<u64>(), 0, "said once");
        assert_eq!(ask(5.0 * PERIOD), 4);
        assert_eq!(ask(3_000_000.0), 0, "stopped, and begun again");
        assert_eq!((1..100).map(|_| ask(PERIOD)).sum::<u64>(), 0);
    }

    /// Blocks made two at a time every other turn, four ahead at most: short
    /// only once they are late by more than what is kept ahead.
    #[test]
    fn a_mixer_three_blocks_ahead_is_short_once_they_are_used_up() {
        let mut clock = Clock::new(-BLOCK_US);
        let mut short = 0;
        let mut ask = |now: f64| short += clock.asked(now, BLOCK_US, BLOCKS_AHEAD).0;
        // The three it starts with, then two every 10.7 ms.
        (0..3).for_each(|_| ask(0.0));
        (1..500).for_each(|i| (0..2).for_each(|_| ask(f64::from(i) * 2.0 * BLOCK_US)));
        let now = 499.0 * 2.0 * BLOCK_US;
        // Two blocks late, made up for.
        (0..4).for_each(|_| ask(now + 4.0 * BLOCK_US));
        assert_eq!(short, 0);
        let mut ask = |now: f64| short += clock.asked(now, BLOCK_US, BLOCKS_AHEAD).0;
        // Eight later than due: more than three.
        ask(now + 14.0 * BLOCK_US);
        assert!((5..=8).contains(&short), "{short}");
    }

    #[test]
    fn a_mix_groups_blocks_are_those_it_has_a_buffer_for() {
        let (left, right) = (vec![0.25f32; BLOCK_SAMPLES], vec![-0.5f32; BLOCK_SAMPLES]);
        let mut group = vec![0u64; 0x820 / 8];
        let at = group.as_mut_ptr().cast::<u8>();
        let put = |channels: u32, numbers: [u16; 2]| {
            // SAFETY: offsets inside the group made above.
            unsafe {
                at.add(0x628).cast::<[u16; 2]>().write_unaligned(numbers);
                at.add(0x670).cast::<[*const f32; 2]>().write_unaligned([left.as_ptr(), right.as_ptr()]);
                at.add(0x7d0).cast::<u32>().write_unaligned(channels);
            }
        };
        // SAFETY: 0, or the group made above.
        let first = |group: usize| unsafe { mix_blocks(group) }.map(|block| block.map(|b| (b.len(), b[0])));
        put(2, [3, 4]);
        assert_eq!(first(at as usize), [Some((256, 0.25)), Some((256, -0.5))]);
        put(1, [3, 4]);
        assert_eq!(first(at as usize), [Some((256, 0.25)), None]);
        put(2, [u16::MAX, 4]);
        assert_eq!(first(at as usize), [None, Some((256, -0.5))]);
        assert_eq!(first(0), [None; 2]);
    }

    #[test]
    fn a_mix_cut_flat_and_blocks_that_do_not_follow_are_told_apart() {
        // A tone of 200 Hz, block after block.
        let tone = |loud: f32, broken: bool| {
            let (mut heard, mut last) = (Heard::default(), 0.0);
            for b in 0..200usize {
                let from = b * BLOCK_SAMPLES + if broken { b * 97 } else { 0 };
                let block: Vec<f32> =
                    (from..from + BLOCK_SAMPLES).map(|i| (i as f32 * 200.0 * std::f32::consts::TAU / 48_000.0).sin() * loud).collect();
                last = heard.block(&block, last);
            }
            heard
        };
        let sound = tone(0.8, false);
        assert_eq!((sound.samples, sound.over, sound.inside, sound.edges), (51_200, 0, 0, 0));
        assert!((sound.peak - 0.8).abs() < 0.01);
        let loud = tone(1.5, false);
        assert!(loud.over > 10_000 && loud.inside == 0 && loud.edges == 0, "{loud:?}");
        let broken = tone(0.8, true);
        assert!(broken.over == 0 && broken.inside == 0 && broken.edges > 100, "{broken:?}");
        assert_eq!(Heard::default().block(&[], 0.5), 0.5);
    }

    #[test]
    fn a_wait_for_a_lock_is_timed_on_a_thread_that_makes_sound() {
        let m = Mutex::new(0);
        let waited = |sound: bool| {
            std::thread::scope(|s| {
                let held = m.lock().unwrap();
                let (ready, go) = std::sync::mpsc::channel();
                let waiter = s.spawn({
                    let m = &m;
                    move || {
                        if sound {
                            crate::modules::audiothreads::make_sound_here();
                        }
                        ready.send(()).unwrap();
                        drop(lock(m, Wait::Opus));
                        PASS.get().parts[LOCK_PART]
                    }
                });
                go.recv().unwrap();
                std::thread::sleep(Duration::from_millis(20));
                drop(held);
                waiter.join().unwrap()
            })
        };
        assert_eq!(waited(false), 0);
        assert!(waited(true) > 0);
    }

    /// The whole way through a stand-in stream, called by its method table as the title does.
    #[test]
    fn a_stream_s_buffers_are_counted_through_its_method_table() {
        unsafe extern "system" fn begins(_: *mut c_void, dynamic: *mut u32, frames: *mut u32) -> i32 {
            // SAFETY: the test's own variables.
            unsafe {
                dynamic.write(0);
                frames.write(480);
            }
            0
        }
        let mut table = vec![0usize; BEGIN + 1];
        table[BEGIN] = begins as Begin as usize;
        let object = [table.as_mut_ptr() as usize];
        let stream = object.as_ptr() as *mut c_void;
        // SAFETY: a stand-in object whose table has the slot.
        unsafe { stream_made(stream, std::ptr::null()) };
        let before = BUFFERS.load(Relaxed);
        let (mut dynamic, mut frames) = (7, 0);
        for _ in 0..3 {
            // SAFETY: the slot holds a function of this signature.
            let hr = unsafe {
                let begin: Begin = std::mem::transmute(crate::rear_speakers::slot(stream, BEGIN).read());
                begin(stream, &mut dynamic, &mut frames)
            };
            assert_eq!((hr, dynamic, frames), (0, 0, 480), "the device's own answer");
        }
        assert!(BUFFERS.load(Relaxed) >= before + 3);
    }

    /// This machine's own playback device, in silence, through the hooks the
    /// title goes through: a buffer a period, and those a turn 80 ms late misses.
    #[test]
    #[ignore = "opens the default playback device for two seconds, in silence"]
    fn a_real_output_s_buffers_are_counted() {
        use std::mem::ManuallyDrop;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Media::Audio::{
            AudioObjectType, AudioObjectType_FrontLeft, AudioObjectType_FrontRight, IMMDeviceEnumerator, ISpatialAudioClient,
            ISpatialAudioObjectRenderStream, MMDeviceEnumerator, eConsole, eRender,
        };
        use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        use windows::core::Interface;
        use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

        // SAFETY: documented calls, on objects that live to the end of the test.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
            crate::rear_speakers::watch(device.as_raw());
            let (name, kind) = crate::spatial_fallback::name_and_kind(&device);
            assert!(name.is_some_and(|name| !name.is_empty()), "the log names it");
            println!("the device's kind: {kind}");
            let client: ISpatialAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
            let format = client.GetSupportedAudioObjectFormatEnumerator().unwrap().GetFormat(0).unwrap();
            let rate = f64::from((*format).nSamplesPerSec);
            let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            let kinds = [AudioObjectType_FrontLeft, AudioObjectType_FrontRight];
            let mut asked = SpatialAudioObjectRenderStreamActivationParams::default();
            asked.ObjectFormat = format;
            asked.StaticObjectTypeMask = AudioObjectType(kinds[0].0 | kinds[1].0);
            asked.EventHandle = HANDLE(event);
            let mut params = ManuallyDrop::new(PROPVARIANT::default());
            (*params.Anonymous.Anonymous).vt = VT_BLOB;
            (*params.Anonymous.Anonymous).Anonymous.blob.cbSize = size_of_val(&asked) as u32;
            (*params.Anonymous.Anonymous).Anonymous.blob.pBlobData = (&raw mut asked).cast();
            let stream: ISpatialAudioObjectRenderStream = client.ActivateSpatialAudioStream(&raw const *params).unwrap();
            let objects = kinds.map(|kind| stream.ActivateSpatialAudioObject(kind).unwrap());
            stream.Start().unwrap();
            let (counted, missed) = (BUFFERS.load(Relaxed), BUFFERS_MISSED.load(Relaxed));
            let turn = |late: u64| {
                assert_eq!(WaitForSingleObject(event, 1000), 0, "the device asks for a buffer");
                std::thread::sleep(Duration::from_millis(late));
                let (mut dynamic, mut frames) = (0, 0);
                stream.BeginUpdatingAudioObjects(&mut dynamic, &mut frames).unwrap();
                for object in &objects {
                    let (mut buffer, mut bytes) = (std::ptr::null_mut(), 0);
                    object.GetBuffer(&mut buffer, &mut bytes).unwrap();
                    buffer.write_bytes(0, bytes as usize);
                }
                stream.EndUpdatingAudioObjects().unwrap();
                frames
            };
            let frames = (0..100).map(|_| turn(0)).last().unwrap();
            let before = (BUFFERS.load(Relaxed) - counted, BUFFERS_MISSED.load(Relaxed) - missed);
            turn(80);
            (0..20).for_each(|_| {
                turn(0);
            });
            let after = BUFFERS_MISSED.load(Relaxed) - missed;
            stream.Stop().unwrap();
            println!(
                "{rate} Hz, {frames} frames a buffer ({:.1} ms): {} buffers, {} missed; after a turn 80 ms late: {after}",
                f64::from(frames) * 1e3 / rate,
                before.0,
                before.1
            );
            assert!(before.0 >= 100, "counted through the hook");
            assert!(before.1 <= 2, "in time: {}", before.1);
            assert!(after > before.1, "the late turn's are missed");
        }
    }
}
