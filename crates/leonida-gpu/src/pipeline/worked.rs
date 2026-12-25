//! How long a pipeline's making took, and how much of that its thread was at
//! work: for the line about a draw that stood for its pipeline ([`super::make`]).
//!
//! The two tell a compile from a wait. A thread that compiles is at work all the
//! time. One that was hardly at work stood for somebody else: for the driver's
//! read of its own cache, which holds every other making (`crate::drivercache`),
//! or for the lock of the system's shader cache, which has the second half of every
//! blob. (4.4 to 4.5 s in drives on an RTX 5090, for a pipeline from its blob that
//! took 2.5 ms at other times: the time alone did not say which.)
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The processor time this thread took so far.
fn at_work() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: this thread's own handle and four valid out pointers.
    if unsafe { GetThreadTimes(GetCurrentThread(), &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return Duration::ZERO;
    }
    let of = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((of(kernel) + of(user)) * 100)
}

/// A making under way on this thread.
pub(super) struct Began {
    at: Instant,
    work: Duration,
}

impl Began {
    pub(super) fn now() -> Began {
        Began { at: Instant::now(), work: at_work() }
    }
}

/// A pipeline's last making: the milliseconds it took and those its thread was
/// at work, 32 bits each.
pub(super) struct Worked(AtomicU64);

impl Worked {
    pub(super) const fn new() -> Worked {
        Worked(AtomicU64::new(0))
    }

    /// The making that `began` on this thread is over.
    pub(super) fn ended(&self, began: &Began) {
        let ms = |d: Duration| u64::from(u32::try_from(d.as_millis()).unwrap_or(u32::MAX));
        self.0.store(ms(began.at.elapsed()) << 32 | ms(at_work().saturating_sub(began.work)), Relaxed);
    }

    /// Milliseconds of its last making, and of those its thread was at work.
    /// (The system counts the latter in steps of a clock tick, 16 ms.)
    pub(super) fn ms(&self) -> (u32, u32) {
        let both = self.0.load(Relaxed);
        ((both >> 32) as u32, both as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_waits_is_told_from_one_that_works() {
        let one = Worked::new();
        assert_eq!(one.ms(), (0, 0));
        let began = Began::now();
        std::thread::sleep(Duration::from_millis(300));
        one.ended(&began);
        let (took, work) = one.ms();
        assert!(took >= 290 && work <= 50, "asleep: {work} of {took} ms");
        // At work until the system has counted 300 ms of it, however busy the PC is.
        let began = Began::now();
        while at_work().saturating_sub(began.work) < Duration::from_millis(300) {
            std::hint::spin_loop();
        }
        one.ended(&began);
        let (took, work) = one.ms();
        assert!(work >= 300 && took >= 250, "at work: {work} of {took} ms");
    }
}
