//! « Steadier sound », for sound that crackles in the game: the threads that make it are in Windows' "Pro Audio" class, which runs them ahead of a processor
//! that the frame fills. (The other half of what the usual engine does for it, more of each voice decoded in advance, is so here at all times: a voice is
//! decoded as far as there is room.) From the usual engine's `audiothreads.rs`.
//!
//! Only a thread itself can join or leave, so each looks at every order whether the player wants it: two loads and a compare.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::core::w;

static WANTED: AtomicBool = AtomicBool::new(false);

/// The player wants it so from now on, or not.
pub fn steadier(on: bool) {
    WANTED.store(on, Relaxed);
}

/// How the calling thread stands with the class.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Out,
    /// By Windows' handle for it.
    In(usize),
    /// It is wanted, and this thread is none that joins, or Windows did not take it: it does not ask again until it was turned off.
    NotTaken,
}

// (A plain value, with nothing to do at the end of a thread.)
thread_local!(static CLASS: Cell<Class> = const { Cell::new(Class::Out) });

/// The calling thread makes sound and goes on to more of it.
#[inline]
pub(crate) fn goes_on() {
    if WANTED.load(Relaxed) != (CLASS.get() != Class::Out) {
        change();
    }
}

#[cold]
fn change() {
    let to = match CLASS.get() {
        // SAFETY: this thread's own handle and priority, and a class there is; the engine's threads that mix run at that priority, as ours do.
        Class::Out => unsafe {
            let mut task = 0;
            let joins = GetThreadPriority(GetCurrentThread()) == THREAD_PRIORITY_TIME_CRITICAL.0;
            let handle = joins.then(|| AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task).ok()).flatten();
            handle.map_or(Class::NotTaken, |handle| Class::In(handle.0 as usize))
        },
        Class::In(handle) => {
            // SAFETY: the handle this thread was given as it joined.
            let _ = unsafe { AvRevertMmThreadCharacteristics(HANDLE(handle as *mut _)) };
            Class::Out
        }
        Class::NotTaken => Class::Out,
    };
    if matches!(to, Class::In(_)) {
        once!(info, "sound: steadier sound: the threads that make it join Windows' Pro Audio class");
    }
    CLASS.set(to);
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::SetThreadPriority;

    use super::*;

    #[test]
    fn a_thread_that_makes_sound_joins_while_it_is_wanted_and_no_other() {
        let stands = |critical: bool| {
            let run = move || {
                if critical {
                    // SAFETY: this thread's own.
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }.unwrap();
                }
                [false, true, true, false].map(|on| {
                    steadier(on);
                    goes_on();
                    CLASS.get()
                })
            };
            std::thread::spawn(run).join().unwrap()
        };
        assert!(stands(false) == [Class::Out, Class::NotTaken, Class::NotTaken, Class::Out]);
        let [before, joined, still, after] = stands(true);
        // (Windows may have its reasons not to take one: a system without that service.)
        assert!(before == Class::Out && joined != Class::Out && joined == still && after == Class::Out);
    }
}
