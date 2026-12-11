//! The copy queue's calls in one order, made by a thread of ours
//! (`LEONIDA_OPT_HEAP_COPY_THREAD`): a submission hands over what it wants
//! on the queue and goes on with its own work.
//!
//! The lane is the queue's one order: a call is made in the turn it was
//! handed over in, by the lane's thread, or by the thread that asks for it
//! while nothing is in the lane ([`Lane::claim`]). What was handed over
//! before is then on the queue, so nothing overtakes. The lane's thread
//! takes no lock of the layer's that a submission holds while it waits for
//! room ([`Lane::push_batch`]): there is always progress.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(super) struct Lane<T> {
    state: Mutex<State<T>>,
    /// Something to do for the lane's thread.
    work: Condvar,
    /// A batch left the lane.
    room: Condvar,
}

struct State<T> {
    /// What was handed over, oldest first; whether it is a batch.
    waiting: VecDeque<(T, bool)>,
    /// How many of them are batches.
    batches: usize,
    /// Someone makes a call now ([`Turn`]).
    busy: bool,
}

/// The right to call the queue, until it goes.
pub(super) struct Turn<'a, T>(&'a Lane<T>);

impl<T> Drop for Turn<'_, T> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.busy = false;
        if !state.waiting.is_empty() {
            self.0.work.notify_one();
        }
    }
}

impl<T> Lane<T> {
    pub(super) const fn new() -> Lane<T> {
        Lane {
            state: Mutex::new(State { waiting: VecDeque::new(), batches: 0, busy: false }),
            work: Condvar::new(),
            room: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The caller may call the queue itself: nothing waits in the lane and
    /// no one calls it now.
    pub(super) fn claim(&self) -> Option<Turn<'_, T>> {
        let mut state = self.state();
        if state.busy || !state.waiting.is_empty() {
            return None;
        }
        state.busy = true;
        Some(Turn(self))
    }

    /// Hands `op` over. Never waits.
    pub(super) fn push(&self, op: T) {
        let mut state = self.state();
        state.waiting.push_back((op, false));
        self.told(&state);
    }

    /// Hands the batch `op` over once fewer than `most` batches wait: how
    /// long that took, where it took a wait.
    pub(super) fn push_batch(&self, op: T, most: usize) -> Option<Duration> {
        let mut state = self.state();
        let began = (state.batches >= most).then(Instant::now);
        while state.batches >= most {
            state = self.room.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.batches += 1;
        state.waiting.push_back((op, true));
        self.told(&state);
        began.map(|began| began.elapsed())
    }

    fn told(&self, state: &State<T>) {
        if !state.busy {
            self.work.notify_one();
        }
    }

    /// For the lane's thread: the oldest of what was handed over, waited
    /// for, with the right to make its call.
    pub(super) fn next(&self) -> (T, Turn<'_, T>) {
        let mut state = self.state();
        loop {
            if !state.busy
                && let Some((op, batch)) = state.waiting.pop_front()
            {
                state.busy = true;
                if batch {
                    state.batches -= 1;
                    self.room.notify_one();
                }
                return (op, Turn(self));
            }
            state = self.work.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Batches waiting now.
    #[cfg(test)]
    pub(super) fn batches(&self) -> usize {
        self.state().batches
    }
}

/// Values a host queue was told to wait for before the lane's thread had
/// signalled them: how late each signal came.
pub(super) struct Late(Mutex<(u64, Vec<(u64, Instant)>)>);

impl Late {
    pub(super) const fn new() -> Late {
        Late(Mutex::new((0, Vec::new())))
    }

    fn held(&self) -> MutexGuard<'_, (u64, Vec<(u64, Instant)>)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A queue was told to wait for `value`: whether its signal is still
    /// to come.
    pub(super) fn asked(&self, value: u64) -> bool {
        let mut held = self.held();
        let late = held.0 < value;
        if late {
            held.1.push((value, Instant::now()));
        }
        late
    }

    /// The signal of `value` is on the queue: how long the asks it met had
    /// waited, together.
    pub(super) fn signalled(&self, value: u64) -> Duration {
        let mut held = self.held();
        held.0 = held.0.max(value);
        let mut late = Duration::ZERO;
        held.1.retain(|&(asked, at)| {
            let met = asked <= value;
            if met {
                late += at.elapsed();
            }
            !met
        });
        late
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};

    /// What a lane was given, in the order its calls were made.
    fn lane_of(slow: impl Fn(u32) + Send + 'static) -> (Arc<Lane<Option<u32>>>, Arc<Mutex<Vec<u32>>>, std::thread::JoinHandle<()>) {
        let lane = Arc::new(Lane::new());
        let made = Arc::new(Mutex::new(Vec::new()));
        let thread = std::thread::spawn({
            let (lane, made) = (lane.clone(), made.clone());
            move || {
                loop {
                    let (op, _turn) = lane.next();
                    let Some(n) = op else { return };
                    slow(n);
                    made.lock().unwrap().push(n);
                }
            }
        });
        (lane, made, thread)
    }

    #[test]
    fn calls_are_made_in_the_order_they_were_handed_over() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let (lane, made, thread) = lane_of(|n| {
            if n.is_multiple_of(37) {
                std::thread::sleep(Duration::from_micros(50));
            }
        });
        let mut own = 0;
        for n in 0..4000u32 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            match seed % 4 {
                0 => {
                    lane.push_batch(Some(n), 3);
                }
                // The submitting thread's own call, where the lane is idle.
                1 => match lane.claim() {
                    Some(_turn) => {
                        own += 1;
                        made.lock().unwrap().push(n);
                    }
                    None => lane.push(Some(n)),
                },
                _ => lane.push(Some(n)),
            }
            assert!(lane.batches() <= 3);
            if seed.is_multiple_of(64) {
                std::thread::sleep(Duration::from_micros(20));
            }
        }
        lane.push(None);
        thread.join().unwrap();
        assert_eq!(*made.lock().unwrap(), (0..4000).collect::<Vec<_>>(), "{own} calls of the pushing thread's own");
    }

    #[test]
    fn nothing_is_made_while_a_claim_is_held() {
        let (lane, made, thread) = lane_of(|_| ());
        let turn = loop {
            if let Some(turn) = lane.claim() {
                break turn;
            }
        };
        assert!(lane.claim().is_none());
        lane.push(Some(1));
        lane.push_batch(Some(2), 1);
        assert!(lane.claim().is_none());
        std::thread::sleep(Duration::from_millis(20));
        assert!(made.lock().unwrap().is_empty());
        drop(turn);
        lane.push(None);
        thread.join().unwrap();
        assert_eq!(*made.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn a_full_lane_holds_batches_and_nothing_else() {
        let (go, stopped) = mpsc::channel::<()>();
        let stopped = Mutex::new(stopped);
        let (lane, made, thread) = lane_of(move |n| {
            if n == 0 {
                stopped.lock().unwrap().recv().unwrap();
            }
        });
        lane.push(Some(0));
        // Taken by the lane's thread, which stands in it.
        while lane.claim().is_some() || !lane.state().waiting.is_empty() {
            std::thread::yield_now();
        }
        assert_eq!(lane.push_batch(Some(1), 2), None);
        assert_eq!(lane.push_batch(Some(2), 2), None);
        // Signals and waits never wait for room.
        lane.push(Some(3));
        let waited = AtomicBool::new(false);
        let pushed = AtomicUsize::new(0);
        std::thread::scope(|s| {
            s.spawn(|| {
                waited.store(lane.push_batch(Some(4), 2).is_some(), Ordering::SeqCst);
                pushed.store(1, Ordering::SeqCst);
            });
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(pushed.load(Ordering::SeqCst), 0);
            go.send(()).unwrap();
        });
        assert!(waited.load(Ordering::SeqCst));
        lane.push(None);
        thread.join().unwrap();
        assert_eq!(*made.lock().unwrap(), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_wait_asked_before_its_signal_is_late_once() {
        let late = Late::new();
        assert!(late.asked(1));
        assert!(late.asked(2));
        std::thread::sleep(Duration::from_millis(5));
        assert!(late.signalled(1) >= Duration::from_millis(5));
        assert!(!late.asked(1));
        assert!(late.signalled(2) >= Duration::from_millis(5));
        assert_eq!(late.signalled(3), Duration::ZERO);
        assert!(!late.asked(3));
    }
}
