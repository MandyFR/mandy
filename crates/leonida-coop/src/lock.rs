//! The session's lock. Written for Leonida.
//!
//! The title's thread, the one that draws the names and F1's take it for some millionths of a second each. The engine
//! never waits for it on the title's thread: it asks once, and goes on without when another has it. What was to be
//! written was then not: a vehicle just made for a player was not noted, and was made again beside the first; a hit was
//! not sent; and an update that did not get it saw a session with nobody in it. Now who asks waits until the other is
//! done, for [`PATIENCE`] at the most - but not for itself: a call from a part that has the lock already is told no at
//! once, as before.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{LockResult, Mutex, MutexGuard, PoisonError, TryLockError, TryLockResult};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_millis(1);

/// A number of this thread, never 0: where its own byte is.
fn me() -> usize {
    thread_local!(static HERE: Cell<u8> = const { Cell::new(0) });
    HERE.with(|here| std::ptr::from_ref(here) as usize)
}

pub(crate) struct Lock<T> {
    inside: Mutex<T>,
    /// Who has it (0: nobody).
    held_by: AtomicUsize,
    /// How often it was waited for, and in vain.
    waited: AtomicU32,
    in_vain: AtomicU32,
}

pub(crate) struct Held<'a, T> {
    guard: MutexGuard<'a, T>,
    held_by: &'a AtomicUsize,
}

impl<T> Lock<T> {
    pub(crate) const fn new(inside: T) -> Self {
        Self {
            inside: Mutex::new(inside),
            held_by: AtomicUsize::new(0),
            waited: AtomicU32::new(0),
            in_vain: AtomicU32::new(0),
        }
    }

    fn held<'a>(&'a self, guard: MutexGuard<'a, T>) -> Held<'a, T> {
        self.held_by.store(me(), Ordering::Relaxed);
        Held {
            guard,
            held_by: &self.held_by,
        }
    }

    pub(crate) fn lock(&self) -> LockResult<Held<'_, T>> {
        match self.inside.lock() {
            Ok(guard) => Ok(self.held(guard)),
            Err(e) => Err(PoisonError::new(self.held(e.into_inner()))),
        }
    }

    pub(crate) fn try_lock(&self) -> TryLockResult<Held<'_, T>> {
        let mut began = None;
        loop {
            match self.inside.try_lock() {
                Ok(guard) => return Ok(self.held(guard)),
                Err(TryLockError::Poisoned(e)) => {
                    let guard = self.held(e.into_inner());
                    return Err(TryLockError::Poisoned(PoisonError::new(guard)));
                }
                Err(TryLockError::WouldBlock) => {}
            }
            // (Only this thread can have written its own number there.)
            if self.held_by.load(Ordering::Relaxed) == me() {
                return Err(TryLockError::WouldBlock);
            }
            let began = began.get_or_insert_with(|| {
                self.waited.fetch_add(1, Ordering::Relaxed);
                Instant::now()
            });
            if began.elapsed() >= PATIENCE {
                self.in_vain.fetch_add(1, Ordering::Relaxed);
                return Err(TryLockError::WouldBlock);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static COUNT: Lock<u32> = Lock::new(0);

    #[test]
    fn who_asks_while_another_has_it_gets_it_after() {
        std::thread::scope(|on| {
            for _ in 0..4 {
                on.spawn(|| {
                    for _ in 0..5_000 {
                        *COUNT.try_lock().expect("held for a moment only") += 1;
                    }
                });
            }
        });
        assert_eq!(*COUNT.lock().unwrap(), 20_000);
    }

    #[test]
    fn nobody_waits_for_themselves_nor_for_long() {
        static LOCK: Lock<u32> = Lock::new(7);
        let held = LOCK.lock().unwrap();
        let began = Instant::now();
        for _ in 0..1_000 {
            assert!(LOCK.try_lock().is_err());
        }
        assert!(
            began.elapsed() < Duration::from_millis(100),
            "a thousand times no, at once"
        );
        assert_eq!(LOCK.take_waits(), (0, 0));
        std::thread::scope(|on| {
            on.spawn(|| assert!(LOCK.try_lock().is_err()));
        });
        assert_eq!(LOCK.take_waits(), (1, 1));
        drop(held);
        assert_eq!(*LOCK.try_lock().unwrap(), 7);
    }
}
