//! `LEONIDA_ASYNC_PRELUDES`: a submission's preludes are recorded on a thread kept for it, beside the
//! submitting thread's refreshes, instead of in its loop over the lists.
//!
//! Ported from Darner PR #322 / `DARNER_ASYNC_PRELUDES` (https://git.gtahub.st/TrustNo1/Darner, merge
//! `f93268c`, author trustno1-coder; the thread's priority from PR #322 itself, author iridiumlotus),
//! GPL-3.0-or-later.
//!
//! What stays on the submitting thread: everything that reads or changes a list's state (its twins' sides,
//! its textures' states: [`super::HostList::prepare_prelude`]), in the order of the runs, as before. What
//! moves: the recording of the command allocator and list ([`super::HostList::record_prelude`]), which
//! touches only the list's own prelude objects and the textures the plan holds.
//!
//! Order. The jobs are recorded one after another, in the order of the runs, by the one worker: a list the
//! submission names twice has its prelude recorded twice in that order, as when the loop did it. The slot
//! of each prelude in the submission's array of lists is kept empty and filled by [`Ticket::join`]; the
//! submitting thread joins before it reads, copies or reorders that array, and before it hands it to the
//! sender, so the card sees the lists in the order of the runs, each prelude ahead of the list it precedes.
//! A ticket not joined joins when it is dropped (an early return, an unwind).

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::Result as ThreadResult;
use std::time::{Duration, Instant};

/// Preludes recorded beside the submitting thread, submissions that did so, microseconds the worker spent
/// recording, joins that found the worker still at it, microseconds the submitting thread waited.
pub(super) static STATS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const PRELUDES: usize = 0;
const SUBMISSIONS: usize = 1;
const RECORDED_US: usize = 2;
const WAITS: usize = 3;
const WAITED_US: usize = 4;

struct State<J, R> {
    pending: Option<Vec<J>>,
    done: Option<(ThreadResult<Vec<R>>, Duration)>,
    closed: bool,
}

struct Shared<J, R> {
    state: Mutex<State<J, R>>,
    wake: Condvar,
    finished: Condvar,
}

/// One thread, kept, that records the jobs it is given in order, one batch at a time.
pub(super) struct Worker<J, R> {
    shared: Arc<Shared<J, R>>,
}

/// What a joined ticket gives back.
pub(super) struct Joined<R> {
    pub(super) results: Vec<R>,
    /// How long the worker recorded.
    pub(super) recorded: Duration,
    /// How long the joining thread waited (zero if the worker was done).
    pub(super) waited: Duration,
}

/// A batch given to the worker and not taken back yet.
pub(super) struct Ticket<J, R> {
    shared: Arc<Shared<J, R>>,
    joined: bool,
}

impl<J: Send + 'static, R: Send + 'static> Worker<J, R> {
    /// `make` runs on the new thread and gives the function that records a batch (it can set the thread's
    /// priority first and keep it up to date between batches).
    pub(super) fn spawn<F>(name: &str, make: impl FnOnce() -> F + Send + 'static) -> Self
    where
        F: FnMut(Vec<J>) -> Vec<R> + 'static,
    {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { pending: None, done: None, closed: false }),
            wake: Condvar::new(),
            finished: Condvar::new(),
        });
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut record = make();
                let mut state = theirs.state.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    while state.pending.is_none() {
                        if state.closed {
                            return;
                        }
                        state = theirs.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                    }
                    let jobs = state.pending.take().unwrap_or_default();
                    drop(state);
                    let began = Instant::now();
                    // (A failure inside is `fail`, which aborts or reports; a panic is given to the joiner
                    // rather than left to wait for a thread that is gone.)
                    let result = catch_unwind(AssertUnwindSafe(|| record(jobs)));
                    state = theirs.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.done = Some((result, began.elapsed()));
                    theirs.finished.notify_all();
                }
            })
            .expect("spawn the prelude thread");
        Self { shared }
    }

    /// Gives `jobs` to the worker. The previous ticket must have been joined (they are, in turn, by the
    /// submission lock; one that was not is waited for here).
    pub(super) fn start(&self, jobs: Vec<J>) -> Ticket<J, R> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.pending.is_some() || state.done.is_some() {
            state = self.shared.finished.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.pending = Some(jobs);
        self.shared.wake.notify_one();
        Ticket { shared: self.shared.clone(), joined: false }
    }
}

impl<J, R> Drop for Worker<J, R> {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        self.shared.wake.notify_one();
    }
}

impl<J, R> Ticket<J, R> {
    fn wait(&mut self) -> (ThreadResult<Vec<R>>, Duration, Duration) {
        let asked = Instant::now();
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut waited = Duration::ZERO;
        if state.done.is_none() {
            while state.done.is_none() {
                state = self.shared.finished.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            waited = asked.elapsed();
        }
        let (result, recorded) = state.done.take().expect("done was just seen");
        self.joined = true;
        // (A `start` may be waiting for the slot.)
        self.shared.finished.notify_all();
        (result, recorded, waited)
    }

    /// Waits for the batch and gives back what was recorded, in the order of the jobs.
    pub(super) fn join(mut self) -> Joined<R> {
        let (result, recorded, waited) = self.wait();
        match result {
            Ok(results) => Joined { results, recorded, waited },
            Err(panic) => resume_unwind(panic),
        }
    }
}

impl<J, R> Drop for Ticket<J, R> {
    fn drop(&mut self) {
        if !self.joined {
            // (Unwinding or returning early: the jobs borrow what the submission holds, so they end first.)
            let _ = self.wait();
        }
    }
}

/// Notes a joined batch of `count` preludes in the counters.
pub(super) fn note(count: usize, recorded: Duration, waited: Duration) {
    STATS[PRELUDES].fetch_add(count as u64, Ordering::Relaxed);
    STATS[SUBMISSIONS].fetch_add(1, Ordering::Relaxed);
    STATS[RECORDED_US].fetch_add(recorded.as_micros() as u64, Ordering::Relaxed);
    if !waited.is_zero() {
        STATS[WAITS].fetch_add(1, Ordering::Relaxed);
        STATS[WAITED_US].fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
    }
}

/// For the frame-rate line: what the worker did since the last one, if it did anything. "Gained" is the
/// time the worker recorded that the submitting thread did not wait for.
pub(super) fn line(frames: f64) {
    let s: Vec<u64> = STATS.iter().map(|s| s.swap(0, Ordering::Relaxed)).collect();
    if s[SUBMISSIONS] == 0 {
        return;
    }
    let gained = s[RECORDED_US].saturating_sub(s[WAITED_US]);
    tracing::info!(
        "async preludes (LEONIDA_ASYNC_PRELUDES=1) per frame: {:.2} preludes recorded beside the submitting thread in {:.2} submissions, \
         {:.2} ms recorded there, {:.2} ms gained from the submitting thread, {:.2} joins that waited for the worker for {:.2} ms",
        s[PRELUDES] as f64 / frames,
        s[SUBMISSIONS] as f64 / frames,
        s[RECORDED_US] as f64 / 1000.0 / frames,
        gained as f64 / 1000.0 / frames,
        s[WAITS] as f64 / frames,
        s[WAITED_US] as f64 / 1000.0 / frames
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn worker(log: Arc<Mutex<Vec<u32>>>) -> Worker<u32, u32> {
        Worker::spawn("test-prelude", move || {
            move |jobs: Vec<u32>| {
                jobs.into_iter()
                    .map(|job| {
                        log.lock().unwrap().push(job);
                        job * 10
                    })
                    .collect()
            }
        })
    }

    #[test]
    fn the_jobs_are_recorded_in_order_and_come_back_in_order() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let w = worker(log.clone());
        let joined = w.start(vec![3, 1, 2, 1]).join();
        assert_eq!(joined.results, [30, 10, 20, 10]);
        assert_eq!(*log.lock().unwrap(), [3, 1, 2, 1]);
    }

    #[test]
    fn a_slot_is_filled_where_the_prelude_goes_ahead_of_its_list() {
        // The submission's array: a hole before each list that has a prelude, filled at the join.
        let w = worker(Arc::default());
        let mut lists: Vec<Option<u32>> = vec![None, Some(1), Some(2), None, Some(3)];
        let slots = [0usize, 3];
        let ticket = w.start(vec![7, 8]);
        // (The submitting thread goes on to its own work here.)
        let joined = ticket.join();
        for (slot, made) in slots.iter().zip(joined.results) {
            lists[*slot] = Some(made);
        }
        assert_eq!(lists, [Some(70), Some(1), Some(2), Some(80), Some(3)]);
    }

    #[test]
    fn a_batch_is_ready_when_joined_even_if_the_worker_was_slow() {
        let w: Worker<u32, u32> = Worker::spawn("test-prelude-slow", || {
            |jobs: Vec<u32>| {
                std::thread::sleep(Duration::from_millis(60));
                jobs
            }
        });
        let joined = w.start(vec![1, 2]).join();
        assert_eq!(joined.results, [1, 2]);
        assert!(joined.waited >= Duration::from_millis(30), "the join waited for it: {:?}", joined.waited);
        assert!(joined.recorded >= Duration::from_millis(50));
    }

    #[test]
    fn a_batch_that_is_done_costs_the_joiner_no_wait() {
        let w = worker(Arc::default());
        let ticket = w.start(vec![1]);
        std::thread::sleep(Duration::from_millis(100));
        let joined = ticket.join();
        assert_eq!(joined.waited, Duration::ZERO);
    }

    #[test]
    fn a_ticket_dropped_unjoined_waits_and_the_next_batch_follows_it() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let w = worker(log.clone());
        drop(w.start(vec![1, 2]));
        // The dropped batch has been recorded, whole, before the next one is given.
        assert_eq!(*log.lock().unwrap(), [1, 2]);
        let joined = w.start(vec![3]).join();
        assert_eq!(joined.results, [30]);
        assert_eq!(*log.lock().unwrap(), [1, 2, 3]);
    }

    #[test]
    fn a_second_start_waits_for_the_first_batch_to_be_taken() {
        let w = Arc::new(worker(Arc::default()));
        let first = w.start(vec![1]);
        let started = Arc::new(AtomicBool::new(false));
        let second = {
            let (w, started) = (w.clone(), started.clone());
            std::thread::spawn(move || {
                let ticket = w.start(vec![2]);
                started.store(true, Ordering::SeqCst);
                ticket.join().results
            })
        };
        std::thread::sleep(Duration::from_millis(80));
        assert!(!started.load(Ordering::SeqCst), "the second batch was given before the first was taken");
        assert_eq!(first.join().results, [10]);
        assert_eq!(second.join().unwrap(), [20]);
    }

    #[test]
    fn a_panic_in_the_worker_reaches_the_joiner() {
        let w: Worker<u32, u32> = Worker::spawn("test-prelude-panic", || |_jobs: Vec<u32>| panic!("no host list"));
        let ticket = w.start(vec![1]);
        let caught = catch_unwind(AssertUnwindSafe(|| ticket.join()));
        assert!(caught.is_err());
    }
}
