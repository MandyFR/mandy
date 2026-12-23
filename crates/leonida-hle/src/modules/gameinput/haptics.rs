//! DualSense haptics (`LEONIDA_DS_HAPTICS`, default on when a PlayStation
//! controller is detected; `0` disables): the PS5 build's haptic sounds,
//! played on the controller's actuators. Windows only. Credits and licence
//! (GPL-3.0-or-later) in `docs/credits.md`.
//!
//! Sounds meant for the pad's actuators carry effect route 7, which both
//! builds' mixers send to the `PadHaptics` mix group. A mix group is one of
//! the title's software submixes: per channel, a buffer of 256 floats each
//! mixer frame (pointers at group+0x670, channel count at group+0x7d0). The
//! PS5 build hands that stereo submix to its pad's haptics port; the Xbox
//! build makes the same group but gives it no output (no sends, nothing at
//! group+0x7b0), so it reaches no speaker.
//!
//! A hook in front of the mixer's per-group output step (`0x144e59960`, run
//! on the title's mixer thread once per frame for each live group) copies
//! that group's two channels into a ring; a thread of ours plays the ring on
//! channels 3 and 4 (the actuators) of the controller's 4-channel USB audio
//! endpoint, "Speakers (DualSense Wireless Controller)", through WASAPI in
//! shared mode. Channels 1 and 2 (the pad's speaker) stay silent unless
//! `LEONIDA_DS_SPEAKER=1` (see below). When the group has nothing to play the
//! title skips it, and the endpoint plays silence.
//!
//! The pad speaker (`LEONIDA_DS_SPEAKER=1`, off by default): sounds of effect
//! route 6 (the PS5 build's pad speaker; the Xbox build sends them to the TV
//! like route 2) go to a `Pad` group of ours, made beside `PadHaptics`, and
//! play on channels 1 and 2 at `LEONIDA_DS_SPEAKER_GAIN_DB` (default 0 dB).
//! `LEONIDA_DS_POLICE_RADIO=1` (off by default, needs the speaker) also sends
//! the police scanner there. The route patches are only written when the
//! speaker is asked for, each after a byte check of build 1.0.2.1.
//!
//! The in-game "Vibration & Haptics Strength" slider (`settings::applying`,
//! block+0x230): the title scales `PadHaptics` itself at 1..=10, but at 0 it
//! still mixes it; 0 mutes the stream here and drops what is queued.
//!
//! Gain: the title's audio settings give haptics +14 dB on PC with a PS5
//! controller (`Haptics_PC_With_PS5_Controller_Gain`, our case: Windows
//! audio to the controller) and +20 dB on the PS5 (`Haptics_PS5_Gain`); the
//! Xbox build applies neither. The default is +8 dB: in play the group peaks
//! around -5 dBFS, so +14 clips the loudest events, and +8 felt right on a
//! wired pad. `LEONIDA_HAPTICS_GAIN_DB` (or F1 -> Controls, live) sets it.
//! `LEONIDA_HAPTICS_LOG=1` logs the group's state once and the levels, frame
//! counts and the share of clipped samples every few seconds.
//!
//! Clipping: past full scale the samples were cut flat, so once the loud
//! events clip, more gain only squares them (same peak drive on the
//! actuators, more buzz) and the F1 gain seems to do nothing.
//! `LEONIDA_HAPTICS_LIMITER=1` puts a peak limiter after the gain instead
//! (instant attack, 150 ms release): peaks stay just under full scale with
//! their shape, and the gain raises everything below them.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::Condvar;
use std::sync::Mutex;

use leonida_core::title_code::{Code, Expected};

pub(super) mod usb;

/// The mixer's per-group output step (title offset) and its first 17 bytes'
/// code (`push rsi; push rdi; push rbx; sub rsp, 0xa0; mov rsi, [rcx+0x7b0]`,
/// all position independent).
const OUTPUT_STEP: usize = 0x4e5_9960;
const OUTPUT_PROLOGUE: Code = Code::new(17, 0xf921_d925_1ef9_e0e1);
/// The mix group manager (a pointer, title offset) and the `PadHaptics`
/// group's index (u16, a field of the audio engine object at 0x14aa31d00).
const MANAGER: usize = 0xa92_4088;
const PAD_HAPTICS_ID: usize = 0xaa3_6944;
/// In the manager: group count (u32) and the groups (pointer).
const GROUP_COUNT: usize = 0x14;
const GROUPS: usize = 0x18;
const GROUP_SIZE: usize = 0x820;
/// In a group: channel buffer pointers, channel count, output object,
/// output (send) count.
const GROUP_BUFFERS: usize = 0x670;
const GROUP_CHANNELS: usize = 0x7d0;
const GROUP_OUTPUT: usize = 0x7b0;
const GROUP_SENDS: usize = 0x7cc;
const GROUP_CAPACITY: usize = 0x10;
const REGISTERED: usize = 0x1240;
const REGISTERED_COUNT: usize = 0x12d0;
const REGISTERED_MAX: i32 = ((REGISTERED_COUNT - REGISTERED) / 8) as i32;

/// The jump to [`REGISTER_GROUP`] that ends the group's making.
const PAD_HAPTICS_TAIL: usize = 0x5cb_302b;
const PAD_HAPTICS_TAIL_JUMP: [u8; 5] = jump_near(PAD_HAPTICS_TAIL, REGISTER_GROUP);
const REGISTER_GROUP: usize = 0x58f_baa0;
const REGISTER_GROUP_PROLOGUE: Code = Code::new(7, 0x30bf_851c_1555_1d0d);
const CREATE_GROUP: usize = 0x180_e380;
const CREATE_GROUP_PROLOGUE: Code = Code::new(12, 0xc8b2_bfc7_6f04_1890);
const ROUTE_TABLE: usize = 0x674_f470;
const ROUTE_FIRST: usize = 2;
const ROUTE_SPEAKER: usize = 6;
const ROUTE_HAPTICS: usize = 7;
const ROUTE_NONE_TARGET: usize = 0x4de_7317;
const ROUTE_HAPTICS_TARGET: usize = 0x4de_7344;
/// `mov edi, 2`, then a jump to [`ROUTE_REWRITE_NEXT`].
const ROUTE_REWRITE: usize = 0x4de_69cf;
const ROUTE_REWRITE_CODE: Code = Code::new(10, 0x76ab_cb90_48fe_c455);
const ROUTE_REWRITE_NEXT: usize = 0x4de_67b8;
/// `je` to [`ROUTE6_CASE`].
const ROUTE6_BRANCH: usize = 0x4de_6bc0;
const ROUTE6_BRANCH_LEN: usize = 6;
const ROUTE6_CASE: usize = 0x4de_6fbc;
const SEND: usize = 0x4de_7800;
const SEND_PROLOGUE: Code = Code::new(9, 0xd028_52ff_cd5f_0b00);
const NO_GROUP: u32 = u32::MAX;
const PAD_CHANNELS: u32 = 2;

const RADIO_GROUP_STORE: usize = 0xb9_a3bd;
const RADIO_GROUP_STORE_CODE: Code = Code::new(9, 0x9a12_1665_becd_1ff0);
const RADIO_GROUP_STORE_NEXT: usize = RADIO_GROUP_STORE + RADIO_GROUP_STORE_CODE.length();
/// Ours: `mov byte [r12+394h], 6`.
const RADIO_ROUTE_STORE: [u8; 9] = [0x41, 0xc6, 0x84, 0x24, 0x94, 0x03, 0x00, 0x00, 0x06];
const RADIO_UPDATE: usize = 0xb9_9f80;
const RADIO_UPDATE_PROLOGUE: Code = Code::new(19, 0xf127_7fb8_70e8_bb2b);
const RADIO_SOUND_B: usize = 0x18;
const SOUND_OF_HANDLE: usize = 0x4da_31b0;
const SOUND_OF_HANDLE_PROLOGUE: Code = Code::new(5, 0xa2ed_b817_5d18_bb79);
const SOUND_STOP: usize = 0x95_19a0;
const SOUND_STOP_PROLOGUE: Code = Code::new(6, 0xd61a_03a0_d462_0581);
const SOUND_STOP_HASH: u32 = 0x7585_d45d;
const RADIO_SEEN_MAX: usize = 64;

/// Samples per channel in a mixer frame.
const FRAME: usize = 256;
/// The mixer's and the controller's rate.
const RATE: u32 = 48_000;
/// Ring capacity in stereo frames (~85 ms); older audio is dropped beyond it.
const RING: usize = 4096;
/// Most frames kept waiting for the player (~43 ms).
const BACKLOG: usize = 2048;
const DEFAULT_GAIN_DB: f32 = 8.0;
/// Safe clamp range for `LEONIDA_HAPTICS_GAIN_DB` (dB).
const GAIN_DB_RANGE: std::ops::RangeInclusive<f32> = -24.0..=24.0;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
/// F1 turned haptics off while the hook is in (`set_live_mode`).
static LIVE_DISABLED: AtomicBool = AtomicBool::new(false);
/// `LEONIDA_HAPTICS_LIMITER=1`: a peak limiter after the gain rather than a
/// flat cut at full scale.
static LIMITER: AtomicBool = AtomicBool::new(false);
static LOG: AtomicBool = AtomicBool::new(false);
static DESCRIBED: AtomicBool = AtomicBool::new(false);
/// Linear gain, as f32 bits.
static GAIN: AtomicU32 = AtomicU32::new(0);
static SPEAKER_GAIN: AtomicU32 = AtomicU32::new(0x3f80_0000);
static SPEAKER: AtomicBool = AtomicBool::new(false);
static PLAYING: AtomicBool = AtomicBool::new(false);
static PAD_GROUP: AtomicUsize = AtomicUsize::new(0);
static PAD_ROUTE: AtomicU32 = AtomicU32::new(NO_GROUP);
static PAD_MANAGER: AtomicUsize = AtomicUsize::new(0);
static PAD_DESCRIBED: AtomicBool = AtomicBool::new(false);
static ROUTED: AtomicU32 = AtomicU32::new(0);
static ROUTE_SLOT: AtomicUsize = AtomicUsize::new(0);
static RADIO: AtomicBool = AtomicBool::new(false);
static RADIO_SLOT: AtomicUsize = AtomicUsize::new(0);
static RADIO_GEN: AtomicU32 = AtomicU32::new(0);
static RADIO_WAS_ON: AtomicBool = AtomicBool::new(false);
static RADIO_SEEN: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
static RADIO_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RADIO_BASE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HapticsSetting {
    Off,
    Auto,
    ForceOn,
}

fn parse_haptics_setting(raw: Option<&str>) -> HapticsSetting {
    let Some(val) = raw.map(str::trim) else {
        return HapticsSetting::Auto;
    };
    if val.is_empty() {
        return HapticsSetting::Auto;
    }
    if val == "0"
        || val.eq_ignore_ascii_case("off")
        || val.eq_ignore_ascii_case("false")
        || val.eq_ignore_ascii_case("no")
    {
        return HapticsSetting::Off;
    }
    if val == "1"
        || val.eq_ignore_ascii_case("on")
        || val.eq_ignore_ascii_case("true")
        || val.eq_ignore_ascii_case("yes")
    {
        return HapticsSetting::ForceOn;
    }
    HapticsSetting::Auto
}

/// Stereo frames from the mixer to the player.
struct Ring {
    data: Box<[[f32; 2]]>,
    start: usize,
    len: usize,
    /// For the log: mixer frames seen, frames dropped, peak before gain.
    frames: u64,
    dropped: u64,
    peak: f32,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![[0.0; 2]; capacity].into_boxed_slice(),
            start: 0,
            len: 0,
            frames: 0,
            dropped: 0,
            peak: 0.0,
        }
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        let cap = self.data.len();
        for (&l, &r) in left.iter().zip(right) {
            if self.len == cap {
                self.start = (self.start + 1) % cap;
                self.len -= 1;
                self.dropped += 1;
            }
            self.data[(self.start + self.len) % cap] = [l, r];
            self.len += 1;
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
        self.frames += 1;
    }

    /// Takes up to `out.len()` frames; returns how many.
    fn pop_into(&mut self, out: &mut [[f32; 2]]) -> usize {
        let n = out.len().min(self.len);
        let cap = self.data.len();
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = self.data[(self.start + i) % cap];
        }
        self.start = (self.start + n) % cap;
        self.len -= n;
        n
    }

    /// Drops the oldest frames beyond `max`, so latency stays bounded when
    /// the mixer runs a little faster than the controller.
    fn trim(&mut self, max: usize) {
        if self.len > max {
            let extra = self.len - max;
            self.start = (self.start + extra) % self.data.len();
            self.len = max;
            self.dropped += extra as u64;
        }
    }

    fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }
}

static RING_STATE: Mutex<Option<Ring>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Ring>> {
    RING_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

static SPEAKER_RING: Mutex<Option<Ring>> = Mutex::new(None);

fn lock_speaker() -> std::sync::MutexGuard<'static, Option<Ring>> {
    SPEAKER_RING.lock().unwrap_or_else(|e| e.into_inner())
}

fn clear_rings() {
    if let Some(ring) = lock().as_mut() {
        ring.clear();
    }
    if let Some(ring) = lock_speaker().as_mut() {
        ring.clear();
    }
}

fn interleave(
    haptics: &[[f32; 2]],
    speaker: &[[f32; 2]],
    gain: f32,
    speaker_gain: f32,
    channels: usize,
    out: &mut [f32],
) {
    out.fill(0.0);
    if channels < 4 {
        return;
    }
    for (i, o) in out.chunks_exact_mut(channels).enumerate() {
        if let Some(frame) = speaker.get(i) {
            o[0] = (frame[0] * speaker_gain).clamp(-1.0, 1.0);
            o[1] = (frame[1] * speaker_gain).clamp(-1.0, 1.0);
        }
        if let Some(frame) = haptics.get(i) {
            o[2] = (frame[0] * gain).clamp(-1.0, 1.0);
            o[3] = (frame[1] * gain).clamp(-1.0, 1.0);
        }
    }
}

/// Highest level the limiter lets through (about -0.2 dBFS).
const LIMIT_CEILING: f32 = 0.98;
/// Limiter release time constant, in seconds.
const LIMIT_RELEASE_S: f32 = 0.15;

/// A stereo-linked peak limiter: instant attack (the sample that would go
/// past the ceiling is scaled to it), exponential release back to unity.
/// No look-ahead, so it adds no latency.
struct Limiter {
    /// Gain reduction now (1 = none).
    env: f32,
    release: f32,
}

impl Limiter {
    fn new(rate: u32) -> Self {
        Self {
            env: 1.0,
            release: 1.0 - (-1.0 / (LIMIT_RELEASE_S * rate.max(1) as f32)).exp(),
        }
    }

    /// Applies `gain` to `frames` in place, then holds every sample at or
    /// under the ceiling.
    fn process(&mut self, frames: &mut [[f32; 2]], gain: f32) {
        for frame in frames {
            let (l, r) = (frame[0] * gain, frame[1] * gain);
            let peak = l.abs().max(r.abs());
            let needed = if peak > LIMIT_CEILING { LIMIT_CEILING / peak } else { 1.0 };
            let released = self.env + (1.0 - self.env) * self.release;
            self.env = released.min(needed);
            *frame = [l * self.env, r * self.env];
        }
    }

    /// Back to no reduction (after a silence the endpoint ran dry on).
    fn reset(&mut self) {
        self.env = 1.0;
    }
}

/// Samples of `frames` that `gain` takes past full scale (for the log).
fn clipped(frames: &[[f32; 2]], gain: f32) -> u64 {
    frames
        .iter()
        .flatten()
        .filter(|s| (*s * gain).abs() > 1.0)
        .count() as u64
}

fn decibels_to_gain(raw: Option<&str>, default_db: f32) -> f32 {
    let db = raw
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|db| db.is_finite())
        .map(|db| db.clamp(*GAIN_DB_RANGE.start(), *GAIN_DB_RANGE.end()))
        .unwrap_or(default_db);
    10f32.powf(db / 20.0)
}

fn gain_from_text(raw: Option<&str>) -> f32 {
    decibels_to_gain(raw, DEFAULT_GAIN_DB)
}

fn speaker_gain_from_text(raw: Option<&str>) -> f32 {
    decibels_to_gain(raw, 0.0)
}

fn gain_from_env() -> f32 {
    gain_from_text(std::env::var("LEONIDA_HAPTICS_GAIN_DB").ok().as_deref())
}

#[cfg(windows)]
fn speaker_gain_from_env() -> f32 {
    speaker_gain_from_text(std::env::var("LEONIDA_DS_SPEAKER_GAIN_DB").ok().as_deref())
}

/// Drops queued `PadHaptics` audio when the title's Vibration & Haptics Strength
/// slider is moved to 0.
pub(super) fn clear_pending() {
    if let Some(ring) = lock().as_mut() {
        ring.clear();
    }
}

/// The `PadHaptics` group, once the title has made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn pad_haptics_group(base: usize) -> Option<usize> {
    // SAFETY: globals of the mapped image; the manager and its groups are the
    // title's, alive while its mixer runs.
    unsafe {
        let manager = std::ptr::read_volatile((base + MANAGER) as *const usize);
        if manager == 0 {
            return None;
        }
        let id = std::ptr::read_volatile((base + PAD_HAPTICS_ID) as *const u16);
        let count = std::ptr::read_volatile((manager + GROUP_COUNT) as *const u32);
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        (id != 0xffff && u32::from(id) < count && groups != 0)
            .then(|| groups + usize::from(id) * GROUP_SIZE)
    }
}

/// In front of the mixer's per-group output step.
unsafe extern "system" fn output_step(group: usize) -> usize {
    if ACTIVE.load(Ordering::Relaxed) {
        let base = IMAGE.load(Ordering::Relaxed);
        unsafe {
            if pad_haptics_group(base) == Some(group) {
                let feedback = super::Feedback::current();
                if feedback.enabled() {
                    take(group, feedback);
                }
            } else if group != 0 && PAD_GROUP.load(Ordering::Acquire) == group {
                take_speaker(group);
            }
        }
    }
    let original = TRAMPOLINE.load(Ordering::Relaxed);
    // SAFETY: our trampoline executes the displaced prologue and jumps back.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> usize>(original)(group) }
}

/// Copies the group's frame into the ring.
///
/// # Safety
/// `group` is the title's `PadHaptics` group, during its output step.
unsafe fn take(group: usize, feedback: super::Feedback) {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32) as usize;
        let buffers = (group + GROUP_BUFFERS) as *const *const f32;
        if LOG.load(Ordering::Relaxed) && !DESCRIBED.swap(true, Ordering::Relaxed) {
            tracing::info!(
                group = format_args!("{group:#x}"),
                channels,
                output = format_args!(
                    "{:#x}",
                    std::ptr::read_volatile((group + GROUP_OUTPUT) as *const usize)
                ),
                sends = std::ptr::read_volatile((group + GROUP_SENDS) as *const u32),
                "haptics: first PadHaptics frame"
            );
        }
        if channels == 0 {
            return;
        }
        let left = *buffers;
        let right = if channels >= 2 { *buffers.add(1) } else { left };
        if left.is_null() || right.is_null() {
            return;
        }
        let left = std::slice::from_raw_parts(left, FRAME);
        let right = std::slice::from_raw_parts(right, FRAME);
        let mut guard = lock();
        if feedback.allows()
            && let Some(ring) = guard.as_mut()
        {
            ring.push(left, right);
        }
    }
}

unsafe fn take_speaker(group: usize) {
    unsafe {
        if LOG.load(Ordering::Relaxed) && !PAD_DESCRIBED.swap(true, Ordering::Relaxed) {
            tracing::info!(
                group = format_args!("{group:#x}"),
                channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32),
                "haptics: first Pad (speaker) frame"
            );
        }
        if let Some(ring) = lock_speaker().as_mut() {
            take_mono(group, ring);
        }
    }
}

unsafe fn take_mono(group: usize, ring: &mut Ring) {
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32);
        if channels == 0 {
            return;
        }
        let first = std::ptr::read_volatile((group + GROUP_BUFFERS) as *const *const f32);
        if first.is_null() {
            return;
        }
        let mono = std::slice::from_raw_parts(first, FRAME);
        ring.push(mono, mono);
    }
}

type CreateGroup = unsafe extern "system" fn(usize, *const u8, u32, u8, u8, i32) -> usize;
type RegisterGroup = unsafe extern "system" fn(usize, usize) -> usize;

unsafe extern "system" fn after_pad_haptics(manager: usize, group: usize) -> usize {
    let base = IMAGE.load(Ordering::Relaxed);
    unsafe {
        let register = std::mem::transmute::<usize, RegisterGroup>(base + REGISTER_GROUP);
        let result = register(manager, group);
        make_pad_group(
            manager,
            std::mem::transmute::<usize, CreateGroup>(base + CREATE_GROUP),
            register,
        );
        result
    }
}

unsafe fn make_pad_group(manager: usize, create: CreateGroup, register: RegisterGroup) {
    if manager == 0 || PAD_MANAGER.swap(manager, Ordering::AcqRel) == manager {
        return;
    }
    unsafe {
        let capacity = std::ptr::read_volatile((manager + GROUP_CAPACITY) as *const u32);
        let count = std::ptr::read_volatile((manager + GROUP_COUNT) as *const u32);
        let registered = std::ptr::read_volatile((manager + REGISTERED_COUNT) as *const i32);
        if count >= capacity || !(0..REGISTERED_MAX).contains(&registered) {
            tracing::warn!(
                count,
                capacity,
                registered,
                "haptics: no room for the Pad group; the pad speaker's sounds stay on the TV"
            );
            return;
        }
        let group = create(manager, c"Pad".as_ptr().cast(), PAD_CHANNELS, 1, 0, -1);
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        if group == 0
            || groups == 0
            || group < groups
            || !(group - groups).is_multiple_of(GROUP_SIZE)
        {
            tracing::warn!("haptics: the title did not make the Pad group");
            return;
        }
        register(manager, group);
        let Ok(id) = u32::try_from((group - groups) / GROUP_SIZE) else {
            return;
        };
        PAD_ROUTE.store(id, Ordering::Release);
        PAD_GROUP.store(group, Ordering::Release);
        refresh_route_six();
        tracing::info!(
            id,
            channels = PAD_CHANNELS,
            group = format_args!("{group:#x}"),
            "haptics: made the Pad group (route 6, the pad speaker's sounds)"
        );
    }
}

pub(super) fn speaker_live() -> bool {
    ACTIVE.load(Ordering::Relaxed)
        && PLAYING.load(Ordering::Relaxed)
        && SPEAKER.load(Ordering::Relaxed)
        && PAD_GROUP.load(Ordering::Acquire) != 0
        && PAD_ROUTE.load(Ordering::Acquire) != NO_GROUP
}

fn route_six() -> u32 {
    if speaker_live() { 6 } else { 2 }
}

fn radio_on() -> bool {
    RADIO.load(Ordering::Relaxed) && speaker_live()
}

fn refresh_route_six() {
    let slot = ROUTE_SLOT.load(Ordering::Acquire);
    if slot != 0 {
        unsafe { (*(slot as *const AtomicU32)).store(route_six(), Ordering::Relaxed) };
    }
    let slot = RADIO_SLOT.load(Ordering::Acquire);
    if slot != 0 {
        unsafe { (*(slot as *const AtomicU32)).store(u32::from(radio_on()), Ordering::Relaxed) };
    }
    let on = radio_on();
    if RADIO_WAS_ON.swap(on, Ordering::Relaxed) != on {
        RADIO_GEN.fetch_add(1, Ordering::Relaxed);
    }
}

fn set_playing(playing: bool) {
    PLAYING.store(playing, Ordering::Release);
    refresh_route_six();
}

extern "system" fn speaker_route(_engine: usize, _route: u32, _flag: u32) -> i32 {
    if speaker_live() {
        ROUTED.fetch_add(1, Ordering::Relaxed);
        PAD_ROUTE.load(Ordering::Acquire) as i32
    } else {
        0
    }
}

fn radio_needs_restart(seen: &mut Vec<(usize, u32)>, emitter: usize, generation: u32) -> bool {
    if generation == 0 {
        return false;
    }
    if let Some(entry) = seen.iter_mut().find(|(e, _)| *e == emitter) {
        if entry.1 == generation {
            return false;
        }
        entry.1 = generation;
        return true;
    }
    if seen.len() >= RADIO_SEEN_MAX {
        seen.remove(0);
    }
    seen.push((emitter, generation));
    true
}

extern "system" fn radio_update(emitter: usize, a: usize, b: usize, c: usize) -> usize {
    let generation = RADIO_GEN.load(Ordering::Relaxed);
    let restart = emitter != 0
        && radio_needs_restart(
            &mut RADIO_SEEN.lock().unwrap_or_else(|e| e.into_inner()),
            emitter,
            generation,
        );
    let base = RADIO_BASE.load(Ordering::Acquire);
    if restart && base != 0 {
        unsafe {
            let sound_of: extern "system" fn(usize) -> usize =
                std::mem::transmute(base + SOUND_OF_HANDLE);
            let stop: extern "system" fn(usize, u8, u32) = std::mem::transmute(base + SOUND_STOP);
            let sound = sound_of(emitter + RADIO_SOUND_B);
            if sound != 0 {
                stop(sound, 1, SOUND_STOP_HASH);
                tracing::info!(
                    emitter = format_args!("{emitter:#x}"),
                    "haptics: police radio restarted on its new route"
                );
            }
        }
    }
    let original: extern "system" fn(usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(RADIO_ORIGINAL.load(Ordering::Acquire)) };
    original(emitter, a, b, c)
}

/// The bytes of a five-byte jump at `at` to `to` (offsets of the same image).
const fn jump_near(at: usize, to: usize) -> [u8; 5] {
    let [a, b, c, d] = (to.wrapping_sub(at + 5) as u32).to_le_bytes();
    [0xe9, a, b, c, d]
}

/// `store`: the title's [`RADIO_GROUP_STORE`], as read there.
fn radio_stub(at: usize, flag: usize, back: usize, store: &[u8; 9]) -> Option<[u8; 44]> {
    let disp = i32::try_from(flag as i64 - (at + 19) as i64).ok()?;
    let mut c = [0u8; 44];
    c[0..9].copy_from_slice(store);
    c[9..11].copy_from_slice(&[0xf7, 0x05]);
    c[11..15].copy_from_slice(&disp.to_le_bytes());
    c[15..19].copy_from_slice(&1u32.to_le_bytes());
    c[19..21].copy_from_slice(&[0x74, 30 - 21]);
    c[21..30].copy_from_slice(&RADIO_ROUTE_STORE);
    c[30..32].copy_from_slice(&[0xff, 0x25]);
    c[36..44].copy_from_slice(&(back as u64).to_le_bytes());
    Some(c)
}

const SELECTOR_SIX_LEN: usize = 94;

fn selector_six(route: usize, send: usize, case: usize) -> [u8; SELECTOR_SIX_LEN] {
    let mut c = [0u8; SELECTOR_SIX_LEN];
    c[0..7].copy_from_slice(&[0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51]);
    c[7..11].copy_from_slice(&[0x48, 0x83, 0xec, 0x48]);
    c[11..17].copy_from_slice(&[0xc5, 0xf8, 0x11, 0x44, 0x24, 0x20]);
    c[17..23].copy_from_slice(&[0xc5, 0xf8, 0x11, 0x4c, 0x24, 0x30]);
    c[23..25].copy_from_slice(&[0x48, 0xb8]);
    c[25..33].copy_from_slice(&(route as u64).to_le_bytes());
    c[33..35].copy_from_slice(&[0x8b, 0x08]);
    c[35..39].copy_from_slice(&[0xc5, 0xca, 0x58, 0xce]);
    c[39..42].copy_from_slice(&[0x49, 0x89, 0xf8]);
    c[42..45].copy_from_slice(&[0x45, 0x31, 0xc9]);
    c[45..47].copy_from_slice(&[0x48, 0xb8]);
    c[47..55].copy_from_slice(&(send as u64).to_le_bytes());
    c[55..57].copy_from_slice(&[0xff, 0xd0]);
    c[57..63].copy_from_slice(&[0xc5, 0xf8, 0x10, 0x44, 0x24, 0x20]);
    c[63..69].copy_from_slice(&[0xc5, 0xf8, 0x10, 0x4c, 0x24, 0x30]);
    c[69..73].copy_from_slice(&[0x48, 0x83, 0xc4, 0x48]);
    c[73..80].copy_from_slice(&[0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58]);
    c[80..86].copy_from_slice(&[0xff, 0x25, 0x00, 0x00, 0x00, 0x00]);
    c[86..94].copy_from_slice(&(case as u64).to_le_bytes());
    c
}

fn branch_to(at: usize, target: usize) -> Option<[u8; 6]> {
    let rel = i32::try_from(target as i64 - (at + ROUTE6_BRANCH_LEN) as i64).ok()?;
    let mut je = [0x0f, 0x84, 0, 0, 0, 0];
    je[2..].copy_from_slice(&rel.to_le_bytes());
    Some(je)
}

/// Starts the WASAPI player thread and enables ring capture once (at startup
/// when a PlayStation pad is present or `LEONIDA_DS_HAPTICS=1`, or later when a
/// PlayStation pad connects after launch).
#[cfg(windows)]
fn start_player() {
    if STOPPING.load(Ordering::Acquire) || PLAYER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    *lock() = Some(Ring::new(RING));
    *lock_speaker() = Some(Ring::new(RING));
    ACTIVE.store(true, Ordering::Release);
    if let Err(e) = std::thread::Builder::new()
        .name("leonida-haptics".into())
        .spawn(player::run)
    {
        ACTIVE.store(false, Ordering::Release);
        PLAYER_STARTED.store(false, Ordering::Release);
        tracing::warn!(error = %e, "haptics: the player thread did not start");
        return;
    }
    tracing::info!(
        gain_db = format_args!(
            "{:.1}",
            20.0 * f32::from_bits(GAIN.load(Ordering::Relaxed)).log10()
        ),
        speaker = SPEAKER.load(Ordering::Relaxed),
        police_radio = RADIO.load(Ordering::Relaxed),
        log = LOG.load(Ordering::Relaxed),
        "haptics: PadHaptics goes to the DualSense's actuators, the Pad group (route 6) to its speaker (LEONIDA_DS_HAPTICS, LEONIDA_DS_SPEAKER, LEONIDA_DS_POLICE_RADIO, LEONIDA_HAPTICS_GAIN_DB, LEONIDA_DS_SPEAKER_GAIN_DB, LEONIDA_HAPTICS_LOG)"
    );
}

#[cfg(windows)]
static WAKE_SEQ: Mutex<u64> = Mutex::new(0);
#[cfg(windows)]
static WAKE: Condvar = Condvar::new();

#[cfg(windows)]
fn wake_seq() -> u64 {
    *WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(windows)]
fn wake_player() {
    let mut seq = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *seq = seq.wrapping_add(1);
    WAKE.notify_all();
}

#[cfg(windows)]
fn wait_for_retry(since_seq: u64, timeout: std::time::Duration) {
    let guard = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = WAKE.wait_timeout_while(guard, timeout, |seq| {
        *seq == since_seq && !STOPPING.load(Ordering::Acquire)
    });
}

/// Called by [`super::playstation`] when a PlayStation pad connects after
/// launch so USB PadHaptics starts automatically even if the pad was asleep or
/// unplugged at startup, and wakes an already-running player thread immediately
/// on USB replug instead of waiting out the 3-second retry sleep.
#[cfg(windows)]
pub(super) fn on_playstation_connected() {
    if HOOKED.load(Ordering::Acquire)
        && !STOPPING.load(Ordering::Acquire)
        && !LIVE_DISABLED.load(Ordering::Acquire)
    {
        start_player();
        wake_player();
    }
}

/// Updates the actuator gain live in dB (clamped to `-24..=24` dB), from F1.
/// The player reads it for every buffer it writes.
pub(super) fn set_gain_db(db: f32) {
    if !db.is_finite() {
        return;
    }
    let linear = 10f32.powf(db.clamp(*GAIN_DB_RANGE.start(), *GAIN_DB_RANGE.end()) / 20.0);
    GAIN.store(linear.to_bits(), Ordering::Relaxed);
    if LOG.load(Ordering::Relaxed) {
        tracing::info!(gain_db = db, "haptics: gain changed");
    }
}

/// Whether the mixer hook is installed (so live toggling is available).
#[cfg(windows)]
pub(super) fn is_hooked() -> bool {
    HOOKED.load(Ordering::Acquire)
}

/// Applies a live haptics mode (`"0"`, `"1"`, or `"auto"`) from F1. Returns
/// `true` if applied at once, `false` if the mixer hook was not installed at
/// startup (needs a restart).
#[cfg(windows)]
pub(super) fn set_live_mode(mode: &str) -> bool {
    if !HOOKED.load(Ordering::Acquire) || STOPPING.load(Ordering::Acquire) {
        return false;
    }
    let on = || {
        LIVE_DISABLED.store(false, Ordering::Release);
        if PLAYER_STARTED.load(Ordering::Acquire) {
            ACTIVE.store(true, Ordering::Release);
            refresh_route_six();
        } else {
            start_player();
        }
    };
    let off = |disabled: bool| {
        LIVE_DISABLED.store(disabled, Ordering::Release);
        ACTIVE.store(false, Ordering::Release);
        refresh_route_six();
        clear_rings();
    };
    match parse_haptics_setting(Some(mode)) {
        HapticsSetting::Off => off(true),
        HapticsSetting::ForceOn => on(),
        HapticsSetting::Auto if super::playstation::present() => on(),
        HapticsSetting::Auto => off(false),
    }
    true
}

/// Stops ring capture and signals the WASAPI player thread to stop on exit.
/// Safe and idempotent when called repeatedly or when haptics was never started.
#[cfg(windows)]
pub(super) fn stop() {
    STOPPING.store(true, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    set_playing(false);
    clear_rings();
    wake_player();
}

#[cfg(all(windows, test))]
pub(super) fn player_started_for_test() -> bool {
    PLAYER_STARTED.load(Ordering::Acquire)
}

#[cfg(all(windows, test))]
pub(super) fn reset_for_test() {
    STOPPING.store(false, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    LIVE_DISABLED.store(false, Ordering::Release);
}

/// Puts the hook in front of the mixer's output step and starts the player
/// when enabled (on by default when a PlayStation controller is detected or
/// connects later; `LEONIDA_DS_HAPTICS=0` disables it).
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and nothing of it runs yet.
#[cfg(windows)]
pub(super) unsafe fn apply_asked(base: usize, size: usize) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    let setting = parse_haptics_setting(std::env::var("LEONIDA_DS_HAPTICS").ok().as_deref());
    match setting {
        HapticsSetting::Off => {
            tracing::debug!("haptics: disabled by LEONIDA_DS_HAPTICS=0");
            return;
        }
        HapticsSetting::Auto if super::playstation::mode() == super::playstation::Mode::Off => {
            tracing::debug!("haptics: skipped because LEONIDA_DUALSENSE=0");
            return;
        }
        HapticsSetting::Auto | HapticsSetting::ForceOn => {}
    }
    LOG.store(super::playstation::env_flag("LEONIDA_HAPTICS_LOG"), Ordering::Relaxed);
    if OUTPUT_STEP + OUTPUT_PROLOGUE.length() > size {
        return;
    }
    let at = base + OUTPUT_STEP;
    // SAFETY: inside the mapped image (checked above); nothing runs yet.
    let Some(prologue) = (unsafe { OUTPUT_PROLOGUE.read(at) }) else {
        tracing::warn!(
            "haptics: not hooked, the mixer's output step is not the expected code (another build?)"
        );
        return;
    };
    let jump = |to: usize| -> [u8; 14] {
        let mut j = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        j[6..].copy_from_slice(&(to as u64).to_le_bytes());
        j
    };
    // SAFETY: a fresh page of our own for the trampoline.
    let trampoline = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            64,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        )
    }
    .cast::<u8>();
    if trampoline.is_null() {
        return;
    }
    // SAFETY: our page: the displaced prologue, then a jump back after it.
    unsafe {
        std::ptr::copy_nonoverlapping(prologue.as_ptr(), trampoline, prologue.len());
        let back = jump(at + prologue.len());
        std::ptr::copy_nonoverlapping(
            back.as_ptr(),
            trampoline.add(prologue.len()),
            back.len(),
        );
    }
    GAIN.store(gain_from_env().to_bits(), Ordering::Relaxed);
    // The pad speaker and the police radio: off unless asked for.
    let speaker = parse_haptics_setting(std::env::var("LEONIDA_DS_SPEAKER").ok().as_deref());
    SPEAKER.store(speaker == HapticsSetting::ForceOn, Ordering::Relaxed);
    SPEAKER_GAIN.store(speaker_gain_from_env().to_bits(), Ordering::Relaxed);
    let radio = parse_haptics_setting(std::env::var("LEONIDA_DS_POLICE_RADIO").ok().as_deref());
    RADIO.store(radio == HapticsSetting::ForceOn, Ordering::Relaxed);
    LIMITER.store(super::playstation::env_flag("LEONIDA_HAPTICS_LIMITER"), Ordering::Relaxed);
    TRAMPOLINE.store(trampoline as usize, Ordering::Relaxed);
    IMAGE.store(base, Ordering::Relaxed);
    let mut patch = [0x90u8; OUTPUT_PROLOGUE.length()];
    patch[..14].copy_from_slice(&jump(
        output_step as unsafe extern "system" fn(usize) -> usize as usize,
    ));
    let mut old = 0;
    // SAFETY: the title's function head (checked above), made writable for the write and put back.
    unsafe {
        if VirtualProtect(
            at as *const _,
            patch.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        ) == 0
        {
            tracing::warn!("haptics: not hooked, the mixer's code would not become writable");
            return;
        }
        std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, patch.len());
        VirtualProtect(at as *const _, patch.len(), old, &mut old);
    }
    // The route patches go in only when the speaker is asked for, so the
    // default path changes nothing in the title but the output step.
    if SPEAKER.load(Ordering::Relaxed) && !unsafe { hook_pad_speaker(base, size) } {
        SPEAKER.store(false, Ordering::Relaxed);
        tracing::warn!(
            "haptics: the pad speaker is not hooked (another build?); its sounds stay on the TV"
        );
    }
    HOOKED.store(true, Ordering::Release);
    if setting == HapticsSetting::ForceOn || super::playstation::present() {
        start_player();
    } else {
        tracing::info!(
            "haptics: mixer hook ready in standby (will start automatically when a PlayStation pad connects; LEONIDA_DS_HAPTICS=0 disables)"
        );
    }
}

#[cfg(windows)]
unsafe fn alloc_near(base: usize) -> *mut u8 {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
    };
    const GRANULE: usize = 0x1_0000;
    const REACH: usize = 0x6000_0000;
    let mut at = (base & !(GRANULE - 1)).saturating_sub(GRANULE);
    let lowest = base.saturating_sub(REACH).max(GRANULE);
    while at >= lowest {
        let page = unsafe {
            VirtualAlloc(
                at as *const _,
                0x1000,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        if !page.is_null() {
            return page.cast();
        }
        at -= GRANULE;
    }
    std::ptr::null_mut()
}

#[cfg(windows)]
unsafe fn write_image(at: usize, bytes: &[u8]) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    let mut old = 0;
    unsafe {
        if VirtualProtect(
            at as *const _,
            bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        ) == 0
        {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
        VirtualProtect(at as *const _, bytes.len(), old, &mut old);
    }
    true
}

#[cfg(windows)]
fn absolute_jump(to: usize) -> [u8; 14] {
    let mut j = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    j[6..].copy_from_slice(&(to as u64).to_le_bytes());
    j
}

#[cfg(windows)]
unsafe fn hook_pad_speaker(base: usize, size: usize) -> bool {
    let entry = |route: usize| ROUTE_TABLE + (route - ROUTE_FIRST) * 4;
    let in_image = |at: usize, len: usize| at + len <= size;
    let same = [
        (ROUTE_REWRITE, ROUTE_REWRITE_CODE),
        (SEND, SEND_PROLOGUE),
        (SOUND_OF_HANDLE, SOUND_OF_HANDLE_PROLOGUE),
        (SOUND_STOP, SOUND_STOP_PROLOGUE),
        (REGISTER_GROUP, REGISTER_GROUP_PROLOGUE),
        (CREATE_GROUP, CREATE_GROUP_PROLOGUE),
    ];
    if !same.iter().all(|&(at, code)| in_image(at, code.length()))
        || !in_image(PAD_HAPTICS_TAIL, PAD_HAPTICS_TAIL_JUMP.len())
        || !in_image(ROUTE6_BRANCH, ROUTE6_BRANCH_LEN)
        || !in_image(RADIO_GROUP_STORE, RADIO_GROUP_STORE_CODE.length())
        || !in_image(RADIO_UPDATE, RADIO_UPDATE_PROLOGUE.length())
        || !in_image(entry(ROUTE_HAPTICS), 4)
    {
        return false;
    }
    let read = |at: usize, code: Code| unsafe { code.read(base + at) };
    let table =
        |route: usize| unsafe { std::ptr::read_unaligned((base + entry(route)) as *const i32) };
    let points_at = |route: usize, target: usize| {
        (ROUTE_TABLE as i64 + i64::from(table(route))) == target as i64
    };
    let branch = branch_to(ROUTE6_BRANCH, ROUTE6_CASE);
    if !same.iter().all(|&(at, code)| read(at, code).is_some())
        || unsafe { PAD_HAPTICS_TAIL_JUMP.read(base + PAD_HAPTICS_TAIL) }.is_none()
        || !branch.is_some_and(|branch| unsafe { branch.read(base + ROUTE6_BRANCH) }.is_some())
        || !points_at(ROUTE_SPEAKER, ROUTE_NONE_TARGET)
        || !points_at(ROUTE_HAPTICS, ROUTE_HAPTICS_TARGET)
    {
        return false;
    }
    // The two whose instructions run from our page.
    let store = read(RADIO_GROUP_STORE, RADIO_GROUP_STORE_CODE).and_then(|store| store.try_into().ok());
    let (Some(store), Some(prologue)) = (store, read(RADIO_UPDATE, RADIO_UPDATE_PROLOGUE)) else {
        return false;
    };
    let page = unsafe { alloc_near(base) };
    if page.is_null() {
        return false;
    }
    let page = page as usize;
    let tail_stub = page;
    let route_stub = page + 16;
    let rewrite_stub = page + 32;
    let slot = page + 64;
    let radio_flag = page + 72;
    let radio_at = page + 96;
    let update_trampoline = page + 160;
    let update_stub = page + 208;
    let selector_stub = page + 240;
    let rel = |from: usize, to: usize| i32::try_from(to as i64 - from as i64).ok();
    let (Some(tail_rel), Some(route_rel), Some(rewrite_rel), Some(slot_rel)) = (
        rel(base + PAD_HAPTICS_TAIL + PAD_HAPTICS_TAIL_JUMP.len(), tail_stub),
        rel(base + ROUTE_TABLE, route_stub),
        rel(base + ROUTE_REWRITE + 5, rewrite_stub),
        rel(rewrite_stub + 6, slot),
    ) else {
        return false;
    };
    let Some(update_rel) = rel(base + RADIO_UPDATE + 5, update_stub) else {
        return false;
    };
    let (Some(radio), Some(radio_rel)) = (
        radio_stub(radio_at, radio_flag, base + RADIO_GROUP_STORE_NEXT, &store),
        rel(base + RADIO_GROUP_STORE + 5, radio_at),
    ) else {
        return false;
    };
    let Some(selector_branch) = branch_to(base + ROUTE6_BRANCH, selector_stub) else {
        return false;
    };
    let selector = selector_six(
        std::ptr::from_ref(&PAD_ROUTE) as usize,
        base + SEND,
        base + ROUTE6_CASE,
    );
    unsafe {
        let after =
            absolute_jump(after_pad_haptics as unsafe extern "system" fn(usize, usize) -> usize as usize);
        std::ptr::copy_nonoverlapping(after.as_ptr(), tail_stub as *mut u8, after.len());
        let route =
            absolute_jump(speaker_route as extern "system" fn(usize, u32, u32) -> i32 as usize);
        std::ptr::copy_nonoverlapping(route.as_ptr(), route_stub as *mut u8, route.len());
        let mut load = [0x8b, 0x3d, 0, 0, 0, 0];
        load[2..].copy_from_slice(&slot_rel.to_le_bytes());
        std::ptr::copy_nonoverlapping(load.as_ptr(), rewrite_stub as *mut u8, load.len());
        let on = absolute_jump(base + ROUTE_REWRITE_NEXT);
        std::ptr::copy_nonoverlapping(on.as_ptr(), (rewrite_stub + 6) as *mut u8, on.len());
        (*(slot as *const AtomicU32)).store(2, Ordering::Relaxed);
        std::ptr::copy_nonoverlapping(radio.as_ptr(), radio_at as *mut u8, radio.len());
        (*(radio_flag as *const AtomicU32)).store(0, Ordering::Relaxed);
        std::ptr::copy_nonoverlapping(
            prologue.as_ptr(),
            update_trampoline as *mut u8,
            prologue.len(),
        );
        let back = absolute_jump(base + RADIO_UPDATE + prologue.len());
        std::ptr::copy_nonoverlapping(
            back.as_ptr(),
            (update_trampoline + prologue.len()) as *mut u8,
            back.len(),
        );
        let ours = absolute_jump(
            radio_update as extern "system" fn(usize, usize, usize, usize) -> usize as usize,
        );
        std::ptr::copy_nonoverlapping(ours.as_ptr(), update_stub as *mut u8, ours.len());
        std::ptr::copy_nonoverlapping(selector.as_ptr(), selector_stub as *mut u8, selector.len());
    }
    ROUTE_SLOT.store(slot, Ordering::Release);
    RADIO_SLOT.store(radio_flag, Ordering::Release);
    RADIO_ORIGINAL.store(update_trampoline, Ordering::Release);
    RADIO_BASE.store(base, Ordering::Release);
    let mut update_jump = [0xe9, 0, 0, 0, 0];
    update_jump[1..].copy_from_slice(&update_rel.to_le_bytes());
    let mut radio_jump = [0xe9, 0, 0, 0, 0, 0x0f, 0x1f, 0x40, 0x00];
    radio_jump[1..5].copy_from_slice(&radio_rel.to_le_bytes());
    let mut tail = [0xe9, 0, 0, 0, 0];
    tail[1..].copy_from_slice(&tail_rel.to_le_bytes());
    let mut rewrite = [0xe9, 0, 0, 0, 0];
    rewrite[1..].copy_from_slice(&rewrite_rel.to_le_bytes());
    unsafe {
        write_image(base + PAD_HAPTICS_TAIL, &tail)
            && write_image(base + entry(ROUTE_SPEAKER), &route_rel.to_le_bytes())
            && write_image(base + ROUTE6_BRANCH, &selector_branch)
            && write_image(base + ROUTE_REWRITE, &rewrite)
            && write_image(base + RADIO_GROUP_STORE, &radio_jump)
            && write_image(base + RADIO_UPDATE, &update_jump)
    }
}

/// Plays the ring on the controller's audio endpoint.
#[cfg(windows)]
mod player {
    use super::{
        BACKLOG, GAIN, LIMITER, LOG, Limiter, RATE, ROUTED, SPEAKER, SPEAKER_GAIN, STOPPING,
        clear_rings, clipped, interleave, lock, lock_speaker, set_playing,
    };
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        STGM_READ,
    };
    use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4};
    use windows::core::GUID;

    /// `PKEY_Device_FriendlyName`.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    /// `PKEY_AudioEndpoint_FormFactor`.
    const FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 0,
    };
    /// Buffer asked of WASAPI and how full we keep it (100 ns units / frames).
    const BUFFER_HNS: i64 = 400_000;
    const TARGET_FRAMES: u32 = RATE / 1000 * 25;
    /// `WAVE_FORMAT_IEEE_FLOAT` and `WAVE_FORMAT_EXTENSIBLE`.
    const FLOAT_TAG: u16 = 3;
    const EXTENSIBLE_TAG: u16 = 0xfffe;
    /// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
    const FLOAT_SUBTYPE: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub fn run() {
        // SAFETY: COM on this thread of ours.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            tracing::warn!(error = %e, "haptics: no COM; not played");
            return;
        }
        let mut announced = false;
        while !STOPPING.load(Ordering::Acquire) {
            let before_probe = super::wake_seq();
            // SAFETY: COM calls with parameters built here.
            match unsafe { find() } {
                Ok(Some((device, form_factor))) => {
                    announced = false;
                    // SAFETY: as above.
                    let played = unsafe { play(&device, form_factor) };
                    set_playing(false);
                    if let Err(e) = played
                        && !STOPPING.load(Ordering::Acquire)
                    {
                        tracing::warn!(error = %e, "haptics: playback stopped; looking for the controller again");
                    }
                }
                Ok(None) if !announced => {
                    tracing::warn!(
                        "haptics: no 4-channel DualSense audio endpoint (connect it by USB); looking again every few seconds"
                    );
                    announced = true;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "haptics: could not list audio endpoints"),
            }
            clear_rings();
            if STOPPING.load(Ordering::Acquire) {
                break;
            }
            super::wait_for_retry(before_probe, Duration::from_secs(3));
        }
    }

    /// Whether an endpoint name is the controller's.
    pub(super) fn is_dualsense(name: &str) -> bool {
        name.contains("DualSense") || name.contains("Wireless Controller")
    }

    /// Picks the first matching DualSense candidate whose probed channel count
    /// is 4, skipping non-DualSense endpoints and any candidate whose probe
    /// fails (e.g. a stale or asleep Bluetooth "Wireless Controller" endpoint).
    /// The name goes no further than here, the log least of all: players hand
    /// it over, and a name in Windows can be a person's.
    pub(super) fn select_endpoint<D, E, I, F>(candidates: I, mut probe_channels: F) -> Option<D>
    where
        I: IntoIterator<Item = (D, String)>,
        F: FnMut(&D) -> Result<u16, E>,
        E: std::fmt::Display,
    {
        for (device, name) in candidates {
            if !is_dualsense(&name) {
                continue;
            }
            match probe_channels(&device) {
                Ok(4) => return Some(device),
                Ok(channels) => {
                    tracing::debug!(channels, "haptics: skipping non-4-channel controller endpoint");
                }
                Err(error) => {
                    tracing::debug!(%error, "haptics: skipping unavailable controller endpoint");
                }
            }
        }
        None
    }

    /// The controller's endpoint: a render endpoint by its name, with 4 channels;
    /// and its `EndpointFormFactor` (1 speakers, 3 headphones, 5 a headset), for
    /// the log.
    unsafe fn find() -> windows::core::Result<Option<(IMMDevice, Option<u32>)>> {
        // SAFETY: COM calls with parameters built here; the properties and the
        // mix format are read, then freed.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let count = list.GetCount()?;
            let mut candidates = Vec::with_capacity(count as usize);
            for i in 0..count {
                let Ok(device) = list.Item(i) else {
                    continue;
                };
                let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let Ok(mut value) = store.GetValue(&FRIENDLY_NAME) else {
                    continue;
                };
                let inner = &value.Anonymous.Anonymous;
                let name = if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
                    inner.Anonymous.pwszVal.to_string().unwrap_or_default()
                } else {
                    String::new()
                };
                let _ = PropVariantClear(&mut value);
                let form_factor = store.GetValue(&FORM_FACTOR).ok().and_then(|mut value| {
                    let inner = &value.Anonymous.Anonymous;
                    let form_factor = (inner.vt == VT_UI4).then(|| inner.Anonymous.ulVal);
                    let _ = PropVariantClear(&mut value);
                    form_factor
                });
                candidates.push(((device, form_factor), name));
            }
            Ok(select_endpoint(candidates, |(device, _)| {
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                if format.is_null() {
                    return Ok(0);
                }
                let channels = (*format).nChannels;
                CoTaskMemFree(Some(format as *const _));
                Ok::<u16, windows::core::Error>(channels)
            }))
        }
    }

    unsafe fn play(device: &IMMDevice, form_factor: Option<u32>) -> windows::core::Result<()> {
        // SAFETY: COM calls with parameters built here; the render buffer is
        // written only between `GetBuffer` and `ReleaseBuffer`.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            if format.is_null() {
                tracing::warn!(?form_factor, "haptics: controller returned null mix format; retrying");
                return Ok(());
            }
            let f = *format;
            let float = f.wFormatTag == FLOAT_TAG
                || (f.wFormatTag == EXTENSIBLE_TAG && f.cbSize >= 22 && {
                    // WAVEFORMATEXTENSIBLE: SubFormat after the 18-byte header and 6 more bytes.
                    let sub = (format as *const u8)
                        .add(24)
                        .cast::<GUID>()
                        .read_unaligned();
                    sub == FLOAT_SUBTYPE
                });
            let channels = usize::from(f.nChannels);
            let rate = f.nSamplesPerSec;
            let bits = f.wBitsPerSample;
            let result =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            result?;
            if !(float && bits == 32 || !float && bits == 16) {
                tracing::warn!(
                    bits,
                    float,
                    "haptics: the controller's mix format is not 32-bit float or 16-bit; not played"
                );
                return Ok(());
            }
            if rate != RATE {
                tracing::warn!(
                    rate,
                    "haptics: the controller's rate is not 48 kHz; haptics will play off pitch"
                );
            }
            let size = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            let mut applied = super::super::Feedback::current();
            if applied.enabled() {
                client.Start()?;
                set_playing(true);
            }
            tracing::info!(
                ?form_factor,
                channels,
                rate,
                bits,
                buffer = size,
                "haptics: playing on the controller's channels 3 and 4, its speaker on 1 and 2"
            );
            let target = TARGET_FRAMES.min(size);
            let mut frames = vec![[0f32; 2]; size as usize];
            let mut speaker_frames = vec![[0f32; 2]; size as usize];
            let mut mixed = vec![0f32; size as usize * channels];
            let mut logged = Instant::now();
            let (mut played, mut starved) = (0u64, 0u64);
            let (mut samples, mut clips) = (0u64, 0u64);
            let mut limiter = Limiter::new(rate);
            while !STOPPING.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(3));
                if STOPPING.load(Ordering::Acquire) {
                    break;
                }
                let now = super::super::Feedback::current();
                if now != applied {
                    if applied.enabled() {
                        set_playing(false);
                        let _ = client.Stop();
                        let _ = client.Reset();
                    }
                    if now.enabled() {
                        client.Start()?;
                        set_playing(true);
                    }
                    applied = now;
                }
                if !applied.enabled() {
                    continue;
                }
                let padding = client.GetCurrentPadding()?;
                if padding >= target {
                    continue;
                }
                let want = (target - padding) as usize;
                let reset = LOG.load(Ordering::Relaxed) && logged.elapsed() >= Duration::from_secs(5);
                let (got_haptics, stats) = {
                    let mut guard = lock();
                    let Some(ring) = guard.as_mut() else {
                        return Ok(());
                    };
                    ring.trim(BACKLOG);
                    let got = ring.pop_into(&mut frames[..want]);
                    let stats = (ring.frames, ring.dropped, ring.peak);
                    if reset {
                        ring.frames = 0;
                        ring.dropped = 0;
                        ring.peak = 0.0;
                    }
                    (got, stats)
                };
                let (got_speaker, speaker_peak) = {
                    let mut guard = lock_speaker();
                    let Some(ring) = guard.as_mut() else {
                        return Ok(());
                    };
                    ring.trim(BACKLOG);
                    let got = ring.pop_into(&mut speaker_frames[..want]);
                    let peak = ring.peak;
                    if reset {
                        ring.frames = 0;
                        ring.dropped = 0;
                        ring.peak = 0.0;
                    }
                    (got, peak)
                };
                let got = got_haptics.max(got_speaker);
                // Nothing to play: let the endpoint run dry (it plays silence)
                // rather than add latency ahead of the next haptic sound.
                if got > 0 {
                    let data = render.GetBuffer(got as u32)?;
                    let mut gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
                    if LOG.load(Ordering::Relaxed) {
                        samples += 2 * got_haptics as u64;
                        clips += clipped(&frames[..got_haptics], gain);
                    }
                    if LIMITER.load(Ordering::Relaxed) {
                        // The gain is in the frames now; the flat cut below
                        // never bites.
                        limiter.process(&mut frames[..got_haptics], gain);
                        gain = 1.0;
                    }
                    let speaker_gain = if SPEAKER.load(Ordering::Relaxed) {
                        f32::from_bits(SPEAKER_GAIN.load(Ordering::Relaxed))
                    } else {
                        0.0
                    };
                    let out = &mut mixed[..got * channels];
                    interleave(
                        &frames[..got_haptics],
                        &speaker_frames[..got_speaker],
                        gain,
                        speaker_gain,
                        channels,
                        out,
                    );
                    if float {
                        std::ptr::copy_nonoverlapping(out.as_ptr(), data.cast::<f32>(), out.len());
                    } else {
                        let data = std::slice::from_raw_parts_mut(data.cast::<i16>(), out.len());
                        for (d, &s) in data.iter_mut().zip(out.iter()) {
                            *d = (s * 32767.0) as i16;
                        }
                    }
                    render.ReleaseBuffer(got as u32, 0)?;
                    played += got as u64;
                } else if padding == 0 {
                    starved += 1;
                    limiter.reset();
                }
                if LOG.load(Ordering::Relaxed) && logged.elapsed() >= Duration::from_secs(5) {
                    let secs = logged.elapsed().as_secs_f32();
                    tracing::info!(
                        mixer_frames_per_s = stats.0 as f32 / secs,
                        dropped = stats.1,
                        peak_db = 20.0 * stats.2.max(1e-9).log10(),
                        speaker_peak_db = 20.0 * speaker_peak.max(1e-9).log10(),
                        route6 = ROUTED.swap(0, Ordering::Relaxed),
                        played_per_s = played as f32 / secs,
                        starved,
                        gain_db = format_args!(
                            "{:.1}",
                            20.0 * f32::from_bits(GAIN.load(Ordering::Relaxed)).log10()
                        ),
                        clipped_pct = format_args!(
                            "{:.1}",
                            100.0 * clips as f32 / samples.max(1) as f32
                        ),
                        limiter = LIMITER.load(Ordering::Relaxed),
                        "haptics: levels"
                    );
                    samples = 0;
                    clips = 0;
                    logged = Instant::now();
                    played = 0;
                    starved = 0;
                }
            }
            let _ = client.Stop();
            Ok(())
        }
    }
}

/// Hooks the mixer when `LEONIDA_DS_HAPTICS` is on (default on when a PlayStation
/// controller is detected; `0` disables), once, in the main image.
#[cfg(windows)]
pub(super) fn install() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(base) = crate::runtime::main_image() else {
        return;
    };
    // SAFETY: called while the HLE modules are set up, before the title runs.
    unsafe { apply_asked(base, crate::runtime::image_size(base)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_order_and_drops_oldest() {
        let mut r = Ring::new(4);
        r.push(&[1.0, 2.0, 3.0], &[-1.0, -2.0, -3.0]);
        r.push(&[4.0, 5.0], &[-4.0, -5.0]);
        assert_eq!(r.dropped, 1);
        assert_eq!(r.frames, 2);
        assert_eq!(r.peak, 5.0);
        let mut out = [[0.0; 2]; 8];
        assert_eq!(r.pop_into(&mut out), 4);
        assert_eq!(
            out[..4],
            [[2.0, -2.0], [3.0, -3.0], [4.0, -4.0], [5.0, -5.0]]
        );
        assert_eq!(r.pop_into(&mut out), 0);
        r.push(&[1.0, 2.0, 3.0], &[0.0; 3]);
        r.trim(1);
        assert_eq!(r.pop_into(&mut out), 1);
        assert_eq!(out[0], [3.0, 0.0]);
    }

    #[test]
    fn interleaves_on_channels_3_and_4() {
        let mut out = [9.0f32; 8];
        interleave(&[[0.1, -0.2], [0.5, 0.9]], &[], 2.0, 1.0, 4, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.2, -0.4, 0.0, 0.0, 1.0, 1.0]);
        // Fewer than 4 channels: nothing is played.
        let mut out = [9.0f32; 4];
        interleave(&[[0.1, 0.2], [0.3, 0.4]], &[], 1.0, 1.0, 2, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_names() {
        assert!(player::is_dualsense(
            "Speakers (DualSense Wireless Controller)"
        ));
        assert!(player::is_dualsense("Speakers (Wireless Controller)"));
        assert!(!player::is_dualsense("Speakers (Realtek(R) Audio)"));
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_selection_skips_failing_and_stereo_endpoints_to_reach_usb_4ch() {
        let candidates = vec![
            (0u32, "Speakers (Realtek(R) Audio)".to_owned()),
            (1u32, "Speakers (Wireless Controller)".to_owned()),
            (2u32, "Headset (Wireless Controller)".to_owned()),
            (3u32, "Speakers (DualSense Wireless Controller)".to_owned()),
        ];
        let picked = player::select_endpoint(candidates, |&id| match id {
            1 => Err("AUDCLNT_E_DEVICE_INVALIDATED"),
            2 => Ok(2),
            3 => Ok(4),
            other => panic!("non-DualSense endpoint {other} should not be probed"),
        });
        assert_eq!(picked, Some(3u32));

        // When every matching candidate fails or is non-4-channel, returns None cleanly.
        let none = player::select_endpoint(
            vec![
                (10u32, "Speakers (Wireless Controller)".to_owned()),
                (11u32, "Headset (DualSense Wireless Controller)".to_owned()),
            ],
            |&id| if id == 10 { Err("unavailable") } else { Ok(2) },
        );
        assert_eq!(none, None);
    }

    /// Players hand their log over, and what Windows calls a device can be a person's name: no line has it.
    #[test]
    fn no_line_of_the_log_has_an_endpoints_name() {
        let source = include_str!("haptics.rs").replace("\r\n", "\n");
        let player = &source[source.find("mod player {").unwrap()..source.find("mod tests {").unwrap()];
        let lines: Vec<&str> = player.split("tracing::").skip(1).map(|l| &l[..l.find(");").unwrap()]).collect();
        assert!(lines.len() > 8, "{}", lines.len());
        for line in lines {
            let mut words = line.split(|c: char| !c.is_alphanumeric() && c != '_');
            assert!(!words.any(|word| matches!(word, "name" | "FRIENDLY_NAME")), "{line}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn wake_player_interrupts_reconnect_wait_promptly() {
        use std::time::{Duration, Instant};

        let seq = wake_seq();
        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            wake_player();
        });
        let started = Instant::now();
        wait_for_retry(seq, Duration::from_secs(3));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "retry wait should wake promptly on USB reconnect or shutdown"
        );
        waker.join().unwrap();
    }

    #[test]
    fn haptics_env_parser_trims_whitespace() {
        assert_eq!(parse_haptics_setting(None), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("   ")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("0")), HapticsSetting::Off);
        // Windows cmd `set LEONIDA_DS_HAPTICS=0 && ...` leaves a trailing space.
        assert_eq!(parse_haptics_setting(Some("0 ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some(" off ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("FALSE")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("1")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some("1 ")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some(" true ")), HapticsSetting::ForceOn);
    }

    #[test]
    fn gain_from_text_clamps_to_safe_range_and_falls_back_on_invalid_input() {
        let db = |v: f32| 10f32.powf(v / 20.0);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(gain_from_text(Some("40")), db(24.0)));
        assert!(close(gain_from_text(Some("-100")), db(-24.0)));
        assert!(close(gain_from_text(Some(" 8 ")), db(8.0)));
        assert!(close(gain_from_text(Some("20")), db(20.0)));
        assert!(close(gain_from_text(Some("0")), 1.0));
        for junk in [None, Some(""), Some("x"), Some("NaN"), Some("inf")] {
            assert!(close(gain_from_text(junk), db(DEFAULT_GAIN_DB)), "{junk:?}");
        }
    }

    #[test]
    fn title_slider_mutes_haptics_and_discards_pending_data() {
        use super::super::Feedback;

        // Run in an isolated child process so the global feedback generation
        // and ring never race parallel tests.
        const CHILD: &str = "LEONIDA_TEST_CONTROLLER_FEEDBACK";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let apply = |strength: u32| {
            let mut block = [0u8; leonida_game::settings::BLOCK_SIZE];
            block[0x230..0x234].copy_from_slice(&strength.to_le_bytes());
            // SAFETY: private complete settings block, no title initialized.
            unsafe { crate::settings::applying(block.as_mut_ptr()) };
        };
        apply(10);
        let original = Feedback::current();
        assert!(original.allows());
        let mut ring = Ring::new(8);
        ring.push(&[1.0], &[1.0]);
        *lock() = Some(ring);

        // Dragging the in-game slider to 0 mutes the stream and flushes the ring.
        apply(0);
        assert!(!Feedback::current().enabled());
        assert!(!original.allows());
        assert_eq!(lock().as_ref().unwrap().len, 0);

        // Back to 1: new frames play, a generation from before the mute does not.
        apply(1);
        assert!(Feedback::current().allows());
        assert!(!original.allows());
    }

    #[test]
    fn speaker_plays_on_channels_1_and_2_beside_the_haptics() {
        let mut out = [9.0f32; 12];
        interleave(
            &[[0.1, -0.2]],
            &[[0.25, 0.25], [-0.5, -0.5], [0.8, 0.8]],
            2.0,
            2.0,
            4,
            &mut out,
        );
        assert_eq!(
            out,
            [0.5, 0.5, 0.2, -0.4, -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]
        );
        let mut out = [9.0f32; 4];
        interleave(&[], &[[0.3, 0.3], [0.4, 0.4]], 1.0, 1.0, 2, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn limiter_holds_peaks_under_the_ceiling_and_leaves_quiet_frames_alone() {
        let mut lim = Limiter::new(RATE);
        // Quiet: the gain only.
        let mut quiet = [[0.1f32, -0.05]; 64];
        lim.process(&mut quiet, 2.0);
        assert!(quiet.iter().all(|f| (f[0] - 0.2).abs() < 1e-6 && (f[1] + 0.1).abs() < 1e-6));
        // Loud: never past the ceiling, the sign and the stereo balance kept.
        let mut loud: Vec<[f32; 2]> =
            (0..960).map(|i| { let x = (i as f32 * 0.05).sin(); [x, -0.5 * x] }).collect();
        lim.process(&mut loud, 4.0);
        for f in &loud {
            assert!(f[0].abs() <= LIMIT_CEILING + 1e-6 && f[1].abs() <= LIMIT_CEILING + 1e-6);
            assert!((f[1] + 0.5 * f[0]).abs() < 1e-5);
        }
        // A loud event, then a quieter rumble half a second on: the peak is
        // held at the ceiling whatever the gain, the rumble after the release
        // gets all of it (where a flat cut left the gain nothing to change
        // once the events clipped).
        let tail = |gain: f32| {
            let mut l = Limiter::new(RATE);
            let mut frames: Vec<[f32; 2]> = (0..48_000)
                .map(|i| {
                    let a = if i < 480 { 0.5 } else { 0.05 };
                    let x = a * (i as f32 * 0.02).sin();
                    [x, x]
                })
                .collect();
            l.process(&mut frames, gain);
            frames[43_200..].iter().map(|f| f[0] * f[0]).sum::<f32>()
        };
        assert!(tail(4.0) > tail(2.0) * 3.5);
        // Releases back towards unity after the peak.
        lim.reset();
        assert_eq!(lim.env, 1.0);
    }

    #[test]
    fn clipped_counts_samples_past_full_scale() {
        assert_eq!(clipped(&[[0.5, -0.5], [0.3, 0.1]], 2.0), 0);
        assert_eq!(clipped(&[[0.6, -0.6], [0.3, 0.1]], 2.0), 2);
    }

    #[test]
    fn live_gain_updates_linear_scale_and_clamps() {
        set_gain_db(6.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 1.995_262).abs() < 1e-4);
        set_gain_db(100.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 10f32.powf(24.0 / 20.0)).abs() < 1e-4);
        set_gain_db(f32::NAN);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 10f32.powf(24.0 / 20.0)).abs() < 1e-4);
        set_gain_db(0.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn speaker_gain_defaults_to_unity_and_clamps() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(speaker_gain_from_text(None), 1.0));
        assert!(close(speaker_gain_from_text(Some("junk")), 1.0));
        assert!(close(speaker_gain_from_text(Some(" -6 ")), 10f32.powf(-6.0 / 20.0)));
        assert!(close(speaker_gain_from_text(Some("90")), 10f32.powf(24.0 / 20.0)));
    }

    #[repr(C, align(16))]
    struct FakeGroup([u8; GROUP_SIZE]);

    fn mono_from(channels: usize) -> Vec<[f32; 2]> {
        let buffers: Vec<Vec<f32>> = (0..channels)
            .map(|c| {
                (0..FRAME)
                    .map(|i| {
                        let base = if c == 2 { 0.9 } else { 0.01 * (c as f32 + 1.0) };
                        base - i as f32 * 1e-4
                    })
                    .collect()
            })
            .collect();
        let mut group = Box::new(FakeGroup([0; GROUP_SIZE]));
        for (c, buffer) in buffers.iter().enumerate() {
            let at = GROUP_BUFFERS + c * 8;
            group.0[at..at + 8].copy_from_slice(&(buffer.as_ptr() as u64).to_le_bytes());
        }
        group.0[GROUP_CHANNELS..GROUP_CHANNELS + 4]
            .copy_from_slice(&(channels as u32).to_le_bytes());
        let mut ring = Ring::new(RING);
        unsafe { take_mono(group.0.as_ptr() as usize, &mut ring) };
        let mut out = vec![[0f32; 2]; RING];
        let got = ring.pop_into(&mut out);
        out.truncate(got);
        out
    }

    #[test]
    fn pad_take_sends_channel_zero_to_both_sides_whatever_the_width() {
        for channels in [2, 6, 8] {
            let frames = mono_from(channels);
            assert_eq!(frames.len(), FRAME, "{channels} channels");
            for (i, frame) in frames.iter().enumerate() {
                let first = 0.01 - i as f32 * 1e-4;
                assert_eq!(*frame, [first, first], "{channels} channels, frame {i}");
            }
        }
    }

    #[test]
    fn pad_take_skips_an_empty_group() {
        assert!(mono_from(0).is_empty());
        let mut group = Box::new(FakeGroup([0; GROUP_SIZE]));
        group.0[GROUP_CHANNELS..GROUP_CHANNELS + 4].copy_from_slice(&2u32.to_le_bytes());
        let mut ring = Ring::new(RING);
        unsafe { take_mono(group.0.as_ptr() as usize, &mut ring) };
        assert_eq!(ring.len, 0);
    }

    const ROUTE_AT: usize = 0x7ff6_1234_5670;
    const SEND_AT: usize = 0x1_44de_7800;
    const CASE_AT: usize = 0x1_44de_6fbc;

    #[test]
    fn selector_six_is_the_exact_send_sequence() {
        let c = selector_six(ROUTE_AT, SEND_AT, CASE_AT);
        let expected: Vec<u8> = [
            &[0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51][..],
            &[0x48, 0x83, 0xec, 0x48],
            &[0xc5, 0xf8, 0x11, 0x44, 0x24, 0x20],
            &[0xc5, 0xf8, 0x11, 0x4c, 0x24, 0x30],
            &[0x48, 0xb8],
            &(ROUTE_AT as u64).to_le_bytes(),
            &[0x8b, 0x08],
            &[0xc5, 0xca, 0x58, 0xce],
            &[0x49, 0x89, 0xf8],
            &[0x45, 0x31, 0xc9],
            &[0x48, 0xb8],
            &(SEND_AT as u64).to_le_bytes(),
            &[0xff, 0xd0],
            &[0xc5, 0xf8, 0x10, 0x44, 0x24, 0x20],
            &[0xc5, 0xf8, 0x10, 0x4c, 0x24, 0x30],
            &[0x48, 0x83, 0xc4, 0x48],
            &[0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58],
            &[0xff, 0x25, 0, 0, 0, 0],
            &(CASE_AT as u64).to_le_bytes(),
        ]
        .concat();
        assert_eq!(c.len(), SELECTOR_SIX_LEN);
        assert_eq!(c[..], expected[..]);
    }

    #[test]
    fn selector_six_keeps_the_stack_and_registers_whole() {
        let c = selector_six(ROUTE_AT, SEND_AT, CASE_AT);
        let pushes = [&c[0..1], &c[1..2], &c[2..3], &c[3..5], &c[5..7]];
        let pops = [&c[73..75], &c[75..77], &c[77..78], &c[78..79], &c[79..80]];
        let reg = |code: &[u8], op: u8| match code {
            [r] => (false, r - op),
            [0x41, r] => (true, r - op),
            other => panic!("not a push or pop: {other:02x?}"),
        };
        let pushed: Vec<_> = pushes.iter().map(|code| reg(code, 0x50)).collect();
        let mut popped: Vec<_> = pops.iter().map(|code| reg(code, 0x58)).collect();
        popped.reverse();
        assert_eq!(pushed, popped);
        assert_eq!(
            pushed,
            [(false, 0), (false, 1), (false, 2), (true, 0), (true, 1)]
        );
        let frame = usize::from(c[10]);
        assert_eq!(c[7..10], [0x48, 0x83, 0xec]);
        assert_eq!(c[69..72], [0x48, 0x83, 0xc4]);
        assert_eq!(usize::from(c[72]), frame);
        assert_eq!((pushed.len() * 8 + frame) % 16, 0);
        for (save, load) in [(11, 57), (17, 63)] {
            assert_eq!(c[save + 2], 0x11);
            assert_eq!(c[load + 2], 0x10);
            assert_eq!(c[save + 3..save + 6], c[load + 3..load + 6]);
            let disp = usize::from(c[save + 5]);
            assert!(disp >= 0x20, "a save inside the callee's shadow space");
            assert!(disp + 16 <= frame, "a save outside the frame");
        }
        assert!(c[22].abs_diff(c[16]) >= 16);
        assert_eq!(i32::from_le_bytes(c[82..86].try_into().unwrap()), 0);
    }

    #[test]
    fn route_six_branch_reaches_only_within_rel32() {
        let at = 0x1_44de_6bc0usize;
        assert_eq!(
            branch_to(at, 0x1_44de_6fbc),
            Some([0x0f, 0x84, 0xf6, 0x03, 0x00, 0x00])
        );
        assert_eq!(branch_to(ROUTE6_BRANCH, ROUTE6_CASE).unwrap().len(), ROUTE6_BRANCH_LEN);
        let below = at - 0x4000_0000;
        let je = branch_to(at, below).unwrap();
        assert_eq!(je[..2], [0x0f, 0x84]);
        let rel = i32::from_le_bytes(je[2..].try_into().unwrap());
        assert_eq!(at as i64 + 6 + i64::from(rel), below as i64);
        assert!(branch_to(at, at + 6 + i32::MAX as usize + 1).is_none());
        assert!(branch_to(at, at + 6 - i32::MAX as usize - 2).is_none());
    }

    #[test]
    fn radio_stub_is_laid_out_as_written() {
        let (at, flag, back) = (0x1_0000_0060usize, 0x1_0000_0048usize, 0x1_40b9_a3c6usize);
        // Nine bytes of ours in the place of the title's store.
        let store = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let c = radio_stub(at, flag, back, &store).unwrap();
        assert_eq!(c[..9], store);
        let disp = i32::from_le_bytes(c[11..15].try_into().unwrap()) as i64;
        assert_eq!(at as i64 + 19 + disp, flag as i64);
        assert_eq!((c[19], 21 + c[20] as usize), (0x74, 30));
        assert_eq!(c[21..30], RADIO_ROUTE_STORE);
        assert_eq!(c[30..36], [0xff, 0x25, 0, 0, 0, 0]);
        assert_eq!(
            u64::from_le_bytes(c[36..44].try_into().unwrap()),
            back as u64
        );
        assert_eq!(RADIO_GROUP_STORE_NEXT, RADIO_GROUP_STORE + store.len());
        assert!(radio_stub(0x1_0000_0000, 0x4_0000_0000, back, &store).is_none());
    }

    #[test]
    fn each_emitter_restarts_once_per_change() {
        let mut seen = Vec::new();
        assert!(!radio_needs_restart(&mut seen, 0x10, 0));
        assert!(radio_needs_restart(&mut seen, 0x10, 1));
        assert!(!radio_needs_restart(&mut seen, 0x10, 1));
        assert!(radio_needs_restart(&mut seen, 0x20, 1));
        assert!(radio_needs_restart(&mut seen, 0x10, 2));
        assert!(!radio_needs_restart(&mut seen, 0x10, 2));
        for e in 0..100 {
            radio_needs_restart(&mut seen, 0x1000 + e, 2);
        }
        assert_eq!(seen.len(), RADIO_SEEN_MAX);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped without.
    #[test]
    fn every_place_is_the_builds() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len);
        for (at, code) in [
            (OUTPUT_STEP, OUTPUT_PROLOGUE),
            (REGISTER_GROUP, REGISTER_GROUP_PROLOGUE),
            (CREATE_GROUP, CREATE_GROUP_PROLOGUE),
            (ROUTE_REWRITE, ROUTE_REWRITE_CODE),
            (SEND, SEND_PROLOGUE),
            (RADIO_GROUP_STORE, RADIO_GROUP_STORE_CODE),
            (RADIO_UPDATE, RADIO_UPDATE_PROLOGUE),
            (SOUND_OF_HANDLE, SOUND_OF_HANDLE_PROLOGUE),
            (SOUND_STOP, SOUND_STOP_PROLOGUE),
        ] {
            assert!(there(at, code.length()).is_some_and(|found| code.is(found)), "title+{at:#x}");
        }
        assert_eq!(there(PAD_HAPTICS_TAIL, 5), Some(&PAD_HAPTICS_TAIL_JUMP[..]));
        let branch = branch_to(ROUTE6_BRANCH, ROUTE6_CASE).unwrap();
        assert_eq!(there(ROUTE6_BRANCH, ROUTE6_BRANCH_LEN), Some(&branch[..]));
    }

    #[test]
    fn route_rewrite_and_jump_table_are_the_build_s() {
        // `mov edi, 2`, then the jump to what follows.
        let mut rewrite = [0xbf, 2, 0, 0, 0, 0, 0, 0, 0, 0];
        rewrite[5..].copy_from_slice(&jump_near(ROUTE_REWRITE + 5, ROUTE_REWRITE_NEXT));
        assert!(ROUTE_REWRITE_CODE.is(&rewrite));
        let rel = i32::from_le_bytes(PAD_HAPTICS_TAIL_JUMP[1..].try_into().unwrap());
        assert_eq!(PAD_HAPTICS_TAIL as i64 + 5 + i64::from(rel), REGISTER_GROUP as i64);
        assert_eq!((ROUTE_SPEAKER, ROUTE_HAPTICS), (6, 7));
    }

    static FAKE_CREATED: AtomicU32 = AtomicU32::new(0);
    static FAKE_REGISTERED: AtomicUsize = AtomicUsize::new(0);
    static FAKE_GROUPS: AtomicUsize = AtomicUsize::new(0);

    const FAKE_PAD_ID: u32 = 23;

    unsafe extern "system" fn fake_create(
        _manager: usize,
        name: *const u8,
        channels: u32,
        _a: u8,
        _b: u8,
        _c: i32,
    ) -> usize {
        let name = unsafe { std::ffi::CStr::from_ptr(name.cast()) };
        assert_eq!(name, c"Pad");
        assert_eq!(channels, 2);
        FAKE_CREATED.fetch_add(1, Ordering::SeqCst);
        FAKE_GROUPS.load(Ordering::SeqCst) + FAKE_PAD_ID as usize * GROUP_SIZE
    }

    unsafe extern "system" fn fake_register(_manager: usize, group: usize) -> usize {
        FAKE_REGISTERED.store(group, Ordering::SeqCst);
        0
    }

    fn fake_manager(count: u32, capacity: u32, groups: usize) -> Vec<u64> {
        let mut manager = vec![0u64; REGISTERED_COUNT / 8 + 1];
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(manager.as_mut_ptr().cast::<u8>(), manager.len() * 8)
        };
        bytes[GROUP_CAPACITY..GROUP_CAPACITY + 4].copy_from_slice(&capacity.to_le_bytes());
        bytes[GROUP_COUNT..GROUP_COUNT + 4].copy_from_slice(&count.to_le_bytes());
        bytes[GROUPS..GROUPS + 8].copy_from_slice(&(groups as u64).to_le_bytes());
        manager
    }

    #[test]
    fn pad_route_starts_unset_and_follows_the_pad_group() {
        const CHILD: &str = "LEONIDA_TEST_PAD_ROUTE";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        assert_eq!(PAD_ROUTE.load(Ordering::SeqCst), u32::MAX);
        assert_eq!(PAD_CHANNELS, 2);
        let route_slot = AtomicU32::new(2);
        let radio_slot = AtomicU32::new(0);
        ROUTE_SLOT.store(std::ptr::from_ref(&route_slot) as usize, Ordering::SeqCst);
        RADIO_SLOT.store(std::ptr::from_ref(&radio_slot) as usize, Ordering::SeqCst);
        ACTIVE.store(true, Ordering::SeqCst);
        SPEAKER.store(true, Ordering::SeqCst);
        RADIO.store(true, Ordering::SeqCst);
        set_playing(true);
        assert_eq!(speaker_route(0, 6, 0), 0);
        assert_eq!(route_slot.load(Ordering::SeqCst), 2);
        assert_eq!(radio_slot.load(Ordering::SeqCst), 0);

        let groups = vec![0u8; (FAKE_PAD_ID as usize + 1) * GROUP_SIZE];
        let groups = groups.as_ptr() as usize;
        FAKE_GROUPS.store(groups, Ordering::SeqCst);
        let full = fake_manager(4, 4, groups);
        unsafe { make_pad_group(full.as_ptr() as usize, fake_create, fake_register) };
        assert_eq!(FAKE_CREATED.load(Ordering::SeqCst), 0);
        assert_eq!(PAD_ROUTE.load(Ordering::SeqCst), u32::MAX);

        let manager = fake_manager(4, 64, groups);
        unsafe { make_pad_group(manager.as_ptr() as usize, fake_create, fake_register) };
        let group = groups + FAKE_PAD_ID as usize * GROUP_SIZE;
        assert_eq!(FAKE_CREATED.load(Ordering::SeqCst), 1);
        assert_eq!(FAKE_REGISTERED.load(Ordering::SeqCst), group);
        assert_eq!(PAD_ROUTE.load(Ordering::SeqCst), FAKE_PAD_ID);
        assert_eq!(PAD_GROUP.load(Ordering::SeqCst), group);
        assert_eq!(speaker_route(0, 6, 0), FAKE_PAD_ID as i32);
        assert_eq!(route_slot.load(Ordering::SeqCst), 6);
        assert_eq!(radio_slot.load(Ordering::SeqCst), 1);

        unsafe { make_pad_group(manager.as_ptr() as usize, fake_create, fake_register) };
        assert_eq!(FAKE_CREATED.load(Ordering::SeqCst), 1);

        let generation = RADIO_GEN.load(Ordering::SeqCst);
        set_playing(false);
        assert_eq!(speaker_route(0, 6, 0), 0);
        assert_eq!(route_slot.load(Ordering::SeqCst), 2);
        assert_eq!(radio_slot.load(Ordering::SeqCst), 0);
        assert_ne!(RADIO_GEN.load(Ordering::SeqCst), generation);
        assert_eq!(PAD_ROUTE.load(Ordering::SeqCst), FAKE_PAD_ID);

        set_playing(true);
        SPEAKER.store(false, Ordering::SeqCst);
        assert_eq!(speaker_route(0, 6, 0), 0);
        assert_eq!(route_six(), 2);
        SPEAKER.store(true, Ordering::SeqCst);
        RADIO.store(false, Ordering::SeqCst);
        assert_eq!(route_six(), 6);
        assert!(!radio_on());
        RADIO.store(true, Ordering::SeqCst);
        ACTIVE.store(false, Ordering::SeqCst);
        assert_eq!(speaker_route(0, 6, 0), 0);
        assert_eq!(route_six(), 2);
        ROUTE_SLOT.store(0, Ordering::SeqCst);
        RADIO_SLOT.store(0, Ordering::SeqCst);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    mod selector_six_runs {
        use super::super::selector_six;
        use std::sync::atomic::{AtomicU32, Ordering};

        #[repr(C)]
        #[derive(Default)]
        #[allow(dead_code)]
        struct Probe {
            stub: u64,
            sends: u64,
            gain: f32,
            pad0: u32,
            regs_in: [u64; 5],
            xmm_in: [u64; 2],
            regs_out: [u64; 5],
            xmm_out: [u64; 2],
            rsp_out: u64,
            rdi_out: u64,
            xmm6_out: u32,
            pad1: u32,
            send_group: u32,
            send_gain: f32,
            send_channel: u64,
            send_sends: u64,
            send_rsp: u64,
            send_calls: u64,
            rsp_in: u64,
        }

        const _: () = {
            assert!(std::mem::offset_of!(Probe, regs_in) == 0x18);
            assert!(std::mem::offset_of!(Probe, xmm_in) == 0x40);
            assert!(std::mem::offset_of!(Probe, regs_out) == 0x50);
            assert!(std::mem::offset_of!(Probe, xmm_out) == 0x78);
            assert!(std::mem::offset_of!(Probe, rsp_out) == 0x88);
            assert!(std::mem::offset_of!(Probe, xmm6_out) == 0x98);
            assert!(std::mem::offset_of!(Probe, send_group) == 0xa0);
            assert!(std::mem::offset_of!(Probe, send_calls) == 0xc0);
            assert!(std::mem::offset_of!(Probe, rsp_in) == 0xc8);
        };

        #[unsafe(naked)]
        unsafe extern "C" fn enter(_probe: *mut Probe) {
            core::arch::naked_asm!(
                "push rbx",
                "push rbp",
                "push rdi",
                "push rsi",
                "push r12",
                "push r13",
                "push r14",
                "push r15",
                "sub rsp, 0x18",
                "vmovups xmmword ptr [rsp], xmm6",
                "mov r12, rcx",
                "mov rdi, qword ptr [r12 + 0x08]",
                "vmovd xmm6, dword ptr [r12 + 0x10]",
                "vmovq xmm0, qword ptr [r12 + 0x40]",
                "vmovq xmm1, qword ptr [r12 + 0x48]",
                "mov rax, qword ptr [r12 + 0x18]",
                "mov rcx, qword ptr [r12 + 0x20]",
                "mov rdx, qword ptr [r12 + 0x28]",
                "mov r8, qword ptr [r12 + 0x30]",
                "mov r9, qword ptr [r12 + 0x38]",
                "mov qword ptr [r12 + 0xc8], rsp",
                "jmp qword ptr [r12]",
            )
        }

        #[unsafe(naked)]
        unsafe extern "C" fn fake_send() {
            core::arch::naked_asm!(
                "mov dword ptr [r12 + 0xa0], ecx",
                "vmovd dword ptr [r12 + 0xa4], xmm1",
                "mov qword ptr [r12 + 0xa8], r9",
                "mov qword ptr [r12 + 0xb0], r8",
                "mov qword ptr [r12 + 0xb8], rsp",
                "inc qword ptr [r12 + 0xc0]",
                "mov qword ptr [rsp + 0x08], -1",
                "mov qword ptr [rsp + 0x10], -1",
                "mov qword ptr [rsp + 0x18], -1",
                "mov qword ptr [rsp + 0x20], -1",
                "mov rax, -1",
                "mov rcx, -1",
                "mov rdx, -1",
                "mov r8, -1",
                "mov r9, -1",
                "vpcmpeqd xmm0, xmm0, xmm0",
                "vpcmpeqd xmm1, xmm1, xmm1",
                "ret",
            )
        }

        #[unsafe(naked)]
        unsafe extern "C" fn fake_case() {
            core::arch::naked_asm!(
                "mov qword ptr [r12 + 0x50], rax",
                "mov qword ptr [r12 + 0x58], rcx",
                "mov qword ptr [r12 + 0x60], rdx",
                "mov qword ptr [r12 + 0x68], r8",
                "mov qword ptr [r12 + 0x70], r9",
                "vmovq qword ptr [r12 + 0x78], xmm0",
                "vmovq qword ptr [r12 + 0x80], xmm1",
                "mov qword ptr [r12 + 0x88], rsp",
                "mov qword ptr [r12 + 0x90], rdi",
                "vmovd dword ptr [r12 + 0x98], xmm6",
                "vmovups xmm6, xmmword ptr [rsp]",
                "add rsp, 0x18",
                "pop r15",
                "pop r14",
                "pop r13",
                "pop r12",
                "pop rsi",
                "pop rdi",
                "pop rbp",
                "pop rbx",
                "ret",
            )
        }

        fn run(stub: usize, gain: f32) -> Probe {
            let mut probe = Probe {
                stub: stub as u64,
                sends: 0x5e4d_5e4d_0000_0010,
                gain,
                regs_in: [
                    0x1111_0000_0000_00aa,
                    0x2222_0000_0000_00cc,
                    0x3333_0000_0000_00dd,
                    0x4444_0000_0000_0088,
                    0x5555_0000_0000_0099,
                ],
                xmm_in: [0x3f80_0000_4000_0000, 0x4040_0000_4080_0000],
                ..Probe::default()
            };
            unsafe { enter(&mut probe) };
            probe
        }

        #[test]
        fn selector_six_sends_twice_the_gain_on_channel_zero_and_resumes_the_case() {
            use windows_sys::Win32::System::Memory::{
                MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
                VirtualFree,
            };
            let route = AtomicU32::new(u32::MAX);
            let code = selector_six(
                std::ptr::from_ref(&route) as usize,
                fake_send as unsafe extern "C" fn() as usize,
                fake_case as unsafe extern "C" fn() as usize,
            );
            let page = unsafe {
                VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
            };
            assert!(!page.is_null());
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len()) };
            for (group, gain) in [(u32::MAX, 0.75f32), (17, 0.3)] {
                route.store(group, Ordering::SeqCst);
                let p = run(page as usize, gain);
                assert_eq!(p.send_calls, 1);
                assert_eq!(p.send_group, group);
                assert_eq!(p.send_gain, gain + gain);
                assert_eq!(p.send_channel, 0);
                assert_eq!(p.send_sends, p.sends);
                assert_eq!(p.regs_out, p.regs_in);
                assert_eq!(p.xmm_out, p.xmm_in);
                assert_eq!(p.rdi_out, p.sends);
                assert_eq!(p.xmm6_out, gain.to_bits());
                assert_eq!(p.rsp_in % 16, 0);
                assert_eq!(p.rsp_out, p.rsp_in);
                assert_eq!((p.send_rsp + 8) % 16, 0);
                assert_eq!(p.send_rsp + 8, p.rsp_in - 5 * 8 - 0x48);
            }
            unsafe { VirtualFree(page, 0, MEM_RELEASE) };
        }
    }
}
