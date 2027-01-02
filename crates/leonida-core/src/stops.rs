//! Whoever stops threads of this process does it alone.
//!
//! Two threads that stop each other never go on again, and if one of them has stopped all the others, neither does the program. So everybody of ours who
//! stops a thread asks here first, whichever engine plays: who looks at a stack (for a report, or to see what a frame waits for), and what puts hooks into the
//! title's code while it runs, which stops every other thread for a moment.
//!
//! Somebody waits for the hooks and nobody for a look. So the hooks go first ([`alone_within`]): one that wants to be alone is the next, however many look
//! without a pause, and waits for a bound time only. For there are others who do not ask, a mod, a tool, Windows' own, and where one of those has stopped the
//! one who is alone, that one does not come back before they say so.
//!
//! (It is one for the process as long as one library of ours is in it: a second one would bring a lock of its own.)
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

struct Stops {
    /// (Had for a moment by who comes and goes, never while somebody is stopped by the one who has it.)
    who: Mutex<Who>,
    changes: Condvar,
}

struct Who {
    alone: bool,
    /// How many wait who go first.
    first: u32,
}

static STOPS: Stops = Stops::new();

/// From before the first stop until all go on again, and no longer: whoever has it has stopped somebody, so he allocates nothing, logs nothing and takes no
/// lock.
pub struct Alone<'a>(&'a Stops);

/// Waits for as long as it takes: for who looks at a stack.
pub fn alone() -> Alone<'static> {
    STOPS.alone()
}

/// Goes before all who look, and waits for so long at the most. `None`: somebody had it all the time. (A look has it for some tens of microseconds, and what
/// puts hooks in for as long as it takes to stop everybody once. Whoever has it for much longer does not run: a PC full of work gives him no processor for a
/// second or two, or somebody has stopped him.)
pub fn alone_within(most: Duration) -> Option<Alone<'static>> {
    STOPS.alone_within(most)
}

impl Stops {
    const fn new() -> Stops {
        Stops { who: Mutex::new(Who { alone: false, first: 0 }), changes: Condvar::new() }
    }

    fn who(&self) -> MutexGuard<'_, Who> {
        self.who.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn alone(&self) -> Alone<'_> {
        let mut who = self.changes.wait_while(self.who(), |who| who.alone || who.first != 0).unwrap_or_else(|e| e.into_inner());
        who.alone = true;
        Alone(self)
    }

    fn alone_within(&self, most: Duration) -> Option<Alone<'_>> {
        let mut who = self.who();
        who.first += 1;
        let (mut who, _) = self.changes.wait_timeout_while(who, most, |who| who.alone).unwrap_or_else(|e| e.into_inner());
        who.first -= 1;
        // (Whoever still has it wakes all who wait when he lets go of it.)
        if who.alone {
            return None;
        }
        who.alone = true;
        Some(Alone(self))
    }
}

impl Drop for Alone<'_> {
    fn drop(&mut self) {
        self.0.who().alone = false;
        self.0.changes.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(600);

    #[test]
    fn it_is_waited_for_and_no_longer_than_was_said() {
        let stops = Stops::new();
        let had = stops.alone();
        std::thread::scope(|scope| {
            let began = Instant::now();
            assert!(stops.alone_within(Duration::from_millis(50)).is_none() && began.elapsed() >= Duration::from_millis(50));
            let looks = scope.spawn(|| drop(stops.alone()));
            let wants = scope.spawn(|| stops.alone_within(LONG).is_some());
            std::thread::sleep(Duration::from_millis(50));
            assert!(!looks.is_finished() && !wants.is_finished(), "somebody has it");
            drop(had);
            assert!(wants.join().unwrap());
            looks.join().unwrap();
        });
        // Nobody has it: it is had at once, even by who has no time at all. Then that one has it, and no other.
        let has = stops.alone_within(Duration::ZERO);
        assert!(has.is_some() && stops.alone_within(Duration::ZERO).is_none());
    }

    /// One who waited in vain is before nobody any more.
    #[test]
    fn who_gave_up_holds_no_look_up() {
        let stops = Stops::new();
        let had = stops.alone();
        assert!(stops.alone_within(Duration::from_millis(20)).is_none());
        assert_eq!(stops.who().first, 0);
        drop(had);
        drop(stops.alone());
    }

    /// Many that look without a pause would be at it again before who waits has woken up. So nobody begins to look while one waits who goes first.
    #[test]
    fn nobody_looks_before_one_who_goes_first() {
        let stops = Stops::new();
        // (One who waits and has not woken up yet.)
        stops.who().first = 1;
        let asks = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let looks = scope.spawn(|| {
                asks.store(true, SeqCst);
                drop(stops.alone());
            });
            while !asks.load(SeqCst) {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(200));
            let waits = !looks.is_finished();
            let has = stops.alone_within(Duration::ZERO).is_some();
            stops.who().first = 0;
            stops.changes.notify_all();
            looks.join().unwrap();
            assert!(waits && has, "it waits: {waits}; who goes first has it: {has}");
        });
    }

    #[test]
    fn one_that_fell_with_it_holds_nobody_up() {
        let stops = Stops::new();
        let falls = || {
            let _alone = stops.alone();
            panic!("this is a test");
        };
        assert!(std::thread::scope(|scope| scope.spawn(falls).join()).is_err() && stops.alone_within(Duration::ZERO).is_some());
    }

    #[test]
    fn everybody_asks_the_same() {
        let other = || std::thread::spawn(|| alone_within(Duration::ZERO).is_some()).join().unwrap();
        let had = alone();
        assert!(!other());
        drop(had);
        assert!(other());
    }
}
