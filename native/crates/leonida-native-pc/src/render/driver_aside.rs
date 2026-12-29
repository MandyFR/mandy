//! The driver's compiles behind the game, kept off the processors a frame is made on (`LEONIDA_NATIVE_DRIVER_ASIDE`: on by itself on
//! Intel's cards, whose driver kept four processors of a player's sixteen busy in the usual engine while a quarter of the sound came too late, and with any
//! card on a processor that has [`SLOW_ENOUGH`] slow cores or more).
//!
//! An RTX 4070 Laptop's driver took five to six of such a processor's 22 while somebody played. With this 1, 0 and 6 frames of a run's three laps took over
//! 50 ms; without it 6, 3 and 13 in the run before and 13, 6 and 28 in the one after, at 38.8, 37.4 and 33.7 frames a second against 38.8, 38.5, 33.2 and
//! 35.4, 33.8, 31.2.
//!
//! For minutes after pipelines were made or read the driver compiles their programs again, better fitted to how they are used, on idle threads of
//! Direct3D's ("D3D Background Thread N"). They run where a processor has nothing else to do: that may be the other half of a core the engine's
//! threads run on, and on a laptop the power they take is the card's too. With this they go on on the slow cores of a processor that has two kinds,
//! on the last eighth of one with twelve or more of one kind, and in Windows' efficiency mode. They end later, so for longer the card runs what the
//! first compile made. (The usual engine's `LEONIDA_DRIVER_THREADS_ASIDE`, which counts here too; origin: NOTICE.md.)
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessAffinityMask, OpenThread, SetThreadAffinityMask, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_INFORMATION, ThreadPowerThrottling,
};

/// They are left one processor of so many, two at least, where all are of one kind.
const SHARE: u32 = 8;
/// The fewest processors for that.
const LEAST: u32 = 12;
/// So many slow cores have room for them: of fewer, the engine's own threads need each.
const SLOW_ENOUGH: u32 = 4;

fn asked_for() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| wanted(|name| std::env::var(name).ok(), super::card::intels(), super::tick::slow_cores()))
}

/// What somebody said, by this engine's name first; without a word, whether it is a card of Intel's or there are slow cores enough.
fn wanted(said: impl Fn(&str) -> Option<String>, intels: bool, slow: u64) -> bool {
    let said = ["LEONIDA_NATIVE_DRIVER_ASIDE", "LEONIDA_DRIVER_THREADS_ASIDE"].iter().filter_map(|name| said(name)).find(|v| !v.trim().is_empty());
    said.map_or(intels || slow.count_ones() >= SLOW_ENOUGH, |v| ["1", "on", "true", "yes"].contains(&v.trim().to_ascii_lowercase().as_str()))
}

/// Where they go, of the processors `allowed` with the slow ones `slow`. None: they stay where they are.
fn aside_of(allowed: u64, slow: u64) -> Option<u64> {
    if slow & allowed != 0 {
        return Some(slow & allowed);
    }
    let of = allowed.count_ones();
    if of < LEAST {
        return None;
    }
    let keep = (of / SHARE).next_multiple_of(2).max(2);
    let mut left = allowed;
    while left.count_ones() > keep {
        left &= left - 1;
    }
    Some(left)
}

fn place() -> Option<u64> {
    static TO: OnceLock<Option<u64>> = OnceLock::new();
    *TO.get_or_init(|| {
        let (mut allowed, mut all) = (0, 0);
        // SAFETY: a plain question about this process, with two numbers for the answer.
        let known = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut all) } != 0;
        let to = known.then(|| aside_of(allowed as u64, super::tick::slow_cores())).flatten();
        match to {
            Some(to) => tracing::info!("PC renderer: what the driver compiles behind the game goes on on {} of {} processors ({to:#x})", to.count_ones(), allowed.count_ones()),
            None => tracing::info!("PC renderer: what the driver compiles behind the game stays where it is: this processor has too few cores"),
        }
        to
    })
}

/// Puts those of the threads `now` aside that are not among `placed` yet, which has the ones still there after it.
pub(super) fn put(now: impl Iterator<Item = u32>, placed: &mut Vec<u32>) {
    if !asked_for() {
        return;
    }
    let Some(to) = place() else { return };
    let now: Vec<u32> = now.collect();
    placed.retain(|id| now.contains(id));
    for id in now {
        if !placed.contains(&id) && settle(id, to) {
            placed.push(id);
        }
    }
}

fn settle(id: u32, to: u64) -> bool {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    };
    // SAFETY: a handle for these two wishes, closed behind them; `state` outlives its call.
    unsafe {
        let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_INFORMATION, 0, id);
        if thread.is_null() {
            return false;
        }
        let moved = SetThreadAffinityMask(thread, to as usize) != 0;
        // (An older Windows has no such mode: the place counts.)
        SetThreadInformation(thread, ThreadPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32);
        CloseHandle(thread);
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_itself_it_is_for_intels_cards_and_where_slow_cores_are() {
        assert_eq!([(true, 0), (false, 0), (false, 0x3000), (false, 0x3f_f000)].map(|(intels, slow)| wanted(|_| None, intels, slow)), [true, false, false, true]);
        assert!(!wanted(|name| (name == "LEONIDA_DRIVER_THREADS_ASIDE").then(|| "0".into()), true, 0x3f_f000));
        assert!(wanted(|name| Some(if name == "LEONIDA_NATIVE_DRIVER_ASIDE" { "1".into() } else { "0".into() }), false, 0));
    }

    #[test]
    fn they_get_the_slow_cores_or_the_last_few_of_many() {
        assert_eq!(aside_of(0x3f_ffff, 0x3f_f000), Some(0x3f_f000));
        assert_eq!(aside_of(0x0f_ffff, 0x3f_f000), Some(0x0f_f000), "only what the program may use");
        assert_eq!(aside_of(0xffff, 0), Some(0xc000));
        assert_eq!(aside_of(0xffff_ffff, 0), Some(0xf000_0000));
        assert_eq!(aside_of(0xfff, 0), Some(0xc00));
        assert_eq!(aside_of(0xff, 0), None);
        assert_eq!(aside_of(0xff, 0xff00), None, "slow ones it may not use");
    }

    #[test]
    fn a_thread_goes_where_it_is_told() {
        let (tell, told) = std::sync::mpsc::channel::<()>();
        let (id, its) = std::sync::mpsc::channel();
        let waits = std::thread::spawn(move || {
            // SAFETY: plain questions about this thread.
            id.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }).unwrap();
            told.recv().unwrap();
            // SAFETY: as above; the answer is what it could run on before.
            unsafe { SetThreadAffinityMask(windows_sys::Win32::System::Threading::GetCurrentThread(), 1) }
        });
        assert!(settle(its.recv().unwrap(), 1));
        tell.send(()).unwrap();
        assert_eq!(waits.join().unwrap(), 1);
        assert!(!settle(0, 1), "no such thread");
    }
}
