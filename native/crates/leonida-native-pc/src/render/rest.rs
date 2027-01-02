//! A rest for the threads that make pipelines, while code is loaded that stops every other thread of the process.
//!
//! Libraries that change the game's code (VIrage for the benchmark page, many mods) stop all other threads, change it, and let them go on. Under Wine many a call of Windows'
//! takes memory from the C library below, which has one lock for a kind of it. A thread that was stopped while it had that lock keeps it, and whoever stopped it waits for
//! it for ever with its next such call. At the start only those that make pipelines are at work: in the driver, which takes memory and gives it back all the time. On a Mac
//! the game stood still at its start that way, now and then, with VIrage.
//!
//! So nothing is begun there while such code is loaded, and what was begun is done first. Nobody waits for a pipeline then: nothing of the game has run.
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Nobody is waited for longer: with a driver that takes that long for one it is as it was before.
const MOST: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });

struct State {
    /// So many want a rest.
    wanted: usize,
    at_work: usize,
}

static STATE: Mutex<State> = Mutex::new(State { wanted: 0, at_work: 0 });
static CHANGED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A piece of work, until it is dropped.
pub(super) struct Work(());

/// A thread begins a piece of work, once nobody wants a rest.
pub(super) fn work() -> Work {
    let mut s = CHANGED.wait_while(state(), |s| s.wanted != 0).unwrap_or_else(PoisonError::into_inner);
    s.at_work += 1;
    Work(())
}

impl Drop for Work {
    fn drop(&mut self) {
        let mut s = state();
        s.at_work -= 1;
        if s.wanted != 0 && s.at_work == 0 {
            CHANGED.notify_all();
        }
    }
}

/// Nobody begins anything until it is dropped.
pub(crate) struct Rest(());

/// All rest, and what was begun is done (or [`MOST`] is over). Only under Wine: Windows' own calls take no memory from a library that may be stopped.
/// (`LEONIDA_NATIVE_REST_FOR_MODS=0`: nobody does.)
pub(crate) fn all_rest() -> Option<Rest> {
    (crate::panels::on_wine() && super::stays_on("LEONIDA_NATIVE_REST_FOR_MODS")).then(rests)
}

fn rests() -> Rest {
    let began = Instant::now();
    let mut s = state();
    s.wanted += 1;
    let (s, late) = CHANGED.wait_timeout_while(s, MOST, |s| s.at_work != 0).unwrap_or_else(PoisonError::into_inner);
    let left = s.at_work;
    drop(s);
    if late.timed_out() {
        tracing::warn!("PC renderer: {left} threads still make pipelines after {} s: what stops them now may stand still", MOST.as_secs());
    } else {
        tracing::info!("PC renderer: nobody makes pipelines while code is loaded that stops all threads; waited {} ms for what was begun", began.elapsed().as_millis());
    }
    Rest(())
}

impl Drop for Rest {
    fn drop(&mut self) {
        state().wanted -= 1;
        CHANGED.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use super::*;

    /// (One test for all: there is one state in the process, and other tests make pipelines meanwhile.)
    #[test]
    fn what_was_begun_is_done_first_and_nothing_is_begun_until_all_rests_are_over() {
        let (begun, done) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (b, d) = (begun.clone(), done.clone());
        let first = std::thread::spawn(move || {
            let _work = work();
            b.fetch_add(1, SeqCst);
            std::thread::sleep(Duration::from_millis(60));
            d.fetch_add(1, SeqCst);
        });
        while begun.load(SeqCst) == 0 {
            std::thread::yield_now();
        }
        let (rest, another) = (rests(), rests());
        assert_eq!(done.load(SeqCst), 1, "what was begun is not done");
        first.join().unwrap();
        let b = begun.clone();
        let next = std::thread::spawn(move || {
            let _work = work();
            b.fetch_add(1, SeqCst);
        });
        std::thread::sleep(Duration::from_millis(30));
        drop(rest);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(begun.load(SeqCst), 1, "begun while somebody wants a rest");
        drop(another);
        next.join().unwrap();
        assert_eq!(begun.load(SeqCst), 2);
        // One that takes too long is not waited for for ever.
        let (long, began) = (work(), Instant::now());
        drop(rests());
        assert!((MOST..3 * MOST).contains(&began.elapsed()));
        drop(long);
    }
}
