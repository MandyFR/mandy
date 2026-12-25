//! The threads that make the sound: how the host runs them. How often they
//! were late is `crate::sound_log`'s to say.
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
//! `LEONIDA_STEADIER_SOUND` ("Steadier sound" in F1, off by default), for sound that crackles, is that class and a
//! longer reserve of decoded sound (`super::audio`, `LEONIDA_XMA_LEAD_MS`) in one; a variable of either goes first.
//! F1 changes it in play (`leonida_core::live`): a thread joins the class or leaves it as it goes on to its next block
//! ([`class_followed`]), for only the thread itself can.
//!
//! Source: `docs/credits.md`.

use std::cell::Cell;
use std::sync::OnceLock;

use leonida_core::live::Live;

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

/// `LEONIDA_STEADIER_SOUND`, as F1 has it now.
pub(crate) fn steadier() -> bool {
    static ON: Live = Live::new(|| {
        let on = leonida_core::switch::on("LEONIDA_STEADIER_SOUND");
        if on {
            tracing::info!(
                "audio: steadier sound: more of it is kept ready, and its threads join the Pro Audio class (LEONIDA_STEADIER_SOUND)"
            );
        }
        u32::from(on)
    });
    ON.is_on()
}

fn mmcss() -> bool {
    static ON: Live = Live::new(|| {
        const NAME: &str = "LEONIDA_AUDIO_MMCSS";
        let value = std::env::var_os(NAME).filter(|v| !v.to_string_lossy().trim().is_empty());
        let on = mmcss_from(value.as_ref().map(|v| leonida_core::switch::value_on(NAME, Some(v))), steadier());
        if on {
            tracing::info!("audio: audio threads join the Pro Audio class (LEONIDA_AUDIO_MMCSS, LEONIDA_STEADIER_SOUND)");
        }
        u32::from(on)
    });
    ON.is_on()
}

/// [`mmcss`] for what its own variable says, if it is given, and the option.
fn mmcss_from(own: Option<bool>, steadier: bool) -> bool {
    own.unwrap_or(steadier)
}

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

/// Puts the calling thread in the "Pro Audio" class: the host's handle for it, 0 where it does not take it.
#[cfg(windows)]
fn join_pro_audio() -> usize {
    type Set = unsafe extern "system" fn(*const u16, *mut u32) -> *mut std::ffi::c_void;
    let Some(address) = crate::host::function("avrt.dll", "AvSetMmThreadCharacteristicsW") else { return 0 };
    // SAFETY: the documented signature of the system's export.
    let set: Set = unsafe { std::mem::transmute(address) };
    let mut task = 0;
    // SAFETY: a NUL-terminated class name and a writable index.
    unsafe { set(windows_sys::w!("Pro Audio"), &mut task) as usize }
}

/// Takes the calling thread out of the class it joined with that `handle`: it runs at its own priority again.
#[cfg(windows)]
fn leave_pro_audio(handle: usize) -> bool {
    type Revert = unsafe extern "system" fn(*mut std::ffi::c_void) -> i32;
    let Some(address) = crate::host::function("avrt.dll", "AvRevertMmThreadCharacteristics") else { return false };
    // SAFETY: the documented signature of the system's export.
    let revert: Revert = unsafe { std::mem::transmute(address) };
    // SAFETY: the handle this thread was given as it joined.
    unsafe { revert(handle as *mut std::ffi::c_void) != 0 }
}

thread_local! {
    /// How the calling thread stands with the class: [`OUT`], [`NOT_TAKEN`], or in it, by the host's handle.
    static CLASS: Cell<usize> = const { Cell::new(OUT) };
}
const OUT: usize = 0;
/// The class is wanted and this thread is not in it: the host did not take it, or it is none that joins. Not asked for
/// again until it was turned off.
const NOT_TAKEN: usize = usize::MAX;

/// What a thread that stands at `now` does where the class is `wanted` or not.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Stay,
    Join,
    /// With the host's handle.
    Leave(usize),
    Forget,
}

fn step(now: usize, wanted: bool) -> Step {
    match (now, wanted) {
        (OUT, true) => Step::Join,
        (OUT, false) | (_, true) => Step::Stay,
        (NOT_TAKEN, false) => Step::Forget,
        (handle, false) => Step::Leave(handle),
    }
}

/// Has the calling thread, one that makes sound, in the "Pro Audio" class while that is asked for and out of it while it
/// is not; `joins` says whether it is one that joins. Whether it is in. Called at each block: with nothing changed, two
/// loads and a compare.
#[inline]
fn class_followed(joins: impl FnOnce() -> bool) -> bool {
    let (now, wanted) = (CLASS.get(), mmcss());
    if wanted != (now != OUT) {
        change_class(now, wanted, joins());
    }
    !matches!(CLASS.get(), OUT | NOT_TAKEN)
}

#[cold]
fn change_class(now: usize, wanted: bool, joins: bool) {
    let to = match step(now, wanted) {
        Step::Stay => now,
        #[cfg(windows)]
        Step::Join if joins => match join_pro_audio() {
            0 => NOT_TAKEN,
            handle => handle,
        },
        Step::Join => NOT_TAKEN,
        #[cfg(windows)]
        Step::Leave(handle) => {
            let left = leave_pro_audio(handle);
            tracing::info!(left, "audio: a thread that makes sound leaves the Pro Audio class");
            OUT
        }
        #[cfg(not(windows))]
        Step::Leave(_) => OUT,
        Step::Forget => OUT,
    };
    #[cfg(not(windows))]
    let _ = joins;
    CLASS.set(to);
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
        let pro_audio = class_followed(|| true);
        if bound || full_speed || pro_audio {
            tracing::info!(priority = priority(), bound, full_speed, pro_audio, "audio: the XMA decoder's thread");
        }
    }
}

/// Called by a thread of ours that makes sound as it goes on to more of it: "Steadier sound" may have been changed.
#[inline]
pub(crate) fn goes_on() {
    class_followed(|| true);
}

thread_local! {
    static SEEN: Cell<bool> = const { Cell::new(false) };
}

/// Called by a thread that decodes Opus beside the title's mixer
/// (`super::apu`) as it starts: at "highest", below the mixer.
pub(crate) fn opus_thread() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
        // SAFETY: the calling thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        if fast_cores() {
            super::placement::bind_audio();
        }
        if high_qos() {
            keep_full_speed();
        }
        goes_on();
    }
}

/// Called by a title thread at each block it has decoded or convolved: the
/// first time, what the switches ask for it; then the class, which F1 changes in play.
#[inline]
pub(crate) fn title_thread(what: &'static str) {
    if SEEN.replace(true) {
        title_class();
    } else {
        title_thread_once(what);
    }
}

/// [`class_followed`] for a title thread: those that run at time-critical join.
#[inline]
fn title_class() -> bool {
    #[cfg(windows)]
    {
        const TIME_CRITICAL: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_TIME_CRITICAL;
        class_followed(|| priority() == TIME_CRITICAL)
    }
    #[cfg(not(windows))]
    false
}

/// Whether the calling thread is one of the title's that make sound.
#[inline]
pub(crate) fn makes_sound() -> bool {
    SEEN.get()
}

#[cfg(test)]
pub(crate) fn make_sound_here() {
    SEEN.set(true);
}

#[cold]
fn title_thread_once(what: &'static str) {
    #[cfg(windows)]
    {
        // Asked for by the title and held down: given now if the switch
        // says so, and said either way.
        let held = super::kernel::audio_priority(title_priority());
        let full_speed = high_qos() && keep_full_speed();
        let priority = priority();
        let pro_audio = title_class();
        tracing::info!(what, priority, held_at_normal = ?held, full_speed, pro_audio, "audio: a title thread that makes sound");
        crate::sound_log::start();
    }
    #[cfg(not(windows))]
    let _ = what;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steadier_sound_asks_for_the_class_unless_its_variable_says_otherwise() {
        assert_eq!([false, true].map(|steadier| mmcss_from(None, steadier)), [false, true]);
        assert_eq!([false, true].map(|own| mmcss_from(Some(own), !own)), [false, true]);
    }

    #[cfg(windows)]
    #[test]
    fn the_host_takes_a_thread_out_of_the_power_saving_class() {
        assert!(keep_full_speed());
    }

    /// A thread joins once and leaves once, and one the host does not take, or that is not to join, is not asked for
    /// again at each block.
    #[test]
    fn a_thread_follows_the_class_as_it_is_turned_on_and_off() {
        assert_eq!(step(OUT, false), Step::Stay);
        assert_eq!(step(OUT, true), Step::Join);
        assert_eq!(step(0x1234, true), Step::Stay);
        assert_eq!(step(0x1234, false), Step::Leave(0x1234));
        assert_eq!(step(NOT_TAKEN, true), Step::Stay);
        assert_eq!(step(NOT_TAKEN, false), Step::Forget);
        CLASS.set(OUT);
        change_class(OUT, true, false);
        assert_eq!(CLASS.get(), NOT_TAKEN);
        change_class(NOT_TAKEN, false, false);
        assert_eq!(CLASS.get(), OUT);
    }

    /// The host's own class, on a thread of the test's: in, out at its own priority again, and in again.
    #[cfg(windows)]
    #[test]
    fn the_host_gives_a_thread_back_its_own_priority() {
        std::thread::spawn(|| {
            let own = priority();
            for _ in 0..2 {
                change_class(OUT, true, true);
                if CLASS.get() == NOT_TAKEN {
                    println!("the host's Pro Audio class is not there: not tried");
                    return;
                }
                assert!(!matches!(CLASS.get(), OUT | NOT_TAKEN));
                assert!(leave_pro_audio(CLASS.replace(OUT)));
                assert_eq!(priority(), own);
            }
        })
        .join()
        .expect("the thread");
    }
}
