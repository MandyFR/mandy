//! The threads that make the sound: how the host runs them, and how often
//! the sound had a hole.
//!
//! The console decodes and convolves on coprocessors. Here XMA is decoded on
//! a thread of ours, and Opus and the convolutions run inside the title's own
//! calls (`super::apu`, `super::dsp`), on the title's threads that make them:
//! those are audio threads too ([`title_thread`]), whatever else the title
//! meant them for.
//!
//! Switches, read once, each on by default (`0` turns it off) but the last:
//! - `LEONIDA_AUDIO_TITLE_PRIORITY`: a title thread that decodes or convolves
//!   gets the priority it asked for, where `LEONIDA_TITLE_PRIORITY_CAP` held
//!   it at normal. The cap is for the title's job threads, which spin above
//!   the ones that record its frames; held there, a thread with the mixer's
//!   next block to make waits behind them on a processor the frame fills.
//! - `LEONIDA_AUDIO_FAST_CORES`: the XMA decoder runs where the title's threads
//!   do (`super::placement`), not on a hybrid processor's efficiency cores.
//! - `LEONIDA_AUDIO_HIGH_QOS`: Windows never slows the audio threads down to
//!   save power (EcoQoS), as it may with a window that is not in front.
//! - `LEONIDA_AUDIO_MMCSS` (off by default): the XMA decoder, and the title's audio threads that
//!   run at time-critical, join the "Pro Audio" class. On a small processor it
//!   can take the time of threads the sound waits for.
//!
//! **Holes.** [`xma_gap`] and [`mixer_gap`] count them, in every build: one
//! INFO line, `audio: holes in the sound so far`, at the first and then each
//! power of two. Source: `docs/credits.md`.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

macro_rules! switch {
    ($fn:ident, $read:ident, $name:literal, $what:literal) => {
        pub(crate) fn $fn() -> bool {
            static ON: OnceLock<bool> = OnceLock::new();
            *ON.get_or_init(|| {
                let on = leonida_core::switch::$read($name);
                if on {
                    tracing::info!(concat!("audio: ", $what, " (", $name, ")"));
                }
                on
            })
        }
    };
}

switch!(title_priority, on_by_default, "LEONIDA_AUDIO_TITLE_PRIORITY", "the title's threads that decode keep the priority they asked for");
switch!(fast_cores, on_by_default, "LEONIDA_AUDIO_FAST_CORES", "the XMA decoder runs on the title's processors");
switch!(high_qos, on_by_default, "LEONIDA_AUDIO_HIGH_QOS", "audio threads are kept out of the power-saving class");
switch!(mmcss, on, "LEONIDA_AUDIO_MMCSS", "audio threads join the Pro Audio class");

/// Takes the calling thread out of Windows' power-saving class. Whether the
/// host did.
#[cfg(windows)]
fn keep_full_speed() -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
        THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
    };
    let keep = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the calling thread, and a state the host reads during the call.
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const keep).cast(),
            size_of_val(&keep) as u32,
        ) != 0
    }
}

/// Puts the calling thread in the "Pro Audio" class, for as long as it lives.
/// Whether the host did.
#[cfg(windows)]
fn join_pro_audio() -> bool {
    type Set = unsafe extern "system" fn(*const u16, *mut u32) -> *mut std::ffi::c_void;
    let Some(address) = crate::host::function("avrt.dll", "AvSetMmThreadCharacteristicsW") else { return false };
    // SAFETY: the documented signature of the system's export.
    let set: Set = unsafe { std::mem::transmute(address) };
    let mut task = 0;
    // SAFETY: a NUL-terminated class name and a writable index.
    !unsafe { set(windows_sys::w!("Pro Audio"), &mut task) }.is_null()
}

#[cfg(windows)]
fn priority() -> i32 {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    // SAFETY: the calling thread.
    unsafe { GetThreadPriority(GetCurrentThread()) }
}

/// Called by the XMA decoder as it starts, its priority set.
pub(crate) fn decoder_thread() {
    #[cfg(windows)]
    {
        let bound = fast_cores() && super::placement::bind_audio();
        let full_speed = high_qos() && keep_full_speed();
        let pro_audio = mmcss() && join_pro_audio();
        if bound || full_speed || pro_audio {
            tracing::info!(priority = priority(), bound, full_speed, pro_audio, "audio: the XMA decoder's thread");
        }
    }
}

/// Called by a title thread at each block it has decoded or convolved: the
/// first time, what the switches ask for it.
#[inline]
pub(crate) fn title_thread(what: &'static str) {
    thread_local! {
        static SEEN: Cell<bool> = const { Cell::new(false) };
    }
    if !SEEN.replace(true) {
        title_thread_once(what);
    }
}

#[cold]
fn title_thread_once(what: &'static str) {
    #[cfg(windows)]
    {
        const TIME_CRITICAL: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_TIME_CRITICAL;
        // Asked for by the title and held at normal: given now if the switch
        // says so, and said either way.
        let held = super::kernel::audio_priority(title_priority());
        let full_speed = high_qos() && keep_full_speed();
        let priority = priority();
        let pro_audio = mmcss() && priority == TIME_CRITICAL && join_pro_audio();
        tracing::info!(what, priority, held_at_normal = ?held, full_speed, pro_audio, "audio: a title thread that makes sound");
    }
    #[cfg(not(windows))]
    let _ = what;
}

/// The shortest hole that counts: the title mixes a block of 5.3 ms every
/// 5.3 ms, so a ring empty for two of them was asked and had nothing.
const XMA_HOLE: Duration = Duration::from_millis(11);
/// A convolution's blocks are 21.3 ms of sound: two in a row later than this
/// left the output without one.
const MIXER_HOLE: Duration = Duration::from_millis(43);
/// A longer wait is a voice or a mixer that stood, not a hole.
const STOOD: Duration = Duration::from_secs(1);

/// Holes and the longest, in microseconds: of XMA voices, of the mixer.
static XMA: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static MIXER: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn is_hole(waited: Duration, least: Duration) -> bool {
    (least..STOOD).contains(&waited)
}

fn hole(of: &[AtomicU64; 2], waited: Duration) {
    let n = of[0].fetch_add(1, Relaxed) + 1;
    of[1].fetch_max(waited.as_micros() as u64, Relaxed);
    if n.is_power_of_two() {
        let ms = |of: &[AtomicU64; 2]| of[1].load(Relaxed) as f64 / 1000.0;
        tracing::info!(
            xma_voices = XMA[0].load(Relaxed),
            xma_longest_ms = ms(&XMA),
            mixer_late = MIXER[0].load(Relaxed),
            mixer_longest_ms = ms(&MIXER),
            "audio: holes in the sound so far"
        );
    }
}

/// An XMA voice's ring, read empty at `emptied`, has a block again.
pub(crate) fn xma_gap(emptied: Instant) {
    let waited = emptied.elapsed();
    if is_hole(waited, XMA_HOLE) {
        hole(&XMA, waited);
    }
}

/// A convolution stream's block comes, the one before it at `last`.
pub(crate) fn mixer_gap(last: Instant) {
    let waited = last.elapsed();
    if is_hole(waited, MIXER_HOLE) {
        hole(&MIXER, waited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_is_longer_than_two_blocks_and_shorter_than_a_stand() {
        let ms = Duration::from_millis;
        assert!(!is_hole(ms(10), XMA_HOLE));
        assert!(is_hole(ms(11), XMA_HOLE));
        assert!(!is_hole(ms(42), MIXER_HOLE));
        assert!(is_hole(ms(90), MIXER_HOLE));
        assert!(!is_hole(STOOD, XMA_HOLE));
        assert!(!is_hole(ms(5000), MIXER_HOLE));
    }

    #[test]
    fn holes_are_counted_with_the_longest() {
        let of = [const { AtomicU64::new(0) }; 2];
        hole(&of, Duration::from_millis(20));
        hole(&of, Duration::from_millis(90));
        hole(&of, Duration::from_millis(30));
        assert_eq!(of.each_ref().map(|v| v.load(Relaxed)), [3, 90_000]);
    }

    #[cfg(windows)]
    #[test]
    fn the_host_takes_a_thread_out_of_the_power_saving_class() {
        assert!(keep_full_speed());
    }
}
