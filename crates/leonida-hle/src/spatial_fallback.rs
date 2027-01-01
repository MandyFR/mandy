//! Diagnostic and fallback detour for the title's spatial audio endpoint
//! initializer (`leonida_game::hooks::SpatialAudioInit`, `0x1E7_F580` on 1.0.2.1).
//!
//! On setups where the default playback device is a virtual audio router (such
//! as SteelSeries GG Sonar, #2451) or rejects `ISpatialAudioClient` (#3044),
//! the title's initializer returns 0, leaving `manager+0x52C == 0` and running
//! completely silent.
//!
//! Fast path: calls the original initializer and returns on success. If the
//! same endpoint repeatedly breaks off after a short time, try it in stereo
//! first. This preference ends when the output changes.
//!
//! Failure path (`ret == 0`):
//! 1. Probes the failed `IMMDevice` to emit one structured `tracing::warn!`
//!    naming the failing read-only COM step and `HRESULT` when
//!    `Activate(ISpatialAudioClient)`, `GetSupportedAudioObjectFormatEnumerator`,
//!    `GetCount`, `GetFormat(0)`, or `IsAudioObjectFormatSupported` fails, or
//!    explicitly notes that failure occurred later during stream activation
//!    (`hresult = unavailable`) when all read-only probes succeed.
//! 2. If the device passed `Activate(ISpatialAudioClient)` and reported
//!    `GetCount() > 0`, retries once on the same device with `*force_stereo = 1`
//!    (restoring the previous byte on failure, or at the next
//!    initialization).
//! 3. Otherwise enumerates active render endpoints, ranks working spatial
//!    physical endpoints (headphones/headsets, speakers, other physical outputs,
//!    then virtual/unknown) ahead of broken/virtual ones, and retries the
//!    title's initializer on each viable candidate until one succeeds.
//!
//! A controller's output is the last choice and only ever opened in stereo
//! ([`open`]), whoever asks for it: its other two channels are its vibration
//! motors.
//!
//! With `LEONIDA_AUDIO_FALLBACK_GUARD` (on by default, `0` turns it off): the title calls the
//! initializer again every 100 ms for as long as no output starts (a playback
//! device being removed, such as a controller's headset jack). A pass that
//! recovers nothing is then not repeated for [`RECOVERY_BACKOFF`], two passes
//! never run at once, and the initializer is called again only on a manager
//! its cleanup left empty (see [`may_reenter`]). Source: `docs/credits.md`.

use std::cmp::Reverse;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::modules::gameinput::endpoint::Container;

/// Signature of the title's spatial audio initializer (`0x1E7_F580` on 1.0.2.1).
///
/// Register layout verified from disassembly:
/// - `rcx`: `this`
/// - `rdx`: `IMMDevice*`
/// - `r8d`: `headphones` flag (`0` or `1`)
/// - `r9d`: `device_changed` flag (`0` or `1`)
/// - `[rsp+0x28]`: `config` pointer
/// - `eax`: `1` on success, `0` on failure
pub type SpatialInitFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, *const c_void) -> u32;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FORCE_STEREO_ADDR: AtomicUsize = AtomicUsize::new(0);

/// Installs the detour for [`leonida_game::hooks::SpatialAudioInit`] before any
/// title thread runs.
///
/// # Safety
/// `base` is the mapped title image matching `spec`, and no title thread is
/// running yet.
pub unsafe fn install(
    base: usize,
    spec: &leonida_game::hooks::SpatialAudioInit,
) -> Result<(), leonida_loader::DetourError> {
    FORCE_STEREO_ADDR.store(base + spec.force_stereo_rva, Ordering::Release);
    // SAFETY: the caller's.
    if unsafe { spec.changed.stands(base) } {
        CHANGED_NOTE.store(spec.manager_in_engine - spec.changed_note, Ordering::Release);
        ENGINE_BEFORE.store(spec.manager_in_engine, Ordering::Release);
        ENGINE_AT.store(base + spec.engine, Ordering::Release);
        CHANGED.store(base + spec.changed.rva, Ordering::Release);
    } else {
        tracing::warn!("audio: the game's sound does not follow headphones plugged into a controller later: the title's code is not the expected one");
    }
    // SAFETY: caller guarantees `base` matches `spec` and no title code runs yet.
    unsafe {
        leonida_loader::detour(
            base + spec.init.rva,
            &spec.init.entry,
            spec.init.rip_relative,
            hook_spatial_init as *const () as usize,
            &ORIGINAL,
        )
    }
}

/// Summary of an active render endpoint used by the pure candidate selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateInfo {
    /// Enumeration index in the `IMMDeviceCollection`.
    pub index: usize,
    /// Endpoint ID (`IMMDevice::GetId`), if readable.
    pub id: Option<String>,
    /// What the log says of it: its kind and its bus, not its name in Windows.
    pub said: String,
    /// `EndpointFormFactor` (`PKEY_AudioEndpoint_FormFactor`), if readable.
    pub form_factor: Option<u32>,
    /// Whether `Activate(ISpatialAudioClient)` and format enumeration succeeded.
    pub spatial_ok: bool,
    /// Number of formats returned by `IAudioFormatEnumerator::GetCount`.
    pub format_count: u32,
    /// Whether it is a PlayStation controller's.
    pub controller: bool,
}

/// Priority tier for Windows `EndpointFormFactor` values.
///
/// Lower values are preferred:
/// - `0`: `Headphones` (3), `Headset` (5)
/// - `1`: `Speakers` (1)
/// - `2`: Other known physical outputs (`LineLevel` 2, `Handset` 6,
///   `UnknownDigitalPassthrough` 7, `SPDIF` 8, `DigitalAudioDisplayDevice` 9)
/// - `3`: `RemoteNetworkDevice` (0), `UnknownFormFactor` (10), unreadable, or
///   virtual endpoints
pub fn form_factor_rank(form_factor: Option<u32>) -> u8 {
    match form_factor {
        Some(3 | 5) => 0,
        Some(1) => 1,
        Some(2 | 6 | 7 | 8 | 9) => 2,
        _ => 3,
    }
}

/// Maps `EndpointFormFactor` to the title's `headphones` argument (`r8d`),
/// preserving `original_headphones` when the form factor is unknown/unreadable.
pub fn headphones_flag_for_form_factor(form_factor: Option<u32>, original_headphones: u32) -> u32 {
    match form_factor {
        Some(3 | 5) => 1,
        Some(1 | 2 | 7 | 8 | 9) => 0,
        _ => original_headphones,
    }
}

/// Filters and orders active render endpoint candidates for spatial fallback.
///
/// Skips:
/// - the already-failed default endpoint ID (if known)
/// - any endpoint that failed `ISpatialAudioClient` activation or reported 0
///   supported audio object formats
///
/// Orders viable endpoints by, controllers after all others:
/// 1. Physical form factor tier (`Headphones`/`Headset` -> `Speakers` ->
///    other physical outputs -> `UnknownFormFactor`/virtual)
/// 2. Higher supported spatial format count first
/// 3. Original enumeration index as a deterministic tie-breaker
pub fn rank_fallback_candidates(
    candidates: &[CandidateInfo],
    failed_id: Option<&str>,
) -> Vec<usize> {
    let mut viable: Vec<&CandidateInfo> = candidates
        .iter()
        .filter(|c| c.spatial_ok && c.format_count > 0)
        .filter(|c| match (failed_id, c.id.as_deref()) {
            (Some(bad), Some(id)) => !id.eq_ignore_ascii_case(bad),
            _ => true,
        })
        .collect();
    viable.sort_by_key(|c| {
        (
            c.controller,
            form_factor_rank(c.form_factor),
            Reverse(c.format_count),
            c.index,
        )
    });
    viable.into_iter().map(|c| c.index).collect()
}

/// Temporarily sets `*force_stereo_ptr = 1` when it is currently `0`, runs
/// `call`, and restores the previous byte if `call` fails (`ret & 0xFF == 0`).
///
/// Returns `0` without calling `call` if `force_stereo_ptr` is null or already
/// non-zero.
///
/// # Safety
/// If non-null, `force_stereo_ptr` must point to a valid, writable `u8`.
pub unsafe fn retry_with_force_stereo<F>(force_stereo_ptr: *mut u8, call: F) -> u32
where
    F: FnOnce() -> u32,
{
    if force_stereo_ptr.is_null() {
        return 0;
    }
    // SAFETY: caller guarantees `force_stereo_ptr` is valid and writable.
    let prev = unsafe { force_stereo_ptr.read_volatile() };
    if prev != 0 {
        return 0;
    }
    // SAFETY: as above.
    unsafe { force_stereo_ptr.write_volatile(1) };
    let ret = call();
    if ret & 0xFF == 0 {
        // SAFETY: as above.
        unsafe { force_stereo_ptr.write_volatile(prev) };
    }
    ret
}

/// `LEONIDA_AUDIO_FALLBACK_GUARD`: the bounds on recovery passes; on by
/// default, read once.
fn guarded() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_AUDIO_FALLBACK_GUARD");
        if on {
            tracing::info!("audio: spatial fallback passes are bounded (LEONIDA_AUDIO_FALLBACK_GUARD)");
        }
        on
    })
}

/// Whether this module forced stereo for the output the title was last set up on.
static TEMPORARY_STEREO: AtomicBool = AtomicBool::new(false);

/// Give the title back its stereo switch before it chooses its next output.
///
/// # Safety
/// As [`retry_with_force_stereo`].
unsafe fn end_temporary_stereo(force_stereo_ptr: *mut u8) {
    if TEMPORARY_STEREO.swap(false, Ordering::AcqRel) && !force_stereo_ptr.is_null() {
        // SAFETY: the caller's.
        unsafe { force_stereo_ptr.write_volatile(0) };
    }
}

/// Sets the title up on a controller's output with `call`, in stereo or not at
/// all: 0 without calling it when stereo cannot be asked for. Stereo that is
/// on already is left as it is, and stays when another output is chosen.
///
/// # Safety
/// As [`retry_with_force_stereo`].
unsafe fn open_controller(force_stereo_ptr: *mut u8, call: impl FnOnce() -> u32) -> u32 {
    // SAFETY: the caller's.
    if !force_stereo_ptr.is_null() && unsafe { force_stereo_ptr.read_volatile() } != 0 {
        return call();
    }
    // SAFETY: as above.
    unsafe { retry_with_temporary_stereo(force_stereo_ptr, call) }
}

/// Like [`retry_with_force_stereo`], but gives the switch back at the next init.
///
/// # Safety
/// As [`retry_with_force_stereo`].
unsafe fn retry_with_temporary_stereo(force_stereo_ptr: *mut u8, call: impl FnOnce() -> u32) -> u32 {
    // SAFETY: the caller's.
    let ret = unsafe { retry_with_force_stereo(force_stereo_ptr, call) };
    if ret & 0xFF != 0 {
        TEMPORARY_STEREO.store(true, Ordering::Release);
    }
    ret
}

/// The title's `aud_engine_output_changed_q` (0: not there), where its pointer
/// to the engine is, and how far before the manager the engine and its note are.
static CHANGED: AtomicUsize = AtomicUsize::new(0);
static ENGINE_AT: AtomicUsize = AtomicUsize::new(0);
static ENGINE_BEFORE: AtomicUsize = AtomicUsize::new(0);
static CHANGED_NOTE: AtomicUsize = AtomicUsize::new(0);

/// Has the title set its output up again, as when Windows says that the
/// playback device changed: whether it noted it, which it does not while it
/// sets one up. Nothing is asked of an engine that is not the title's any
/// more: it frees it as it closes, with our readers still there.
///
/// # Safety
/// `manager` is the title's audio manager, as the initializer was given it.
#[cfg(windows)]
unsafe fn choose_again(manager: usize) -> bool {
    let changed = CHANGED.load(Ordering::Acquire);
    if changed == 0 {
        return false;
    }
    let engine = manager - ENGINE_BEFORE.load(Ordering::Acquire);
    // SAFETY: the title's function (its code was compared), made to be called
    // from any thread, with the engine that the manager is a part of, which
    // the title still has; the note is a byte of that engine, which its own
    // threads read and write as we do.
    unsafe {
        if AtomicUsize::from_ptr(ENGINE_AT.load(Ordering::Acquire) as *mut usize).load(Ordering::Acquire) != engine {
            return false;
        }
        let changed: extern "system" fn(usize) = std::mem::transmute(changed);
        changed(engine);
        let note = (manager - CHANGED_NOTE.load(Ordering::Acquire)) as *mut u8;
        std::sync::atomic::AtomicU8::from_ptr(note).load(Ordering::Acquire) & 1 != 0
    }
}

/// How long the title is left alone after it was asked to choose again, and
/// how often it is asked for one choice that does not come out as it should.
const ASK_AGAIN: Duration = Duration::from_secs(2);
const MOST_ASKED: u8 = 3;

/// The title's last choice of an output, where Windows had given it a wired
/// DualSense's.
#[derive(Debug, PartialEq, Eq)]
struct Choice {
    /// The title's audio manager.
    manager: usize,
    /// The pad.
    pad: Container,
    /// Whether it was made for headphones in the pad: there, or not known yet.
    worn: bool,
    asked: u8,
    asked_at: Option<Instant>,
}

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);

impl Choice {
    /// The one made after `before`: one that came out the same goes on
    /// counting how often it was asked for, and any keeps when that was last.
    /// A plug with a bad contact has the sound placed again every
    /// [`ASK_AGAIN`] at most.
    fn after(before: Option<Choice>, manager: usize, pad: Container, worn: bool) -> Choice {
        match before {
            Some(before) if (before.pad, before.worn) == (pad, worn) => Choice { manager, ..before },
            before => Choice { manager, pad, worn, asked: 0, asked_at: before.and_then(|before| before.asked_at) },
        }
    }

    /// Whether another is to be asked for, as the pad says `plugged` now.
    fn stale(&mut self, plugged: bool, now: Instant) -> bool {
        if plugged == self.worn {
            self.asked = 0;
            return false;
        }
        self.asked < MOST_ASKED && self.asked_at.is_none_or(|at| now.saturating_duration_since(at) >= ASK_AGAIN)
    }
}

/// The reader of the wired DualSense `pad`, with each of its reports: whether
/// headphones are in it. Where the game's sound was placed for the other case,
/// or before that was known, the title chooses again.
#[cfg(windows)]
pub(crate) fn headphones_said(pad: Container, plugged: bool) {
    let mut choice = CHOICE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(choice) = choice.as_mut().filter(|choice| choice.pad == pad) else { return };
    let now = Instant::now();
    // SAFETY: the manager is the title's, which lives as long as it does.
    if choice.stale(plugged, now) && unsafe { choose_again(choice.manager) } {
        choice.asked += 1;
        choice.asked_at = Some(now);
        tracing::info!(plugged, "audio: headphones in the controller, or not: the game's sound is placed again");
    }
}

/// What became of the outputs tried.
#[derive(Debug, PartialEq, Eq)]
enum Opened<T> {
    /// The title plays on this one; the initializer's result.
    On(T, u32),
    /// On none.
    No,
    /// A failed call left audio state behind ([`may_reenter`]): the title is
    /// not to be called again.
    LeftBehind,
}

/// The one way the title is set up on an output that it did not choose, or
/// that is a controller's: tries `outputs` in turn, each with whether it is a
/// controller's, by calling the title's initializer with `init`. Any other
/// output is tried as it is and then in stereo, a controller's only in stereo
/// ([`open_controller`]). The first call is made on the manager as it is.
///
/// # Safety
/// As [`retry_with_force_stereo`] and [`manager_counts`].
unsafe fn open<T>(
    this: *const c_void,
    force_stereo_ptr: *mut u8,
    outputs: impl IntoIterator<Item = (T, bool)>,
    mut init: impl FnMut(&T) -> u32,
) -> Opened<T> {
    for (output, controller) in outputs {
        // SAFETY: the caller's.
        unsafe {
            let ret = if controller {
                open_controller(force_stereo_ptr, || init(&output))
            } else {
                match init(&output) {
                    ret if ret & 0xFF != 0 => ret,
                    _ if !may_reenter(this) => return Opened::LeftBehind,
                    _ => retry_with_temporary_stereo(force_stereo_ptr, || init(&output)),
                }
            };
            if ret & 0xFF != 0 {
                return Opened::On(output, ret);
            }
            if !may_reenter(this) {
                return Opened::LeftBehind;
            }
        }
    }
    Opened::No
}

/// The manager's count of spatial streams, and of audio rings.
const STREAM_COUNT: usize = 0x4FC;
const RING_COUNT: usize = 0x52C;

/// The manager's stream and ring counts, or `None` for a null manager.
///
/// # Safety
/// A non-null `this` is the title's audio manager (readable through
/// `RING_COUNT + 4`), as the initializer is given it.
unsafe fn manager_counts(this: *const c_void) -> Option<(u32, u32)> {
    if this.is_null() {
        return None;
    }
    let at = |offset: usize| {
        // SAFETY: inside the manager, per the caller; the counts are 4-byte
        // fields, read unaligned so no alignment is assumed of `this`.
        unsafe { this.cast::<u8>().add(offset).cast::<u32>().read_unaligned() }
    };
    Some((at(STREAM_COUNT), at(RING_COUNT)))
}

/// Whether the initializer may be called again on `this`. Every failure exit
/// of the title's initializer runs its cleanup, which zeroes both counts. A
/// manager entered with rings left over runs into the title's ring teardown,
/// which frees the same buffer again and again: so the fallback calls it only
/// on a manager its cleanup left empty, and says why when it does not.
///
/// # Safety
/// As [`manager_counts`].
unsafe fn may_reenter(this: *const c_void) -> bool {
    // SAFETY: forwarded from the caller.
    match unsafe { manager_counts(this) } {
        Some((0, 0)) => true,
        Some((streams, rings)) => {
            tracing::warn!(
                streams,
                rings,
                "audio: spatial fallback stopped: the failed init left audio state behind, so the title is not called again"
            );
            false
        }
        None => {
            tracing::warn!("audio: spatial fallback stopped: no audio manager");
            false
        }
    }
}

/// How long the fallback leaves a failing initializer to the title alone
/// after a pass that recovered nothing.
const RECOVERY_BACKOFF: Duration = Duration::from_secs(2);

/// When the last recovery pass that recovered nothing ended, and whether a
/// pass is running now.
#[derive(Default)]
struct Backoff {
    failed_at: Option<Instant>,
    /// Set while a pass runs, so a second caller (another thread, or the
    /// title re-entering) neither enumerates endpoints nor calls the title's
    /// initializer alongside it.
    in_progress: bool,
}

impl Backoff {
    fn waiting(&self, now: Instant) -> bool {
        self.failed_at
            .is_some_and(|at| now.saturating_duration_since(at) < RECOVERY_BACKOFF)
    }
}

static BACKOFF: Mutex<Backoff> = Mutex::new(Backoff { failed_at: None, in_progress: false });
/// The same for a controller's output, so that Windows moving the sound to one
/// is not held up by the failures of the output before it.
#[cfg(windows)]
static CONTROLLER_BACKOFF: Mutex<Backoff> = Mutex::new(Backoff { failed_at: None, in_progress: false });

/// Clears [`Backoff::in_progress`] when the pass that set it ends, by return
/// or by panic.
struct PassRunning<'a>(&'a Mutex<Backoff>);

impl Drop for PassRunning<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).in_progress = false;
    }
}

/// Runs a recovery `pass`, unless one is already running or one that
/// recovered nothing ended less than [`RECOVERY_BACKOFF`] before; then
/// returns `failure`, the title's own result. `clock` is read before and
/// after the pass.
fn with_backoff(
    backoff: &Mutex<Backoff>,
    clock: impl Fn() -> Instant,
    failure: u32,
    pass: impl FnOnce() -> u32,
) -> u32 {
    let state = || backoff.lock().unwrap_or_else(PoisonError::into_inner);
    let running = {
        let mut state = state();
        if state.in_progress || state.waiting(clock()) {
            return failure;
        }
        state.in_progress = true;
        PassRunning(backoff)
    };
    let ret = pass();
    let recovered = ret & 0xFF != 0;
    state().failed_at = (!recovered).then(&clock);
    drop(running);
    if !recovered {
        tracing::info!(
            "audio: spatial fallback found no working output; the next attempt is in {} s",
            RECOVERY_BACKOFF.as_secs()
        );
    }
    ret
}

#[cfg(any(windows, test))]
const SHORT_PLAY: Duration = Duration::from_secs(6);
#[cfg(any(windows, test))]
const SHORT_PLAYS: u8 = 4;

/// Counts short plays on the same endpoint, as in the native sound engine.
#[cfg(any(windows, test))]
#[derive(Default)]
struct Breaks {
    output: Option<(String, u32)>,
    began: Option<Instant>,
    in_a_row: u8,
    stereo: bool,
}

#[cfg(any(windows, test))]
impl Breaks {
    fn again(&mut self, id: Option<&str>, headphones: u32, now: Instant) -> bool {
        let same = self.output.as_ref().is_some_and(|(before, worn)| {
            *worn == headphones && id.is_some_and(|id| before.eq_ignore_ascii_case(id))
        });
        if !same {
            *self = Self::default();
            return false;
        }
        if let Some(began) = self.began.take() {
            if now.saturating_duration_since(began) < SHORT_PLAY {
                self.in_a_row = self.in_a_row.saturating_add(1);
            } else {
                self.in_a_row = 0;
            }
        }
        let prefer_stereo = self.stereo || self.in_a_row >= SHORT_PLAYS;
        if prefer_stereo {
            // A failed stereo init must earn another try with short plays.
            (self.stereo, self.in_a_row) = (false, 0);
        }
        prefer_stereo
    }

    fn began(&mut self, id: Option<String>, headphones: u32, now: Instant, stereo: bool) {
        self.output = id.map(|id| (id, headphones));
        self.began = Some(now);
        self.stereo = stereo;
    }
}

#[cfg(windows)]
static BREAKS: Mutex<Breaks> = Mutex::new(Breaks { output: None, began: None, in_a_row: 0, stereo: false });

/// The title's initializer, after a look at the speakers of the device it is
/// given (`crate::rear_speakers`).
unsafe extern "system" fn init_on(
    this: *mut c_void,
    device: *mut c_void,
    headphones: u32,
    device_changed: u32,
    config: *const c_void,
) -> u32 {
    // SAFETY: `ORIGINAL` holds the trampoline created by `leonida_loader::detour`
    // for `SpatialInitFn`, seen by `hook_spatial_init` before it passes this on;
    // `device` is the title's own live `IMMDevice`, or one the fallback holds.
    unsafe {
        #[cfg(windows)]
        crate::rear_speakers::watch(device);
        let orig: SpatialInitFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        orig(this, device, headphones, device_changed, config)
    }
}

unsafe extern "system" fn hook_spatial_init(
    this: *mut c_void,
    device: *mut c_void,
    headphones: u32,
    device_changed: u32,
    config: *const c_void,
) -> u32 {
    if ORIGINAL.load(Ordering::Acquire) == 0 {
        return 0;
    }
    let orig: SpatialInitFn = init_on;
    let force_stereo_ptr = FORCE_STEREO_ADDR.load(Ordering::Acquire) as *mut u8;
    // SAFETY: the title's flag, set when the detour was made, or null.
    unsafe { end_temporary_stereo(force_stereo_ptr) };
    // A controller plugged in is a new playback device, which Windows may make
    // the default one: the game's sound stays off it, unless the player listens
    // there. Nothing of this falls through to the title's own call below,
    // which would open the controller with all its channels.
    #[cfg(windows)]
    {
        let selected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the title's device, for the length of its call.
            unsafe { win_probe::controller(device) }
        }));
        if let Ok(Some(controller)) = selected {
            *BREAKS.lock().unwrap_or_else(PoisonError::into_inner) = Breaks::default();
            let ret = with_backoff(&CONTROLLER_BACKOFF, Instant::now, 0, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // SAFETY: inside the title's audio init call with valid arguments.
                    unsafe { win_probe::keep_off_controller(controller, orig, this, headphones, device_changed, config) }
                }))
                .unwrap_or_else(|_| {
                    tracing::warn!("audio: panic while keeping the game's sound off the controller");
                    0
                })
            });
            if ret & 0xFF != 0 {
                BACKOFF.lock().unwrap_or_else(PoisonError::into_inner).failed_at = None;
            }
            return ret;
        }
        *CHOICE.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    // SAFETY: forwarding the title's exact arguments to the original function.
    let init = || unsafe { orig(this, device, headphones, device_changed, config) };
    #[cfg(windows)]
    let (ret, id, stereo) = {
        let id = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the title's device, for the length of its call.
            unsafe { win_probe::endpoint_id(device) }
        }))
        .ok()
        .flatten();
        let now = Instant::now();
        let unsteady = BREAKS.lock().unwrap_or_else(PoisonError::into_inner).again(id.as_deref(), headphones, now);
        // SAFETY: the title's switch, or null; only try if we can change it.
        let try_stereo = unsteady && !force_stereo_ptr.is_null() && unsafe { force_stereo_ptr.read_volatile() } == 0;
        if try_stereo {
            // SAFETY: the flag and arguments are the title's, as above.
            let ret = unsafe { retry_with_temporary_stereo(force_stereo_ptr, init) };
            if ret & 0xFF != 0 {
                (ret, id, true)
            } else {
                // SAFETY: the title's manager is live. A failed stereo init
                // may only be followed by the normal init after cleanup.
                if !unsafe { may_reenter(this) } {
                    return ret;
                }
                (init(), id, false)
            }
        } else {
            (init(), id, false)
        }
    };
    #[cfg(not(windows))]
    let ret = init();
    if ret & 0xFF != 0 {
        BACKOFF.lock().unwrap_or_else(PoisonError::into_inner).failed_at = None;
        #[cfg(windows)]
        {
            let now = Instant::now();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // SAFETY: the title's device, for the length of its call.
                unsafe { win_probe::remember(device, id.as_deref(), headphones) }
            }));
            BREAKS.lock().unwrap_or_else(PoisonError::into_inner).began(id, headphones, now, stereo);
            if stereo {
                leonida_gpu::outside::note("the title set its sound up again, in stereo on an unstable output");
                tracing::info!("audio: the title set up its output in stereo after repeated short plays");
                return ret;
            }
        }
        // Said each time (the start, and each change of playback device): a
        // report of missing sounds otherwise cannot tell this path from the
        // fallback below (#3794).
        // SAFETY: the title's own flag byte in its mapped image, or null.
        let force_stereo = (!force_stereo_ptr.is_null()).then(|| unsafe { force_stereo_ptr.read_volatile() });
        leonida_gpu::outside::note("the title set its sound up again, as when Windows' playback devices change");
        tracing::info!(
            headphones,
            device_changed,
            force_stereo = ?force_stereo,
            "audio: the title set up its spatial output on the default endpoint (no fallback)"
        );
        return ret;
    }

    // Failure path: guard against any panic unwinding across the FFI boundary.
    #[cfg(windows)]
    {
        let guard = guarded();
        let pass = || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: inside the title's audio init call with valid arguments.
            unsafe { recover_spatial_init(orig, this, device, headphones, device_changed, config, guard) }
        })) {
            Ok(recovered) => recovered,
            Err(_) => {
                tracing::warn!("audio: panic during spatial audio fallback recovery");
                0
            }
        };
        if guard { with_backoff(&BACKOFF, Instant::now, ret, pass) } else { pass() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Outcome of the read-only `ISpatialAudioClient` diagnostic probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpatialStep {
    ActivateFailed(u32),
    EnumeratorFailed(u32),
    GetCountFailed(u32),
    EmptyFormats,
    GetFormatFailed(u32),
    FormatUnsupported(u32),
    PostFormatStage { format_count: u32 },
}

impl SpatialStep {
    /// Returns `(failing_step, optional_hresult, spatial_format_count)`.
    /// `None` for `optional_hresult` means all read-only COM probes succeeded and
    /// failure occurred in a later unprobed stage (e.g. `ActivateSpatialAudioStream`).
    fn summary(&self) -> (&'static str, Option<u32>, u32) {
        match *self {
            Self::ActivateFailed(hr) => ("Activate(ISpatialAudioClient)", Some(hr), 0),
            Self::EnumeratorFailed(hr) => ("GetSupportedAudioObjectFormatEnumerator", Some(hr), 0),
            Self::GetCountFailed(hr) => ("IAudioFormatEnumerator::GetCount", Some(hr), 0),
            Self::EmptyFormats => ("IAudioFormatEnumerator::GetCount(0)", None, 0),
            Self::GetFormatFailed(hr) => ("IAudioFormatEnumerator::GetFormat(0)", Some(hr), 0),
            Self::FormatUnsupported(hr) => ("ISpatialAudioClient::IsAudioObjectFormatSupported", Some(hr), 0),
            Self::PostFormatStage { format_count } => (
                "ActivateSpatialAudioStream or post-format setup (exact step/HRESULT unavailable)",
                None,
                format_count,
            ),
        }
    }

    fn ready(&self) -> bool {
        matches!(self, Self::PostFormatStage { format_count } if *format_count > 0)
    }

    fn format_count(&self) -> u32 {
        match *self {
            Self::PostFormatStage { format_count } => format_count,
            _ => 0,
        }
    }
}

/// What the log says of the playback device `device` ([`said_of`]).
///
/// # Safety
/// `device` is live.
#[cfg(windows)]
pub(crate) unsafe fn said(device: &windows::Win32::Media::Audio::IMMDevice) -> String {
    // SAFETY: the caller's.
    unsafe { win_probe::properties(device) }.0
}

/// Text a playback device has among its properties. Its name in Windows is not one of them.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Text {
    /// What it is plugged into (`PKEY_Device_EnumeratorName`): HDAUDIO, USB, BTHENUM...
    Bus,
    /// The name its driver gives the hardware (`PKEY_DeviceInterface_FriendlyName`).
    Hardware,
}

/// The buses whose hardware is named by its driver alone. Over Bluetooth that name is the one its owner gave the
/// headset, which some also give when plugged into USB.
#[cfg(windows)]
const NAMED_BY_THE_DRIVER: [&str; 2] = ["HDAUDIO", "INTELAUDIO"];

/// What the log says of a playback device: its kind, its bus and, where the bus is one of [`NAMED_BY_THE_DRIVER`], the
/// hardware. Never its name in Windows: players hand their log over, and that name can be a person's.
#[cfg(windows)]
fn said_of(form_factor: Option<u32>, read: impl Fn(Text) -> Option<String>) -> String {
    let kind = kind_name(form_factor);
    let bus = read(Text::Bus)
        .filter(|bus| (1..=24).contains(&bus.len()) && bus.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    let Some(bus) = bus else { return format!("{kind}, bus not said") };
    let named = NAMED_BY_THE_DRIVER.iter().any(|named| bus.eq_ignore_ascii_case(named));
    match named.then(|| read(Text::Hardware)).flatten().filter(|name| !name.trim().is_empty()) {
        Some(name) => format!("{kind}, {bus}, {}", name.trim()),
        None => format!("{kind}, {bus}"),
    }
}

/// A device's kind (`EndpointFormFactor`) in a word.
#[cfg(windows)]
fn kind_name(form_factor: Option<u32>) -> &'static str {
    match form_factor {
        Some(0) => "over the network",
        Some(1) => "speakers",
        Some(2) => "line out",
        Some(3) => "headphones",
        Some(5) => "headset",
        Some(6) => "handset",
        Some(7 | 8) => "digital",
        Some(9) => "display",
        _ => "not said",
    }
}

#[cfg(windows)]
mod win_probe {
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::Ordering;

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IAudioClient, IMMDevice, IMMDeviceEnumerator, ISpatialAudioClient,
        MMDeviceEnumerator, eCommunications, eConsole, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
    use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4};
    use windows::core::{GUID, Interface};

    use super::{
        CandidateInfo, FORCE_STEREO_ADDR, Opened, SpatialInitFn, SpatialStep, Text,
        headphones_flag_for_form_factor, may_reenter, open, open_controller, rank_fallback_candidates,
        retry_with_temporary_stereo,
    };
    use crate::modules::gameinput::endpoint::{Container, container, is_controller, is_dualsense_output};

    /// `PKEY_Device_EnumeratorName`.
    const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 24,
    };

    /// `PKEY_DeviceInterface_FriendlyName`.
    const PKEY_DEVICE_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822),
        pid: 2,
    };

    /// `PKEY_AudioEndpoint_FormFactor`.
    const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 0,
    };

    #[derive(Debug, Clone, Copy)]
    struct MixFormatInfo {
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u16,
        format_tag: u16,
    }

    struct DeviceProbe {
        id: Option<String>,
        said: String,
        form_factor: Option<u32>,
        mix_format: Option<MixFormatInfo>,
        spatial: SpatialStep,
    }

    /// What the log says of a device ([`super::said_of`]), and its `EndpointFormFactor`.
    ///
    /// # Safety
    /// `device` must be a valid COM `IMMDevice` interface pointer.
    pub(super) unsafe fn properties(device: &IMMDevice) -> (String, Option<u32>) {
        // SAFETY: a read-only property store.
        let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok();
        let mut form_factor = None;
        // SAFETY: `val` is an initialized PROPVARIANT returned by `GetValue`, cleared after reading.
        if let Some(mut val) = store.as_ref().and_then(|s| unsafe { s.GetValue(&PKEY_AUDIO_ENDPOINT_FORM_FACTOR) }.ok()) {
            unsafe {
                let inner = &val.Anonymous.Anonymous;
                if inner.vt == VT_UI4 {
                    form_factor = Some(inner.Anonymous.ulVal);
                }
                let _ = PropVariantClear(&mut val);
            }
        }
        let read = |text: Text| {
            let key = match text {
                Text::Bus => PKEY_DEVICE_ENUMERATOR_NAME,
                Text::Hardware => PKEY_DEVICE_INTERFACE_FRIENDLY_NAME,
            };
            // SAFETY: as above.
            unsafe {
                let mut val = store.as_ref()?.GetValue(&key).ok()?;
                let inner = &val.Anonymous.Anonymous;
                let given = inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null();
                let text = given.then(|| inner.Anonymous.pwszVal.to_string().ok()).flatten();
                let _ = PropVariantClear(&mut val);
                text
            }
        };
        (super::said_of(form_factor, read), form_factor)
    }

    /// # Safety
    /// `device` is a live `IMMDevice` pointer or null.
    pub(super) unsafe fn endpoint_id(device: *mut c_void) -> Option<String> {
        // SAFETY: the caller's; `GetId` allocates with CoTaskMemAlloc.
        let device = unsafe { IMMDevice::from_raw_borrowed(&device) }?;
        let pwstr = unsafe { device.GetId() }.ok()?;
        let id = unsafe { pwstr.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(pwstr.0 as *const c_void)) };
        id.filter(|id| !id.is_empty())
    }

    /// Probes an `IMMDevice` for diagnostics and spatial capability.
    ///
    /// # Safety
    /// `device` must be a valid COM `IMMDevice` interface pointer.
    unsafe fn probe_device(device: &IMMDevice) -> DeviceProbe {
        // SAFETY: a valid endpoint.
        let id = unsafe { endpoint_id(device.as_raw()) };

        // SAFETY: the caller's.
        let (said, form_factor) = unsafe { properties(device) };

        // SAFETY: `GetMixFormat` allocates with CoTaskMemAlloc; freed immediately.
        let mix_format = unsafe {
            device
                .Activate::<IAudioClient>(CLSCTX_ALL, None)
                .ok()
                .and_then(|client| client.GetMixFormat().ok())
                .and_then(|fmt| {
                    if fmt.is_null() {
                        return None;
                    }
                    let info = MixFormatInfo {
                        channels: (*fmt).nChannels,
                        sample_rate: (*fmt).nSamplesPerSec,
                        bits_per_sample: (*fmt).wBitsPerSample,
                        format_tag: (*fmt).wFormatTag,
                    };
                    CoTaskMemFree(Some(fmt as *const c_void));
                    Some(info)
                })
        };

        // SAFETY: probing ISpatialAudioClient on the endpoint.
        let spatial = unsafe {
            match device.Activate::<ISpatialAudioClient>(CLSCTX_ALL, None) {
                Err(e) => SpatialStep::ActivateFailed(e.code().0 as u32),
                Ok(client) => match client.GetSupportedAudioObjectFormatEnumerator() {
                    Err(e) => SpatialStep::EnumeratorFailed(e.code().0 as u32),
                    Ok(enumerator) => match enumerator.GetCount() {
                        Err(e) => SpatialStep::GetCountFailed(e.code().0 as u32),
                        Ok(0) => SpatialStep::EmptyFormats,
                        Ok(format_count) => match enumerator.GetFormat(0) {
                            Err(e) => SpatialStep::GetFormatFailed(e.code().0 as u32),
                            Ok(fmt) => {
                                let support = if fmt.is_null() {
                                    Err(windows::core::Error::from(
                                        windows::Win32::Foundation::E_POINTER,
                                    ))
                                } else {
                                    // `GetFormat` returns a pointer owned by `enumerator` (do not CoTaskMemFree).
                                    client.IsAudioObjectFormatSupported(fmt)
                                };
                                match support {
                                    Err(e) => SpatialStep::FormatUnsupported(e.code().0 as u32),
                                    Ok(()) => SpatialStep::PostFormatStage { format_count },
                                }
                            }
                        },
                    },
                },
            }
        };

        DeviceProbe {
            id,
            said,
            form_factor,
            mix_format,
            spatial,
        }
    }

    /// The endpoint (its id) and `headphones` of the title's last output that
    /// was not a controller.
    static LAST: std::sync::Mutex<Option<(String, u32)>> = std::sync::Mutex::new(None);

    /// Notes the endpoint the title's output was set up on.
    ///
    /// # Safety
    /// `device` is the title's `IMMDevice`, or null.
    pub(super) unsafe fn remember(device: *mut c_void, id: Option<&str>, headphones: u32) {
        // SAFETY: the caller's.
        let Some(device) = (unsafe { IMMDevice::from_raw_borrowed(&device) }) else {
            return;
        };
        // SAFETY: a valid endpoint.
        if let Some(id) = id.filter(|_| unsafe { !is_controller(device) }) {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((id.to_owned(), headphones));
        }
    }

    /// `LEONIDA_DS_GAME_AUDIO=1`: the player listens on the controller.
    fn always_on_controller() -> bool {
        std::env::var("LEONIDA_DS_GAME_AUDIO").is_ok_and(|v| v.trim() == "1")
    }

    /// Whether headphones are in that very `pad`, once it has said: not for
    /// long, as the title waits. Not known where Windows does not say what
    /// device the output is of, nor with the pads read by SDL.
    fn headphones_in(pad: Option<Container>) -> Option<bool> {
        crate::modules::gameinput::headphones_within(pad?, std::time::Duration::from_millis(300))
    }

    /// An output to try.
    struct Output {
        device: IMMDevice,
        id: Option<String>,
        /// What the log says of it, not its name in Windows.
        said: String,
        /// The title's flag for it, where it is known.
        flag: Option<u32>,
        form_factor: Option<u32>,
        controller: bool,
    }

    /// The DualSense's output that the title's `device` is, if it is one. A
    /// DualShock 4's is left to the title: none of its channels are motors, and
    /// nothing of ours reads whether headphones are in it.
    pub(super) struct Controller(Output);

    /// # Safety
    /// `device` is the title's `IMMDevice`, or null.
    pub(super) unsafe fn controller(device: *mut c_void) -> Option<Controller> {
        // SAFETY: the caller's; the clone holds a reference of its own.
        let device = unsafe { IMMDevice::from_raw_borrowed(&device) }?.clone();
        // SAFETY: a valid endpoint.
        unsafe { is_dualsense_output(&device).then(|| Controller(Output::of(device, None))) }
    }

    impl Output {
        /// # Safety
        /// `device` is a valid endpoint.
        unsafe fn of(device: IMMDevice, flag: Option<u32>) -> Output {
            // SAFETY: the caller's.
            let probe = unsafe { probe_device(&device) };
            // SAFETY: as above.
            let controller = unsafe { is_controller(&device) };
            Output { device, id: probe.id, said: probe.said, flag, form_factor: probe.form_factor, controller }
        }
    }

    /// The outputs for the game's sound that are no controller's, best first:
    /// where it last played, then Windows' default devices, then the others.
    /// None when Windows does not list any.
    ///
    /// # Safety
    /// COM is up on this thread.
    unsafe fn others(controller: Option<&str>) -> Vec<(IMMDevice, Option<u32>)> {
        let mut tries: Vec<(IMMDevice, Option<u32>)> = Vec::new();
        // SAFETY: COM calls with parameters built here.
        unsafe {
            let Ok(devices) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
                tracing::warn!("audio: no list of the other outputs");
                return tries;
            };
            let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some((id, flag)) = last {
                let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
                if let Ok(device) = devices.GetDevice(windows::core::PCWSTR(wide.as_ptr())) {
                    tries.push((device, Some(flag)));
                }
            }
            for role in [eConsole, eMultimedia, eCommunications] {
                if let Ok(device) = devices.GetDefaultAudioEndpoint(eRender, role) {
                    tries.push((device, None));
                }
            }
            if let Ok(all) = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                let all: Vec<IMMDevice> = (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()).collect();
                let infos: Vec<CandidateInfo> = all.iter().enumerate().map(|(index, device)| candidate(index, device)).collect();
                tries.extend(rank_fallback_candidates(&infos, controller).into_iter().map(|i| (all[i].clone(), None)));
            }
        }
        tries
    }

    /// # Safety
    /// `device` is a valid endpoint.
    unsafe fn candidate(index: usize, device: &IMMDevice) -> CandidateInfo {
        // SAFETY: the caller's.
        let probe = unsafe { probe_device(device) };
        CandidateInfo {
            index,
            // SAFETY: as above.
            controller: unsafe { is_controller(device) },
            id: probe.id,
            said: probe.said,
            form_factor: probe.form_factor,
            spatial_ok: probe.spatial.ready(),
            format_count: probe.spatial.format_count(),
        }
    }

    /// When the title is about to play on a DualSense's sound card, sets it
    /// up elsewhere: where it last played, else on another of Windows' default
    /// devices, else on the best other output. With headphones in the
    /// controller, while it has not said whether there are any, or with
    /// nothing else that works, it stays there, in stereo or not at all
    /// ([`open`]); [`headphones_said`](super::headphones_said) has it chosen
    /// again once that is known, and when it changes.
    ///
    /// # Safety
    /// Called from `hook_spatial_init` with the title's live arguments.
    pub(super) unsafe fn keep_off_controller(
        controller: Controller,
        orig: SpatialInitFn,
        this: *mut c_void,
        headphones: u32,
        device_changed: u32,
        config: *const c_void,
    ) -> u32 {
        let Controller(mut controller) = controller;
        controller.flag = Some(headphones);
        let from = controller.said.clone();
        let always = always_on_controller();
        // SAFETY: a valid endpoint.
        let pad = unsafe { container(&controller.device) }.filter(|_| !always);
        let said = headphones_in(pad);
        let stays = said != Some(false);
        {
            let mut choice = super::CHOICE.lock().unwrap_or_else(|e| e.into_inner());
            let before = choice.take();
            *choice = pad.map(|pad| super::Choice::after(before, this as usize, pad, stays));
        }
        if stays && said.is_none() && !always {
            tracing::info!(endpoint = from, "audio: the controller has not said whether headphones are in it: the game's sound stays there until it does");
        }
        let id = controller.id.clone();
        // SAFETY: the caller's.
        let others = std::iter::once_with(move || unsafe { others(id.as_deref()) }).flatten();
        // Each looked at only once the one before did not work, and once.
        let mut seen: Vec<String> = Vec::new();
        let others = others.filter_map(|(device, flag)| {
            // SAFETY: a valid endpoint.
            let output = unsafe {
                if !device.GetState().is_ok_and(|state| state == DEVICE_STATE_ACTIVE) {
                    return None;
                }
                Output::of(device, flag)
            };
            if output.controller || output.id.as_ref().is_some_and(|id| seen.contains(id)) {
                return None;
            }
            seen.extend(output.id.clone());
            Some((output, false))
        });
        let itself = std::iter::once_with(|| {
            if !stays {
                tracing::warn!(endpoint = from, "audio: the game's sound goes to the controller: no other output works");
            }
            (controller, true)
        });
        let tries: Box<dyn Iterator<Item = (Output, bool)>> =
            if stays { Box::new(itself.chain(others)) } else { Box::new(others.chain(itself)) };
        let flag = |output: &Output| output.flag.unwrap_or_else(|| headphones_flag_for_form_factor(output.form_factor, headphones));
        // SAFETY: the caller's; each device lives while it is tried, and the
        // title adds its own reference to the one it keeps.
        let opened = unsafe {
            open(this, FORCE_STEREO_ADDR.load(Ordering::Acquire) as *mut u8, tries, |output| {
                orig(this, output.device.as_raw(), flag(output), device_changed, config)
            })
        };
        let Opened::On(output, ret) = opened else {
            tracing::warn!(endpoint = from, "audio: the game's sound could not be set up on the controller in stereo, nor elsewhere");
            return 0;
        };
        if output.controller {
            tracing::info!(endpoint = from, "audio: the game's sound plays on the controller, in stereo");
            return ret;
        }
        let flag = flag(&output);
        tracing::info!(
            controller = from, endpoint = output.said, headphones = flag as u8,
            "audio: Windows put the game's sound on the controller; the title set up its output on another endpoint (LEONIDA_DS_GAME_AUDIO=1 allows the controller)"
        );
        if let Some(id) = output.id {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, flag));
        }
        ret
    }

    /// Diagnoses the failed default endpoint and attempts recovery via
    /// force-stereo retry and active physical endpoint fallback.
    ///
    /// # Safety
    /// Called from `hook_spatial_init` with the title's live arguments.
    pub(super) unsafe fn recover_spatial_init(
        orig: SpatialInitFn,
        this: *mut c_void,
        device: *mut c_void,
        headphones: u32,
        device_changed: u32,
        config: *const c_void,
        guard: bool,
    ) -> u32 {
        // SAFETY: `this` is the title's manager, as the initializer was
        // given it, alive for the whole call.
        let refused = || guard && !unsafe { may_reenter(this) };
        if refused() {
            return 0;
        }
        let force_stereo_ptr = FORCE_STEREO_ADDR.load(Ordering::Acquire) as *mut u8;
        let mut failed_id: Option<String> = None;

        // (a) Probe the failed device without altering the title's COM refcount.
        if !device.is_null() {
            // SAFETY: `device` is a live `IMMDevice*` owned by the caller;
            // `ManuallyDrop` guarantees we never call `Release` on it.
            let borrowed: ManuallyDrop<IMMDevice> =
                ManuallyDrop::new(unsafe { IMMDevice::from_raw(device) });
            let probe = unsafe { probe_device(&borrowed) };
            let (failing_step, hr, fmt_count) = probe.spatial.summary();
            let mix_desc = match probe.mix_format {
                Some(m) => format!(
                    "{}ch {}Hz {}bit tag=0x{:04x}",
                    m.channels, m.sample_rate, m.bits_per_sample, m.format_tag
                ),
                None => "unavailable".to_string(),
            };
            let hr_desc = match hr {
                Some(code) => format!("0x{code:08x}"),
                None => "unavailable".to_string(),
            };
            tracing::warn!(
                endpoint = probe.said,
                endpoint_id = probe.id.as_deref().unwrap_or("<unknown>"),
                form_factor = ?probe.form_factor,
                mix_format = %mix_desc,
                failing_step,
                hresult = %hr_desc,
                spatial_formats = fmt_count,
                "audio: spatial init failed on default endpoint"
            );

            // (b) Same-device stereo retry if ISpatialAudioClient itself works.
            if probe.spatial.ready() {
                if refused() {
                    return 0;
                }
                let ret = unsafe {
                    retry_with_temporary_stereo(force_stereo_ptr, || {
                        orig(this, device, headphones, device_changed, config)
                    })
                };
                if ret & 0xFF != 0 {
                    tracing::info!(
                        endpoint = probe.said,
                        "audio: recovered spatial audio on default endpoint with force_stereo=1"
                    );
                    return ret;
                }
            }

            failed_id = probe.id;
        } else {
            tracing::warn!("audio: spatial init failed with null IMMDevice");
        }

        // (c) Enumerate active render endpoints and try viable spatial fallbacks.
        let Ok(enumerator) = (unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        }) else {
            tracing::warn!("audio: spatial fallback could not create IMMDeviceEnumerator");
            return 0;
        };
        let Ok(collection) =
            (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) })
        else {
            tracing::warn!("audio: spatial fallback could not enumerate active render endpoints");
            return 0;
        };
        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        if count == 0 {
            return 0;
        }

        let mut devices: Vec<Option<IMMDevice>> = Vec::with_capacity(count as usize);
        let mut candidates: Vec<CandidateInfo> = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(dev) = (unsafe { collection.Item(i) }) else {
                devices.push(None);
                continue;
            };
            // SAFETY: a valid endpoint.
            candidates.push(unsafe { candidate(devices.len(), &dev) });
            devices.push(Some(dev));
        }

        let order = rank_fallback_candidates(&candidates, failed_id.as_deref());
        for idx in order {
            let Some(dev) = devices.get(idx).and_then(|d| d.as_ref()) else {
                continue;
            };
            let Some(info) = candidates.iter().find(|c| c.index == idx) else {
                continue;
            };
            let fallback_headphones =
                headphones_flag_for_form_factor(info.form_factor, headphones);
            let raw = dev.as_raw();
            if refused() {
                return 0;
            }
            // SAFETY: `dev` stays alive for the duration of `orig`; if the
            // title retains it, COM AddRef owns its reference.
            // (A controller's only in stereo: its other channels are its motors.)
            let ret = unsafe {
                if info.controller {
                    open_controller(force_stereo_ptr, || orig(this, raw, fallback_headphones, device_changed, config))
                } else {
                    orig(this, raw, fallback_headphones, device_changed, config)
                }
            };
            if ret & 0xFF != 0 {
                tracing::info!(
                    endpoint = info.said,
                    endpoint_id = info.id.as_deref().unwrap_or("<unknown>"),
                    form_factor = ?info.form_factor,
                    headphones = fallback_headphones,
                    "audio: recovered spatial audio using fallback endpoint"
                );
                return ret;
            }
            if refused() {
                return 0;
            }
            if info.controller {
                continue;
            }
            let stereo_ret = unsafe {
                retry_with_temporary_stereo(force_stereo_ptr, || {
                    orig(this, raw, fallback_headphones, device_changed, config)
                })
            };
            if stereo_ret & 0xFF != 0 {
                tracing::info!(
                    endpoint = info.said,
                    endpoint_id = info.id.as_deref().unwrap_or("<unknown>"),
                    form_factor = ?info.form_factor,
                    headphones = fallback_headphones,
                    "audio: recovered spatial audio using fallback endpoint with force_stereo=1"
                );
                return stereo_ret;
            }
        }
        0
    }
}

#[cfg(windows)]
use win_probe::recover_spatial_init;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_short_plays_on_one_output_make_it_unsteady() {
        let start = Instant::now();
        let mut breaks = Breaks::default();
        for n in 0..=4 {
            let now = start + Duration::from_secs(2 * n);
            assert_eq!(breaks.again(Some("speakers"), 0, now), n == 4);
            breaks.began(Some("Speakers".into()), 0, now, false);
        }
    }

    #[test]
    fn a_long_play_resets_the_count_and_failed_attempts_do_not_add_to_it() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut breaks = Breaks::default();
        breaks.began(Some("speakers".into()), 0, at(0), false);
        assert!(!breaks.again(Some("speakers"), 0, at(2)));
        for _ in 0..5 {
            assert!(!breaks.again(Some("speakers"), 0, at(3)));
        }
        for (began, next) in [(3, 5), (5, 7), (7, 13), (13, 15)] {
            breaks.began(Some("speakers".into()), 0, at(began), false);
            assert!(!breaks.again(Some("speakers"), 0, at(next)));
        }
    }

    #[test]
    fn a_failed_stereo_init_does_not_keep_stereo_preferred() {
        let start = Instant::now();
        let now = start + Duration::from_secs(2);
        let mut breaks = Breaks::default();
        breaks.began(Some("speakers".into()), 0, start, true);
        assert!(breaks.again(Some("speakers"), 0, now));
        assert!(!breaks.again(Some("speakers"), 0, now));
    }

    #[test]
    fn stereo_stays_preferred_only_on_the_same_output() {
        let start = Instant::now();
        let later = start + Duration::from_secs(60);
        for (id, headphones) in [(Some("other"), 0), (None, 0), (Some("speakers"), 1)] {
            let mut breaks = Breaks::default();
            breaks.began(Some("speakers".into()), 0, start, true);
            assert!(breaks.again(Some("SPEAKERS"), 0, later));
            breaks.began(Some("speakers".into()), 0, later, true);
            assert!(!breaks.again(id, headphones, later));
            assert!(!breaks.again(Some("speakers"), 0, later));
        }
    }

    #[test]
    fn the_title_chooses_again_when_headphones_are_not_as_it_was_told() {
        let pad = Container::new(5).unwrap();
        let start = Instant::now();
        let later = |ms: u64| start + Duration::from_millis(ms);
        // Not known when the sound started, so it stayed on the pad: headphones
        // are there after all.
        let mut choice = Choice::after(None, 1, pad, true);
        assert!(!choice.stale(true, start));
        // Or not. A title that is setting its output up does not note it, and
        // is asked again with the next report.
        assert!(choice.stale(false, start) && choice.stale(false, later(4)));
        (choice.asked, choice.asked_at) = (1, Some(later(4)));
        assert!(!choice.stale(false, later(8)));
        // It chose again, off the pad; then headphones are plugged in.
        let mut choice = Choice::after(Some(choice), 1, pad, false);
        assert_eq!((choice.asked, choice.asked_at), (0, Some(later(4))));
        assert!(!choice.stale(false, later(2500)) && choice.stale(true, later(2504)));
        // One that comes out the same however often is let be.
        for asked in 1..=MOST_ASKED {
            (choice.asked, choice.asked_at) = (asked, Some(later(504)));
            choice = Choice::after(Some(choice), 1, pad, false);
            assert!(!choice.stale(true, later(600)));
            assert_eq!(choice.stale(true, later(60_000)), asked < MOST_ASKED);
        }
        // Until the pad says what it was made for. Another pad starts anew.
        assert!(!choice.stale(false, later(60_004)) && choice.stale(true, later(60_008)));
        choice.asked = MOST_ASKED;
        assert!(Choice::after(Some(choice), 1, Container::new(6).unwrap(), false).stale(true, later(60_012)));
    }

    /// Headphones that come and go every 50 ms, in a title that chooses again
    /// 100 ms after it is asked.
    #[test]
    fn a_bad_contact_does_not_have_the_sound_placed_again_each_time() {
        let pad = Container::new(5).unwrap();
        let start = Instant::now();
        let mut choice = Choice::after(None, 1, pad, false);
        let mut asked: Vec<Duration> = Vec::new();
        for ms in (0..20_000).step_by(4) {
            let (now, plugged) = (start + Duration::from_millis(ms), ms / 50 % 2 == 1);
            if asked.last().is_some_and(|&at| at + Duration::from_millis(100) == Duration::from_millis(ms)) {
                choice = Choice::after(Some(choice), 1, pad, plugged);
            }
            if choice.stale(plugged, now) {
                (choice.asked, choice.asked_at) = (choice.asked + 1, Some(now));
                asked.push(Duration::from_millis(ms));
            }
        }
        assert!((5..=10).contains(&asked.len()), "{asked:?}");
        assert!(asked.windows(2).all(|two| two[1] - two[0] >= ASK_AGAIN), "{asked:?}");
    }

    /// The title's function is given the engine around the manager, and what
    /// it noted there is what counts; one that the title freed is left alone.
    #[cfg(windows)]
    #[test]
    fn the_title_is_asked_with_its_engine_and_may_refuse() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        extern "system" fn changed(engine: usize) {
            if !BUSY.load(Ordering::Relaxed) {
                // SAFETY: the test's own bytes.
                unsafe { (engine as *mut u8).add(2).write_volatile(1) };
            }
        }
        let mut engine = [0u8; 64];
        let manager = engine.as_mut_ptr() as usize + 32;
        let titles = AtomicUsize::new(0);
        // SAFETY: the engine above, laid out as said here.
        unsafe {
            assert!(!choose_again(manager), "not there");
            ENGINE_BEFORE.store(32, Ordering::Release);
            CHANGED_NOTE.store(30, Ordering::Release);
            ENGINE_AT.store(titles.as_ptr() as usize, Ordering::Release);
            CHANGED.store(changed as *const () as usize, Ordering::Release);
            // Freed, or another one in its place.
            for other in [0, manager] {
                titles.store(other, Ordering::Release);
                assert!(!choose_again(manager));
                assert!((&raw const engine).cast::<u8>().add(2).read_volatile() == 0, "not written to");
            }
            titles.store(manager - 32, Ordering::Release);
            BUSY.store(true, Ordering::Relaxed);
            assert!(!choose_again(manager));
            BUSY.store(false, Ordering::Relaxed);
            assert!(choose_again(manager));
        }
        CHANGED.store(0, Ordering::Release);
        assert_eq!(engine.iter().filter(|&&b| b != 0).count(), 1);
    }

    #[test]
    fn stereo_forced_for_a_controller_ends_with_it() {
        let _hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut flag = 0u8;
        // Another device, with nothing forced: untouched.
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 0);
        flag = 1;
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 1, "the player's own");
        TEMPORARY_STEREO.store(true, Ordering::Release);
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 0);
        unsafe { end_temporary_stereo(std::ptr::null_mut()) };
    }

    /// Tests that put their own initializer behind the hook.
    static HOOK: Mutex<()> = Mutex::new(());

    /// A stand-in for the title's audio manager with the two counts set.
    #[repr(C, align(16))]
    struct Manager([u8; 0x540]);

    fn manager(streams: u32, rings: u32) -> Manager {
        let mut m = Manager([0; 0x540]);
        m.0[STREAM_COUNT..STREAM_COUNT + 4].copy_from_slice(&streams.to_le_bytes());
        m.0[RING_COUNT..RING_COUNT + 4].copy_from_slice(&rings.to_le_bytes());
        m
    }

    #[test]
    fn manager_counts_read_both_fields_and_refuse_a_null_manager() {
        let m = manager(0x0102_0304, 7);
        // SAFETY: a full stand-in manager, or null.
        unsafe {
            assert_eq!(manager_counts(m.0.as_ptr().cast()), Some((0x0102_0304, 7)));
            assert_eq!(manager_counts(std::ptr::null()), None);
            assert!(may_reenter(manager(0, 0).0.as_ptr().cast()));
            assert!(!may_reenter(std::ptr::null()));
            for (streams, rings) in [(1, 0), (0, 1), (2, 3)] {
                assert!(!may_reenter(manager(streams, rings).0.as_ptr().cast()));
            }
        }
    }

    /// A manager the failed init left with streams or rings makes the
    /// fallback stop before it probes, enumerates or calls the title again,
    /// entered directly.
    #[cfg(windows)]
    #[test]
    fn leftover_streams_or_rings_mean_no_extra_initializer_call() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn failing(
            _: *mut c_void,
            _: *mut c_void,
            _: u32,
            _: u32,
            _: *const c_void,
        ) -> u32 {
            CALLS.fetch_add(1, Ordering::SeqCst);
            0x100
        }
        for (streams, rings) in [(0, 1), (1, 0), (4, 2)] {
            let mut m = manager(streams, rings);
            // SAFETY: a full stand-in manager; the device is null.
            let ret = unsafe {
                recover_spatial_init(
                    failing,
                    m.0.as_mut_ptr().cast(),
                    std::ptr::null_mut(),
                    1,
                    0,
                    std::ptr::null(),
                    true,
                )
            };
            assert_eq!(ret, 0);
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_pass_that_recovers_nothing_is_not_repeated_for_two_seconds() {
        use std::cell::Cell;

        let backoff = Mutex::new(Backoff::default());
        let t0 = Instant::now();
        let passes = Cell::new(0);
        let attempt = |at: Instant, result: u32| {
            with_backoff(&backoff, || at, 0x100, || {
                passes.set(passes.get() + 1);
                result
            })
        };
        let ms = Duration::from_millis;

        // Two failures 100 ms apart: one enumeration, then the title's own
        // failure is returned as it is.
        assert_eq!(attempt(t0, 0), 0);
        assert_eq!(attempt(t0 + ms(100), 0), 0x100);
        assert_eq!(attempt(t0 + ms(1_999), 1), 0x100);
        assert_eq!(passes.get(), 1);
        // Tried again from two seconds on.
        assert_eq!(attempt(t0 + RECOVERY_BACKOFF, 0), 0);
        assert_eq!(passes.get(), 2);
        assert_eq!(attempt(t0 + ms(4_000), 1), 1);
        assert_eq!(passes.get(), 3);
        // A recovery clears the wait: the next failure is tried at once.
        assert_eq!(attempt(t0 + ms(4_100), 0), 0);
        assert_eq!(passes.get(), 4);
    }

    /// While a pass runs, a second call (from another thread, or re-entered
    /// from inside the pass) returns the title's failure without its own
    /// pass; the flag is released when the pass returns or panics.
    #[test]
    fn a_second_call_during_a_pass_does_not_run_another() {
        use std::sync::mpsc;

        let backoff = Mutex::new(Backoff::default());
        let t0 = Instant::now();
        let ms = Duration::from_millis;

        // Re-entered from inside the pass.
        let nested = with_backoff(&backoff, || t0, 0x100, || {
            with_backoff(&backoff, || t0, 0x200, || unreachable!("a nested pass ran"))
        });
        assert_eq!(nested, 0x200);
        assert!(!backoff.lock().unwrap().in_progress);

        // From another thread while the first pass is held open.
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let shared = &backoff;
        let other = std::thread::scope(|scope| {
            let first = scope.spawn(move || {
                with_backoff(shared, || t0 + ms(10_000), 0x100, || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    1
                })
            });
            entered_rx.recv().unwrap();
            let other = with_backoff(&backoff, || t0 + ms(10_000), 0x300, || unreachable!("passes overlapped"));
            release_tx.send(()).unwrap();
            assert_eq!(first.join().unwrap(), 1);
            other
        });
        assert_eq!(other, 0x300);
        assert!(!backoff.lock().unwrap().in_progress);

        // A panicking pass releases the flag too; the next call runs.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_backoff(&backoff, || t0 + ms(20_000), 0x100, || panic!("pass failed"))
        }));
        assert!(panicked.is_err());
        assert!(!backoff.lock().unwrap_or_else(PoisonError::into_inner).in_progress);
        assert_eq!(with_backoff(&backoff, || t0 + ms(20_000), 0x100, || 1), 1);
    }

    /// An endpoint and a headset called with a person's name: the line has neither, on any bus, nor where the bus is
    /// not one it knows or is not said.
    #[cfg(windows)]
    #[test]
    fn a_persons_name_never_reaches_the_line() {
        const OWNER: &str = "Casque de Camille";
        for bus in ["BTHENUM", "BTHHFENUM", "BTHLEDEVICE", "USB", "SWD", "ROOT", "hdaudio2", OWNER, ""] {
            let line = said_of(Some(3), |text| Some(if text == Text::Bus { bus } else { OWNER }.to_owned()));
            assert!(line.starts_with("headphones, ") && !line.contains("Camille"), "{line}");
        }
        assert_eq!(said_of(Some(5), |text| (text == Text::Hardware).then(|| OWNER.to_owned())), "headset, bus not said");
        assert_eq!(said_of(None, |text| (text == Text::Bus).then(|| "USB".to_owned())), "not said, USB");
        // On the PC's own sound the driver names the hardware; what Windows calls the endpoint is not read at all.
        let own = |text| Some(if text == Text::Bus { "HDAUDIO" } else { "Realtek(R) Audio" }.to_owned());
        assert_eq!(said_of(Some(1), own), "speakers, HDAUDIO, Realtek(R) Audio");
        let source = include_str!("spatial_fallback.rs").split("mod tests {").next().unwrap();
        let keys: Vec<&str> = source.lines().filter(|l| l.contains("PROPERTYKEY = PROPERTYKEY {")).collect();
        assert_eq!(keys.len(), 3, "the kind, the bus and the hardware: {keys:?}");
        assert!(!source.contains("pid: 14"), "PKEY_Device_FriendlyName");
    }

    fn cand(
        index: usize,
        id: &str,
        name: &str,
        form_factor: Option<u32>,
        spatial_ok: bool,
        format_count: u32,
    ) -> CandidateInfo {
        CandidateInfo {
            index,
            id: Some(id.to_string()),
            said: name.to_string(),
            form_factor,
            spatial_ok,
            format_count,
            controller: false,
        }
    }

    #[test]
    fn skips_failed_virtual_sonar_and_ranks_physical_endpoints_first() {
        let candidates = vec![
            // Default virtual Sonar endpoint that failed.
            cand(0, "{sonar-game}", "SteelSeries Sonar - Gaming", Some(10), true, 4),
            // Broken virtual cable (no spatial support).
            cand(1, "{vb-cable}", "CABLE Input (VB-Audio)", Some(10), false, 0),
            // Unknown virtual endpoint that supports spatial.
            cand(2, "{sonar-chat}", "SteelSeries Sonar - Chat", Some(10), true, 8),
            // HDMI monitor audio.
            cand(3, "{hdmi}", "NVIDIA High Definition Audio", Some(9), true, 4),
            // Desktop speakers.
            cand(4, "{speakers}", "Speakers (Realtek Audio)", Some(1), true, 2),
            // Physical headset (highest priority).
            cand(5, "{headset}", "Headphones (Arctis Nova Pro)", Some(3), true, 2),
            // Endpoint with 0 formats must be excluded.
            cand(6, "{empty}", "Empty Spatial", Some(5), true, 0),
        ];

        let order = rank_fallback_candidates(&candidates, Some("{SONAR-GAME}"));
        assert_eq!(order, vec![5, 4, 3, 2]);
    }

    #[test]
    fn ties_within_same_form_factor_prefer_higher_format_count_then_index() {
        let candidates = vec![
            cand(0, "{hp-a}", "Headphones A", Some(3), true, 2),
            cand(1, "{hp-b}", "Headset B", Some(5), true, 6),
            cand(2, "{hp-c}", "Headphones C", Some(3), true, 6),
        ];
        let order = rank_fallback_candidates(&candidates, None);
        assert_eq!(order, vec![1, 2, 0]);
    }

    #[test]
    fn headphones_flag_matches_form_factor_or_preserves_original() {
        assert_eq!(headphones_flag_for_form_factor(Some(3), 0), 1);
        assert_eq!(headphones_flag_for_form_factor(Some(5), 0), 1);
        assert_eq!(headphones_flag_for_form_factor(Some(1), 1), 0);
        assert_eq!(headphones_flag_for_form_factor(Some(9), 1), 0);
        assert_eq!(headphones_flag_for_form_factor(Some(10), 1), 1);
        assert_eq!(headphones_flag_for_form_factor(None, 0), 0);
    }

    #[test]
    fn force_stereo_retry_restores_on_failure_and_keeps_on_success() {
        let mut flag: u8 = 0;

        // Failed retry must restore flag back to 0.
        let r_fail = unsafe {
            retry_with_force_stereo(&mut flag, || {
                assert_eq!(flag, 1);
                0
            })
        };
        assert_eq!(r_fail, 0);
        assert_eq!(flag, 0);

        // Successful retry returns non-zero and keeps flag at 1.
        let r_ok = unsafe {
            retry_with_force_stereo(&mut flag, || {
                assert_eq!(flag, 1);
                1
            })
        };
        assert_eq!(r_ok, 1);
        assert_eq!(flag, 1);

        // When flag is already non-zero, retry is skipped.
        let mut called = false;
        let r_skip = unsafe {
            retry_with_force_stereo(&mut flag, || {
                called = true;
                1
            })
        };
        assert_eq!(r_skip, 0);
        assert!(!called);
        assert_eq!(flag, 1);

        // Null pointer is a safe no-op.
        let r_null = unsafe { retry_with_force_stereo(std::ptr::null_mut(), || 1) };
        assert_eq!(r_null, 0);
    }

    /// The title's initializer as the tests want it: which outputs it was
    /// called on and whether in stereo.
    struct Title<'a> {
        stereo: *mut u8,
        calls: Vec<(&'a str, bool)>,
    }

    impl<'a> Title<'a> {
        /// Tries `outputs`; `works` says which calls succeed.
        fn open(
            &mut self,
            outputs: &[(&'a str, bool)],
            works: impl Fn(&str, bool) -> bool,
        ) -> Opened<&'a str> {
            let m = manager(0, 0);
            // SAFETY: a full stand-in manager and the test's own flag.
            unsafe {
                open(m.0.as_ptr().cast(), self.stereo, outputs.iter().copied(), |&name| {
                    let stereo = self.stereo.as_ref().is_some_and(|&on| on != 0);
                    self.calls.push((name, stereo));
                    u32::from(works(name, stereo))
                })
            }
        }
    }

    /// A pad that would open with its four channels, and not in stereo.
    #[test]
    fn a_controller_is_never_opened_without_stereo() {
        let _hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut flag = 0u8;
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&[("pad", true)], |_, stereo| !stereo), Opened::No);
        assert_eq!(title.calls, [("pad", true)]);
        assert_eq!(flag, 0, "given back");
        assert!(!TEMPORARY_STEREO.load(Ordering::Acquire));

        // Stereo cannot be asked for: not called at all.
        let mut title = Title { stereo: std::ptr::null_mut(), calls: Vec::new() };
        assert_eq!(title.open(&[("pad", true)], |_, _| true), Opened::No);
        assert!(title.calls.is_empty());

        // It works in stereo: the flag is this module's to end.
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&[("pad", true)], |_, stereo| stereo), Opened::On("pad", 1));
        assert_eq!(flag, 1);
        // SAFETY: the test's own flag.
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 0);

        // In stereo already, by the player or an earlier retry: opened, and
        // the flag is not this module's.
        flag = 1;
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&[("pad", true)], |_, stereo| stereo), Opened::On("pad", 1));
        assert_eq!(title.calls, [("pad", true)]);
        // SAFETY: as above.
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 1);
    }

    /// The chosen output fails with a pad among the others, which offers more
    /// than they do: it comes last, in stereo.
    #[test]
    fn the_fallback_takes_a_controller_last_and_only_in_stereo() {
        let _hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let candidates = [
            CandidateInfo { controller: true, ..cand(0, "{pad}", "Headphones (DualSense Wireless Controller)", Some(3), true, 9) },
            cand(1, "{virtual}", "CABLE Input", Some(10), true, 1),
            cand(2, "{speakers}", "Speakers (Realtek Audio)", Some(1), true, 2),
        ];
        let order = rank_fallback_candidates(&candidates, Some("{gone}"));
        assert_eq!(order, [2, 1, 0]);
        let outputs: Vec<(&str, bool)> =
            order.iter().map(|&i| (candidates[i].id.as_deref().unwrap(), candidates[i].controller)).collect();

        let mut flag = 0u8;
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&outputs, |name, _| name != "{speakers}"), Opened::On("{virtual}", 1));
        assert_eq!(title.calls, [("{speakers}", false), ("{speakers}", true), ("{virtual}", false)]);
        assert_eq!(flag, 0);

        // Only the pad is left.
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&outputs, |name, _| name == "{pad}"), Opened::On("{pad}", 1));
        assert_eq!(title.calls.last(), Some(&("{pad}", true)));
        assert!(!title.calls.contains(&("{pad}", false)));
        // SAFETY: the test's own flag.
        unsafe { end_temporary_stereo(&raw mut flag) };
        assert_eq!(flag, 0);

        // And it does not open in stereo: the title is not on it otherwise.
        let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
        assert_eq!(title.open(&outputs, |name, stereo| name == "{pad}" && !stereo), Opened::No);
        assert_eq!(flag, 0);
    }

    /// An output that opens in stereo only: the next one is not held to it.
    #[test]
    fn stereo_forced_for_a_fallback_ends_at_the_next_init() {
        let _hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        for before in [0u8, 1] {
            let mut flag = before;
            let mut title = Title { stereo: &raw mut flag, calls: Vec::new() };
            let opened = title.open(&[("speakers", false)], |_, stereo| stereo);
            assert_eq!(opened, Opened::On("speakers", 1));
            assert_eq!(flag, 1);
            // SAFETY: the test's own flag.
            unsafe { end_temporary_stereo(&raw mut flag) };
            assert_eq!(flag, before);
        }
    }

    /// Streams or rings left by a failed call end it, for a controller too.
    #[test]
    fn nothing_more_is_tried_on_what_a_failed_call_left_behind() {
        let _hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        for outputs in [[("speakers", false), ("pad", true)], [("pad", true), ("speakers", false)]] {
            let (mut m, mut flag, mut calls) = (manager(0, 0), 0u8, 0);
            let this = m.0.as_mut_ptr();
            // SAFETY: a full stand-in manager and the test's own flag.
            let opened = unsafe {
                open(this.cast(), &raw mut flag, outputs, |_| {
                    calls += 1;
                    this.add(RING_COUNT).write(1);
                    0
                })
            };
            assert_eq!((opened, calls, flag), (Opened::LeftBehind, 1, 0));
        }
    }

    #[test]
    fn spatial_step_summary_never_reports_fake_zero_hresult_for_post_format_stage() {
        assert_eq!(
            SpatialStep::ActivateFailed(0x8889_0008).summary(),
            ("Activate(ISpatialAudioClient)", Some(0x8889_0008), 0)
        );
        assert_eq!(
            SpatialStep::GetFormatFailed(0x8007_0057).summary(),
            ("IAudioFormatEnumerator::GetFormat(0)", Some(0x8007_0057), 0)
        );
        assert_eq!(
            SpatialStep::FormatUnsupported(0x8889_0008).summary(),
            ("ISpatialAudioClient::IsAudioObjectFormatSupported", Some(0x8889_0008), 0)
        );
        assert_eq!(
            SpatialStep::EmptyFormats.summary(),
            ("IAudioFormatEnumerator::GetCount(0)", None, 0)
        );
        let (step, hr, count) = SpatialStep::PostFormatStage { format_count: 4 }.summary();
        assert_eq!(hr, None);
        assert_eq!(count, 4);
        assert!(step.contains("unavailable"));
        assert!(SpatialStep::PostFormatStage { format_count: 4 }.ready());
        assert!(!SpatialStep::EmptyFormats.ready());
    }
}
