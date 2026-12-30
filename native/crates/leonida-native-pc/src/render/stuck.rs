//! A pipeline the driver's compiler does not come back from, and an end to that before play (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! A compiler can wait for something that never comes, or go round for ever. Nobody can stop it but by ending its process. So the process that compiles
//! looks at itself once a second, and ends when there is nothing to wait for any more; whoever started it goes on from there.
//!
//! The processor tells the two apart. A compiler that waits takes nothing of it: with [`AT_REST`] of that none is at work, however slow the PC, and that
//! counts as a crash does ([`super::broken`]): the pipeline is made alone, and if that ends so as well, it is left out from then on. (Nor does one take
//! anything that gets no turn, because others have all processors. But then whoever looks here, who has the same rank, gets none either and comes late:
//! such a look says nothing about rest.)
//!
//! One that goes round looks like one that works on a slow PC, and nobody can tell them apart for certain. So such a pipeline is never put on the list, and as
//! long as others are done beside it, it costs nobody anything. But when none at all was done for [`NOTHING_DONE`], what is in hand is left to the game: it
//! counts as what cannot be made here, and in play the driver may take as long as it wants for it, behind the game's back: draws wait for it as for any
//! other, five seconds at the most, until it has been at it for half a minute; then none does. Once it is there it is kept.
//!
//! After Coroq (v1.6.0, `pipeline/offline/stuck.rs`, GPL-3.0-or-later, copyright (C) 2026 the Coroq contributors; NOTICE.md).
use std::time::{Duration, Instant};

use super::compiled::Name;

/// Windows' errors for something that did not end in its time (STATUS_IO_TIMEOUT), and for something given up (STATUS_CANCELLED): with the first a process
/// ends whose compiler waits, with the second one whose compiler works.
pub(super) const WAITS: u32 = 0xc000_00b5;
pub(super) const WORKS: u32 = 0xc000_0120;

/// So long this process, with all its threads, takes less than [`REST`] of the processor while a pipeline is being made: the driver waits for good.
const AT_REST: Duration = Duration::from_secs(5 * 60);
const REST: Duration = Duration::from_secs(1);
/// The longest a driver was ever seen to take over one pipeline here: a program of compute with 25 MB of code, for Vulkan, on the PC with the RTX 3090, with
/// other work beside it. (With Direct3D the longest took 37 s there, and 15 s in this step.)
const LONGEST_KNOWN: Duration = Duration::from_secs(924);
/// So long no pipeline at all is done, though the driver works: three times that, 46 minutes.
const NOTHING_DONE: Duration = Duration::from_secs(3 * LONGEST_KNOWN.as_secs());
const LOOK: Duration = Duration::from_secs(1);
/// A look counts for no more than this, and for no rest at all if it comes later: the PC slept in between, or others had the processors.
const COUNTS: Duration = Duration::from_millis(1_500);

/// What the process that compiles is at.
#[derive(Clone, Copy, Debug)]
pub(super) struct Now {
    /// What the driver has been at for longest, if it is at something.
    pub(super) longest: Option<Name>,
    /// So many pipelines are done.
    pub(super) made: usize,
}

/// See the module.
pub(super) struct Watch {
    /// [`AT_REST`] and [`NOTHING_DONE`], shorter in the tests' processes.
    limits: [Duration; 2],
    looked: Instant,
    /// The time looked at so far.
    awake: Duration,
    /// What the driver has been at for longest, and since when.
    at: Option<(Name, Duration)>,
    /// For how long this process has taken next to nothing of the processor though it had its turns, and what it had before.
    rested: (Duration, Duration),
    /// How many were made, and since when it is that many.
    made: (usize, Duration),
}

impl Watch {
    pub(super) fn new() -> Watch {
        #[cfg(test)]
        if let Some(limits) = tests::limits() {
            return Watch::with(limits);
        }
        Watch::with([AT_REST, NOTHING_DONE])
    }

    fn with(limits: [Duration; 2]) -> Watch {
        let none = Duration::ZERO;
        Watch { limits, looked: Instant::now(), awake: none, at: None, rested: (none, processor()), made: (0, none) }
    }

    /// Call it often. With which code this process is to end, and why, if there is nothing to wait for any more.
    pub(super) fn look(&mut self, now: impl FnOnce() -> Now) -> Option<(u32, String)> {
        let since = self.looked.elapsed();
        if since < LOOK {
            return None;
        }
        self.looked = Instant::now();
        self.step(since, processor(), now())
    }

    fn step(&mut self, since: Duration, processor: Duration, now: Now) -> Option<(u32, String)> {
        let [at_rest, nothing_done] = self.limits;
        self.awake += since.min(COUNTS);
        // (Of a short rest, as the tests have it, a part as large.)
        if processor.saturating_sub(self.rested.1) >= REST.min(at_rest / 60) {
            self.rested = (Duration::ZERO, processor);
        } else if since <= COUNTS {
            self.rested.0 += since;
        }
        if now.made != self.made.0 {
            self.made = (now.made, self.awake);
        }
        let Some(name) = now.longest else {
            self.at = None;
            return None;
        };
        let began = match self.at {
            Some((of, began)) if of == name => began,
            _ => {
                self.rested = (Duration::ZERO, processor);
                self.awake
            }
        };
        self.at = Some((name, began));
        // (Nothing was done since the driver has been at this one, nor since the last was done.)
        let (rested, stands) = (self.rested.0, (self.awake - began).min(self.awake - self.made.1));
        if rested >= at_rest {
            return Some((WAITS, format!("nothing has come of it for {} s, and it takes nothing of the processor", rested.as_secs())));
        }
        (stands >= nothing_done).then(|| (WORKS, format!("it works at it, and none at all was done for {} s", stands.as_secs())))
    }
}

/// What this process has had of the processor, all of its threads together.
pub(super) fn processor() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut began, mut ended, mut kernel, mut user) = Default::default();
    // SAFETY: a question about this process, with a place for each answer.
    let known = unsafe { GetProcessTimes(GetCurrentProcess(), &mut began, &mut ended, &mut kernel, &mut user) }.is_ok();
    let ticks = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    if known { Duration::from_nanos((ticks(kernel) + ticks(user)) * 100) } else { Duration::ZERO }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// For a process of the tests: the two limits in milliseconds, with a comma between them.
    pub(in crate::render) const LIMITS: &str = "LEONIDA_NATIVE_TEST_STUCK";

    pub(super) fn limits() -> Option<[Duration; 2]> {
        let limits: Vec<Duration> = std::env::var(LIMITS).ok()?.split(',').filter_map(|ms| Some(Duration::from_millis(ms.parse().ok()?))).collect();
        limits.try_into().ok()
    }

    const SECOND: Duration = Duration::from_secs(1);
    const MINUTE: u64 = 60;

    /// A step that is looked at once a second.
    struct Seen {
        watch: Watch,
        processor: Duration,
        seconds: u64,
    }

    impl Seen {
        fn new() -> Seen {
            let mut watch = Watch::with([AT_REST, NOTHING_DONE]);
            watch.rested.1 = Duration::ZERO;
            Seen { watch, processor: Duration::ZERO, seconds: 0 }
        }

        /// So many looks, `each` behind the last, with `busy` of the processor's time in between: after how many in all it was over, and with which code.
        fn goes(&mut self, looks: u64, each: Duration, busy: Duration, now: Now) -> Option<(u64, u32)> {
            (0..looks).find_map(|_| {
                self.seconds += 1;
                self.processor += busy;
                Some((self.seconds, self.watch.step(each, self.processor, now)?.0))
            })
        }
    }

    const ONE: Now = Now { longest: Some(1), made: 0 };

    #[test]
    fn a_driver_that_waits_for_good_is_found_after_five_minutes() {
        let mut seen = Seen::new();
        // At work with it, among others.
        assert_eq!(seen.goes(15 * MINUTE, SECOND, SECOND * 7, ONE), None);
        let (at, code) = seen.goes(400, SECOND, Duration::from_millis(1), ONE).expect("never found");
        assert!((1_195..=1_201).contains(&at) && code == WAITS, "{at}: {code:#x}");
        // As soon as anything is done meanwhile, by whichever thread, it begins anew.
        let mut seen = Seen::new();
        for _ in 0..8 {
            assert_eq!(seen.goes(290, SECOND, Duration::ZERO, ONE), None);
            assert_eq!(seen.goes(1, SECOND, SECOND * 2, ONE), None);
        }
    }

    /// A compiler that works is stopped only when none at all was done for as long as three times the longest ever seen.
    #[test]
    fn a_driver_that_works_is_waited_for_as_long_as_others_are_done() {
        assert_eq!(NOTHING_DONE, Duration::from_secs(46 * MINUTE + 12));
        let mut seen = Seen::new();
        for made in 0..20 {
            // (One more every 45 minutes, for 15 hours. The one that takes so long is the same all the time.)
            assert_eq!(seen.goes(45 * MINUTE, SECOND, SECOND, Now { made, ..ONE }), None, "{made}");
        }
        let (at, code) = seen.goes(60 * MINUTE, SECOND, SECOND, Now { made: 19, ..ONE }).expect("never found");
        assert_eq!((at - 19 * 45 * MINUTE, code), (NOTHING_DONE.as_secs() + 1, WORKS), "46 minutes behind the last one");
        // Nothing was in hand for hours, while the lists were read, or the driver bettered what it has: that is no time of the one it begins with then.
        let mut seen = Seen::new();
        assert_eq!(seen.goes(20_000, SECOND, Duration::ZERO, Now { longest: None, ..ONE }), None);
        assert_eq!(seen.goes(NOTHING_DONE.as_secs(), SECOND, SECOND, ONE), None);
        assert_eq!(seen.goes(2, SECOND, SECOND, ONE).map(|(_, code)| code), Some(WORKS));
        // The longest ever seen is made, on a PC twice as slow, too.
        assert_eq!(Seen::new().goes(2 * LONGEST_KNOWN.as_secs(), SECOND, SECOND, ONE), None);
    }

    /// Others have all processors, and this process gets a short turn every few seconds: that is no driver that waits.
    #[test]
    fn a_process_that_gets_no_turn_is_not_taken_for_one_that_waits() {
        let (at, code) = Seen::new().goes(10_000, SECOND * 4, Duration::from_millis(1), ONE).expect("never found");
        // (Its time is longer, too: of four seconds one and a half count.)
        assert_eq!((at, code), (NOTHING_DONE.as_secs() * 2 / 3 + 1, WORKS));
        // One late look now and then hides nobody.
        let mut seen = Seen::new();
        let found = (0..10).find_map(|_| {
            let late = seen.goes(1, SECOND * 4, Duration::ZERO, ONE);
            late.or_else(|| seen.goes(59, SECOND, Duration::ZERO, ONE))
        });
        assert!(matches!(found, Some((305..=306, WAITS))), "{found:?}");
    }

    #[test]
    fn a_pc_that_slept_did_not_work() {
        let mut seen = Seen::new();
        assert_eq!(seen.goes(1_000, SECOND * 3_600, Duration::ZERO, ONE), None);
        assert_eq!((seen.watch.awake, seen.watch.rested.0), (COUNTS * 1_000, Duration::ZERO));
    }

    #[test]
    fn what_this_process_has_of_the_processor_is_known() {
        let (before, began) = (processor(), Instant::now());
        // (Windows counts whole ticks, and beside others this process may get none for a while.)
        while processor() == before && began.elapsed() < Duration::from_secs(10) {
            std::hint::spin_loop();
        }
        assert!(processor() > before);
    }
}
