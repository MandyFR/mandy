//! The session's lock. Written for Leonida.
//!
//! The title's thread, the one that draws the names and F1's take it for some millionths of a second each. The engine
//! never waits for it on the title's thread: it asks once, and goes on without when another has it. What was to be
//! written was then not: a vehicle just made for a player was not noted, and was made again beside the first; a hit was
//! not sent; and an update that did not get it saw a session with nobody in it. Now who asks waits until the other is
//! done, for [`PATIENCE`] at the most - but not for itself: a call from a part that has the lock already is told no at
//! once, as before.
//!
//! The millionths of a second are those of a thread that runs. In a moment with more to do than the processor has cores
//! for, the system sets the one that has the lock aside for some milliseconds: with one millisecond of patience, 5 of the
//! 20 who had to wait in 45 minutes of games for two went on without, all of them within ten seconds of frames of more
//! than 100 ms.
//!
//! A thread of ours that nobody waits for has all the time there is ([`this_thread_can_wait`]): it is not told no because
//! the session's step takes longer, and it lets who waits go first. The one that tells the host's street takes the lock for
//! each packet, a few hundred times in a row with many guests, and who only asks now and then would seldom find it free.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{LockResult, Mutex, MutexGuard, PoisonError, TryLockError, TryLockResult};
use std::time::{Duration, Instant};

/// Who was set aside with the lock has run again by then. (On two cores with eight busy programs besides, 64 of 101 who waited
/// did so in vain with one millisecond of it, 8 of 60 with ten, none of 247 with 20 or more; the longest took 21 ms.)
const PATIENCE: Duration = Duration::from_millis(30);
/// So long the one that waits keeps its core; then it sleeps between two looks, and the other may be given it.
const AWAKE: Duration = Duration::from_micros(200);
const NAP: Duration = Duration::from_micros(200);
/// Of a thread that can wait; longer than this something is wrong.
const LONG_PATIENCE: Duration = Duration::from_millis(500);

thread_local!(static CAN_WAIT: Cell<bool> = const { Cell::new(false) });

/// This thread is one of ours that does nothing else, and may wait for the session as long as it takes.
pub(crate) fn this_thread_can_wait() {
    CAN_WAIT.set(true);
}

// (A plain number too, with nothing to do at the end of a thread.)
thread_local!(static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) });

/// How long this thread waited for the session since it last asked this (`leonida_costs.rs`).
pub(crate) fn this_thread_waited() -> Duration {
    WAITED.take()
}

/// A number of this thread, never 0: where its own byte is.
fn me() -> usize {
    thread_local!(static HERE: Cell<u8> = const { Cell::new(0) });
    HERE.with(|here| std::ptr::from_ref(here) as usize)
}

/// A number with a line of the processor's memory to itself: who counts here does not slow down who asks for the lock.
#[repr(align(64))]
struct Apart(AtomicU32);

pub(crate) struct Lock<T> {
    inside: Mutex<T>,
    /// Who has it (0: nobody).
    held_by: AtomicUsize,
    /// How often it was let go of: the one that has it does for the time after these.
    let_go: AtomicU32,
    /// The time somebody was out of patience with (0: none). Nobody waits long for the rest of it, only [`AWAKE`]: an update
    /// asks for the lock many times, and one long wait is all a frame can lose to whoever keeps it.
    given_up: AtomicU32,
    /// How many wait for it now, of those that cannot for long.
    wanted: Apart,
    /// How often it was waited for, and in vain.
    waited: AtomicU32,
    in_vain: AtomicU32,
}

pub(crate) struct Held<'a, T> {
    guard: MutexGuard<'a, T>,
    held_by: &'a AtomicUsize,
    let_go: &'a AtomicU32,
}

impl<T> Lock<T> {
    pub(crate) const fn new(inside: T) -> Self {
        Self {
            inside: Mutex::new(inside),
            held_by: AtomicUsize::new(0),
            let_go: AtomicU32::new(0),
            given_up: AtomicU32::new(0),
            wanted: Apart(AtomicU32::new(0)),
            waited: AtomicU32::new(0),
            in_vain: AtomicU32::new(0),
        }
    }

    fn held<'a>(&'a self, guard: MutexGuard<'a, T>) -> Held<'a, T> {
        self.held_by.store(me(), Ordering::Relaxed);
        Held {
            guard,
            held_by: &self.held_by,
            let_go: &self.let_go,
        }
    }

    /// The time it is had for the one that has it now, or for the next one to.
    fn time(&self) -> u32 {
        self.let_go.load(Ordering::Acquire).wrapping_add(1)
    }

    pub(crate) fn lock(&self) -> LockResult<Held<'_, T>> {
        let got = match self.inside.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::Poisoned(e)) => Err(e),
            Err(TryLockError::WouldBlock) => {
                let since = Instant::now();
                let got = self.inside.lock();
                WAITED.set(WAITED.get() + since.elapsed());
                got
            }
        };
        match got {
            Ok(guard) => Ok(self.held(guard)),
            Err(e) => Err(PoisonError::new(self.held(e.into_inner()))),
        }
    }

    pub(crate) fn try_lock(&self) -> TryLockResult<Held<'_, T>> {
        if CAN_WAIT.get() {
            return self.after_the_others(PATIENCE, LONG_PATIENCE);
        }
        self.before_the_others(PATIENCE)
    }

    /// For a thread that cannot wait for longer than `patience`.
    fn before_the_others(&self, patience: Duration) -> TryLockResult<Held<'_, T>> {
        let got = self.within(patience, true);
        if got.1 {
            self.wanted.0.fetch_sub(1, Ordering::Relaxed);
        }
        got.0
    }

    /// For a thread that can wait: whoever waits already has it first, if that is within `theirs`.
    fn after_the_others(&self, theirs: Duration, patience: Duration) -> TryLockResult<Held<'_, T>> {
        let began = Instant::now();
        while self.wanted.0.load(Ordering::Relaxed) != 0 && began.elapsed() < theirs {
            std::thread::yield_now();
        }
        self.within(patience, false).0
    }

    /// The lock, once whoever has it is done, if that is within `patience`; and whether it was waited for. One in a `hurry`
    /// is counted among those that want it, and hardly waits where another of them was out of patience.
    fn within(&self, patience: Duration, hurry: bool) -> (TryLockResult<Held<'_, T>>, bool) {
        let mut began = None;
        let got = self.within_since(patience, hurry, &mut began);
        if let Some(since) = began {
            WAITED.set(WAITED.get() + since.elapsed());
        }
        got
    }

    /// The same; `began` is when it began to wait, if it did.
    fn within_since(&self, patience: Duration, hurry: bool, began: &mut Option<Instant>) -> (TryLockResult<Held<'_, T>>, bool) {
        loop {
            // (Before the look: were it let go of in between, this is a time that is over.)
            let time = self.time();
            match self.inside.try_lock() {
                Ok(guard) => return (Ok(self.held(guard)), began.is_some()),
                Err(TryLockError::Poisoned(e)) => {
                    let guard = self.held(e.into_inner());
                    return (Err(TryLockError::Poisoned(PoisonError::new(guard))), began.is_some());
                }
                Err(TryLockError::WouldBlock) => {}
            }
            // (Only this thread can have written its own number there.)
            if self.held_by.load(Ordering::Relaxed) == me() {
                return (Err(TryLockError::WouldBlock), began.is_some());
            }
            let since = began.get_or_insert_with(|| {
                self.waited.fetch_add(1, Ordering::Relaxed);
                if hurry {
                    self.wanted.0.fetch_add(1, Ordering::Relaxed);
                }
                Instant::now()
            });
            let waited = since.elapsed();
            if waited >= patience {
                self.given_up.store(time, Ordering::Relaxed);
            }
            let hopeless = hurry && waited >= AWAKE && self.given_up.load(Ordering::Relaxed) == self.time();
            if waited >= patience || hopeless {
                self.in_vain.fetch_add(1, Ordering::Relaxed);
                return (Err(TryLockError::WouldBlock), true);
            }
            if waited >= AWAKE {
                std::thread::sleep(NAP);
                continue;
            }
            for _ in 0..32 {
                std::hint::spin_loop();
            }
            std::thread::yield_now();
        }
    }

    pub(crate) fn clear_poison(&self) {
        self.inside.clear_poison();
    }

    /// How often it was waited for, and in vain, since the last time this was asked.
    pub(crate) fn take_waits(&self) -> (u32, u32) {
        (
            self.waited.swap(0, Ordering::Relaxed),
            self.in_vain.swap(0, Ordering::Relaxed),
        )
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        // (Before the guard lets go of it.)
        self.held_by.store(0, Ordering::Relaxed);
        self.let_go.fetch_add(1, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patience of who must get it: the system may set the thread that has it aside for as long as it likes.
    const ANY: Duration = Duration::from_secs(600);

    /// Until somebody has begun to wait for `lock`.
    fn somebody_waits(lock: &Lock<u32>) {
        while lock.waited.load(Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
    }

    /// How long a thread waited is told to that thread, once.
    #[test]
    fn a_wait_is_counted_for_who_waited() {
        static LOCK: Lock<u32> = Lock::new(0);
        let held = LOCK.lock().unwrap();
        this_thread_waited();
        std::thread::scope(|on| {
            let waits = on.spawn(|| {
                drop(LOCK.before_the_others(ANY));
                let first = this_thread_waited();
                drop(LOCK.lock());
                (first, this_thread_waited())
            });
            somebody_waits(&LOCK);
            std::thread::sleep(Duration::from_millis(20));
            drop(held);
            let (first, then) = waits.join().unwrap();
            assert!(first >= Duration::from_millis(15), "{first:?}");
            assert_eq!(then, Duration::ZERO, "nobody had it any more");
        });
        assert_eq!(this_thread_waited(), Duration::ZERO, "the one that had it waited for nobody");
    }

    #[test]
    fn who_asks_while_another_has_it_gets_it_after() {
        static COUNT: Lock<u32> = Lock::new(0);
        static LOCK: Lock<u32> = Lock::new(7);
        std::thread::scope(|on| {
            for _ in 0..4 {
                on.spawn(|| {
                    for _ in 0..5_000 {
                        *COUNT.before_the_others(ANY).expect("let go of by the others") += 1;
                    }
                });
            }
        });
        assert_eq!(*COUNT.lock().unwrap(), 20_000);
        assert_eq!(COUNT.take_waits().1, 0);
        // One that is known to have found it taken.
        let held = LOCK.lock().unwrap();
        std::thread::scope(|on| {
            on.spawn(|| *LOCK.before_the_others(ANY).expect("let go of below") += 1);
            somebody_waits(&LOCK);
            drop(held);
        });
        assert_eq!(*LOCK.lock().unwrap(), 8);
        assert_eq!(LOCK.take_waits(), (1, 0));
    }

    /// A thread of ours lets go of the lock and takes it again at once, which another waits for: that one has it first.
    #[test]
    fn who_can_wait_lets_the_others_go_first() {
        static LOCK: Lock<u32> = Lock::new(0);
        const TIMES: u32 = 200;
        let first = std::thread::scope(|on| {
            let ours = on.spawn(|| {
                let mut first = 0;
                let mut held = LOCK.after_the_others(ANY, ANY).expect("it can wait");
                for _ in 0..TIMES {
                    while LOCK.wanted.0.load(Ordering::Relaxed) == 0 {
                        std::thread::yield_now();
                    }
                    let was = *held;
                    drop(held);
                    held = LOCK.after_the_others(ANY, ANY).expect("it can wait");
                    first += u32::from(*held != was);
                }
                *held = u32::MAX;
                first
            });
            loop {
                let mut held = LOCK.before_the_others(ANY).expect("let go of by ours");
                if *held == u32::MAX {
                    break;
                }
                *held += 1;
            }
            ours.join().unwrap()
        });
        assert_eq!(first, TIMES);
    }

    /// Nor is it told no when the others are, who had the patience they have.
    #[test]
    fn who_can_wait_does_so_for_longer_than_the_others() {
        static LOCK: Lock<u32> = Lock::new(0);
        let held = LOCK.lock().unwrap();
        std::thread::scope(|on| {
            let ours = on.spawn(|| LOCK.after_the_others(PATIENCE, ANY).is_ok());
            somebody_waits(&LOCK);
            assert!(on.spawn(|| LOCK.try_lock().is_err()).join().unwrap());
            drop(held);
            assert!(ours.join().unwrap());
        });
        // It is told no in the end.
        let held = LOCK.lock().unwrap();
        let ours = std::thread::spawn(|| {
            this_thread_can_wait();
            let began = Instant::now();
            LOCK.try_lock().is_err() && began.elapsed() >= LONG_PATIENCE
        });
        assert!(ours.join().unwrap());
        drop(held);
    }

    #[test]
    fn nobody_waits_for_themselves_nor_for_long() {
        static LOCK: Lock<u32> = Lock::new(7);
        let held = LOCK.lock().unwrap();
        for _ in 0..1_000 {
            assert!(LOCK.try_lock().is_err());
        }
        assert_eq!(LOCK.take_waits(), (0, 0), "a thousand times no, at once");
        std::thread::scope(|on| {
            on.spawn(|| assert!(LOCK.try_lock().is_err()));
        });
        assert_eq!(LOCK.take_waits(), (1, 1));
        drop(held);
        assert_eq!(*LOCK.try_lock().unwrap(), 7);
    }

    /// Whoever has it for longer than anybody waits costs the others one wait, however often they ask; the next to have it
    /// is waited for again.
    #[test]
    fn one_time_is_waited_for_in_vain_once() {
        static LOCK: Lock<u32> = Lock::new(7);
        let held = LOCK.lock().unwrap();
        std::thread::scope(|on| {
            on.spawn(|| {
                assert!(LOCK.try_lock().is_err());
                for _ in 0..1_000 {
                    assert!(LOCK.before_the_others(ANY).is_err(), "somebody was out of patience already");
                }
            });
        });
        assert_eq!(LOCK.take_waits(), (1_001, 1_001));
        drop(held);
        let held = LOCK.lock().unwrap();
        std::thread::scope(|on| {
            on.spawn(|| *LOCK.before_the_others(ANY).expect("another time") += 1);
            somebody_waits(&LOCK);
            drop(held);
        });
        assert_eq!(*LOCK.lock().unwrap(), 8);
        assert_eq!(LOCK.take_waits(), (1, 0));
    }
}
