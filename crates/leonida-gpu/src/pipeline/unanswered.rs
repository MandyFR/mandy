//! A pipeline that was not made for a reason that is not its own: the graphics card was lost (Windows restarted its
//! driver, or another program brought it down), or the PC had no memory left.
//!
//! The precompile's processes answered for such a pipeline as for one this PC has none of. With the card lost every
//! other pipeline of the process fails at once too, so hundreds went by in a second as looked at; the list was noted as
//! made, and none of them was made before another driver came. Now the process ends there, with a code of its own
//! ([`NoAnswer::code`]), and another goes on with that pipeline (`apps/leonida/src/warm.rs`, `drive`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::headroom::{self, Sample};

/// Why nothing is known of a pipeline that was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    CardLost,
    NoMemory,
}

/// How the reason of a process begins that found no memory and ended for it.
pub const NO_MEMORY_SAID: &str = "no memory left";

impl NoAnswer {
    /// Of a pipeline that was not made: `gone`: the device is not there any more, `short`: the driver had no memory for
    /// it, nor had the PC ([`was_short`]). `None`: this PC has no such pipeline.
    pub(super) fn of(gone: bool, short: bool) -> Option<NoAnswer> {
        if gone { Some(NoAnswer::CardLost) } else { short.then_some(NoAnswer::NoMemory) }
    }

    /// What a process ends with.
    pub fn code(self) -> u32 {
        match self {
            // (As `crate::ending` ends a process whose card is lost.)
            NoAnswer::CardLost => LOST,
            NoAnswer::NoMemory => NO_MEMORY,
        }
    }

    /// Of the end of a process, in the words of the precompile (`exit code: 0x887a0005`).
    pub fn ended(why: &str) -> Option<NoAnswer> {
        if why.starts_with(NO_MEMORY_SAID) || NO_ROOM_FOR_A_PROCESS.iter().any(|said| why.ends_with(said)) {
            return Some(NoAnswer::NoMemory);
        }
        let code = why.strip_prefix("exit code: ")?;
        let code = code.strip_prefix("0x").map_or_else(|| code.parse(), |hex| u32::from_str_radix(hex, 16)).ok()?;
        match code {
            LOST | HUNG | RESET | DRIVER_ERROR => Some(NoAnswer::CardLost),
            // It got no device, where the precompile that started it had one.
            _ if code == crate::refusal::EXIT as u32 => Some(NoAnswer::CardLost),
            NO_MEMORY | COMMITMENT_LIMIT => Some(NoAnswer::NoMemory),
            _ => None,
        }
    }
}

/// DXGI_ERROR_DEVICE_REMOVED, _HUNG, _RESET and DXGI_ERROR_DRIVER_INTERNAL_ERROR.
const LOST: u32 = 0x887A_0005;
const HUNG: u32 = 0x887A_0006;
const RESET: u32 = 0x887A_0007;
const DRIVER_ERROR: u32 = 0x887A_0020;
/// STATUS_NO_MEMORY, and STATUS_COMMITMENT_LIMIT: Windows can promise no more.
const NO_MEMORY: u32 = 0xC000_0017;
const COMMITMENT_LIMIT: u32 = 0xC000_012D;
/// What Windows says of a process it has no memory to start (not enough memory, out of memory, no system resources, the
/// paging file too small), as `std` ends such an error whatever the language.
const NO_ROOM_FOR_A_PROCESS: [&str; 4] = ["(os error 8)", "(os error 14)", "(os error 1450)", "(os error 1455)"];

/// When [`watch`] saw last that the PC had little memory left.
static SHORT: Mutex<Option<Instant>> = Mutex::new(None);

/// From now on a thread of this process looks whether the PC has little memory left ([`was_short`]).
pub fn watch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(begin_to_watch);
}

fn begin_to_watch() {
    let look = || loop {
        if headroom::sample(headroom::MAX_AGE).is_some_and(is_short) {
            *SHORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        std::thread::sleep(headroom::MAX_AGE);
    };
    if let Err(e) = std::thread::Builder::new().name("leonida-memory-left".into()).spawn(look) {
        tracing::debug!(error = %e, "pipelines: nobody looks at the memory while they are made");
    }
}

/// Little is left, as for whoever begins to make another one (`super::admission`).
fn is_short((commit, phys, _): Sample) -> bool {
    commit.min(phys) < super::admission::COMMIT_LOW_BYTES
}

/// Whether the PC had little memory left at some time since `since`. A driver may say "no memory" of a pipeline its
/// compiler merely failed on; and what did fail for want of memory has given its own back when it says so, so that how
/// it is by then is not enough.
pub fn was_short(since: Instant) -> bool {
    let seen = *SHORT.lock().unwrap_or_else(|e| e.into_inner());
    was_short_by(since, seen, headroom::sample(Duration::ZERO))
}

/// The same, by when it was last `seen` so and by what it has now.
fn was_short_by(since: Instant, seen: Option<Instant>, now: Option<Sample>) -> bool {
    now.is_none_or(is_short) || seen.is_some_and(|at| at >= since)
}

/// How much memory the PC has left, in bytes: what Windows can still promise or the RAM, whichever is less. `None`: nobody knows.
pub fn memory_left() -> Option<u64> {
    headroom::sample(Duration::ZERO).map(|(commit, phys, _)| commit.min(phys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use NoAnswer::*;

    #[test]
    fn a_lost_card_comes_before_the_memory_and_neither_is_the_pipelines_own() {
        assert_eq!(NoAnswer::of(false, false), None, "this PC has none of it");
        assert_eq!(NoAnswer::of(false, true), Some(NoMemory));
        assert_eq!(NoAnswer::of(true, false), Some(CardLost));
        assert_eq!(NoAnswer::of(true, true), Some(CardLost));
    }

    /// A driver may say "no memory" of a pipeline its compiler merely failed on. It is believed where the PC had little at
    /// some time since the pipeline was begun: what failed for want of memory has given its own back when it says so.
    #[test]
    fn a_driver_without_memory_is_believed_where_the_pc_had_little() {
        const GB: u64 = 1 << 30;
        let has = |commit: u64, phys: u64| Some((commit * GB, phys * GB, 0));
        let began = Instant::now();
        let (before, after) = (began - Duration::from_secs(1), began + Duration::from_secs(1));
        assert!(!was_short_by(began, None, has(20, 20)), "it had plenty all the time");
        assert!(!was_short_by(began, Some(before), has(20, 20)), "that was before");
        assert!(was_short_by(began, Some(after), has(20, 20)), "it was short meanwhile");
        assert!(was_short_by(began, None, has(1, 20)) && was_short_by(began, None, has(20, 1)), "it is now");
        // Under 2 GiB, neither more nor less.
        let just = |bytes: u64| [Some((bytes, 20 * GB, 0)), Some((20 * GB, bytes, 0))].map(|now| was_short_by(began, None, now));
        assert_eq!((just(2 * GB - 1), just(2 * GB)), ([true; 2], [false; 2]));
        assert!(was_short_by(began, None, None), "nobody knows");
    }

    #[test]
    fn the_end_of_a_process_tells_it() {
        use std::os::windows::process::ExitStatusExt;
        let ended = |code: u32| NoAnswer::ended(&std::process::ExitStatus::from_raw(code).to_string());
        for of in [CardLost, NoMemory] {
            assert_eq!(ended(of.code()), Some(of));
        }
        // The other three codes of a lost card, and the one a process ends with that gets no device
        // (`crate::refusal::EXIT`).
        for code in [0x887A_0006, 0x887A_0007, 0x887A_0020, crate::refusal::EXIT as u32] {
            assert_eq!(ended(code), Some(CardLost), "{code:#x}");
        }
        // Windows ended it as it began: it had no memory to promise.
        assert_eq!(ended(0xC000_012D), Some(NoMemory));
        assert_eq!(NoAnswer::ended(&format!("{NO_MEMORY_SAID}: memory allocation of 64 bytes failed")), Some(NoMemory));
        assert_eq!(NoAnswer::ended("could not start: The paging file is too small. (os error 1455)"), Some(NoMemory));
        // A crash, an interrupt, an end from outside, a compiler that hung or took it all: the pipeline's, or nobody's.
        for code in [0xC000_0005, 0xC000_0409, 0xC000_013A, 0xC000_0142, 1, 3, 4, 5] {
            assert_eq!(ended(code), None, "{code:#x}");
        }
        for why in ["hung for 180 s", "took 6.1 GB of memory (1.0 GB of RAM left)", "could not start: Access is denied. (os error 5)", ""] {
            assert_eq!(NoAnswer::ended(why), None, "{why}");
        }
    }
}
