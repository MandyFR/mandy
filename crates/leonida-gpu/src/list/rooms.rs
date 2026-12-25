//! What a list remembers while it is recorded, kept with the thread that records it (`LEONIDA_STATE_BY_THREAD`).
//!
//! A list's draw state ([`State`]) is some hundred fields: the views it has named, a bit each in eight sets as long as the
//! title's heap, the tables it has bound and their lists, the copies it found by address, vectors of every kind. With a
//! state of its own, a list began on memory that had left the processor's caches: the state went with the submission and
//! came back for another list when the card had run it, two or three frames and some five hundred lists later.
//!
//! Nearly all of it serves the recording alone. What the card's work rests on is little: the view slots the list took, the
//! host objects it holds, and its place in the order of lists ([`State::leaves_to`]). So when a list is closed that much
//! stays with it, in a state that holds nothing else, and the rest, emptied, goes back to the thread ([`closed`]) for the
//! next list it opens ([`opened`]). What is recorded does not change: a state emptied is one that a list could be given
//! before too.
//!
//! The rooms stand in a table by thread, not in a thread's own storage: that would need a destructor when the thread ends,
//! which this process cannot have on the title's threads. More threads than [`PLACES`] share a place, and its lock.
//!
//! The idea is a GPL-3.0-or-later port's (`docs/credits.md` names the ports); its rooms are in the threads' own storage.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use crate::draw::State;

/// Threads with a place of their own: those that close lists are the recording threads, the render thread and the title's
/// setup threads.
const PLACES: usize = 64;
/// What a thread keeps of each: it records one list at a time, a few where a phase opens several.
const MOST: usize = 4;

static BY_THREAD: crate::turns::Switch = crate::turns::Switch::off_by_default("LEONIDA_STATE_BY_THREAD");

#[derive(Default)]
struct Rooms {
    /// States emptied, for lists to be recorded in.
    rooms: Vec<Box<State>>,
    /// States that hold nothing, for lists closed.
    bare: Vec<Box<State>>,
}

static ROOMS: [Mutex<Rooms>; PLACES] = [const { Mutex::new(Rooms { rooms: Vec::new(), bare: Vec::new() }) }; PLACES];

/// This thread's place.
fn mine() -> MutexGuard<'static, Rooms> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        /// Its number and one: none yet, 0. Plain data.
        static MINE: Cell<usize> = const { Cell::new(0) };
    }
    let mut n = MINE.get();
    if n == 0 {
        n = NEXT.fetch_add(1, Relaxed) % PLACES + 1;
        MINE.set(n);
    }
    ROOMS[n - 1].lock().unwrap_or_else(|e| e.into_inner())
}

/// Lists closed so, and rooms made for want of one, since the last line.
static COUNTS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// What was done in the last `frames` frames, with the logged report; nothing while it is off.
pub(crate) fn line(frames: f64) {
    let [closed, made] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    if closed != 0 && frames > 0.0 {
        tracing::info!(
            "lists' states kept with the thread that records (LEONIDA_STATE_BY_THREAD), per frame over {frames:.0} frames: \
             {:.1} lists closed so, {:.2} states made for want of one",
            closed as f64 / frames,
            made as f64 / frames,
        );
    }
}

/// Whether closes leave the state with the thread now. (The check of the slots' shifts reads a state when its list goes to
/// the card, and with `LEONIDA_DEFERRED_RECORD` a list's commands may still name the state's own views when it is closed:
/// with either, the state stays with the list.)
fn on() -> bool {
    BY_THREAD.on() && !crate::draw::state_read_when_sent() && !crate::deferrec::on()
}

/// A state for the place of one a submission takes.
pub(super) fn spare() -> Box<State> {
    if on() { State::bare() } else { Box::default() }
}

/// Before a list is recorded into again: a state that holds only what a closed list left is changed for one of the thread's
/// rooms, and lets go of what it held (the list has run, or never will).
pub(super) fn opened(state: &Mutex<Box<State>>) {
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    if !state.is_bare() {
        return;
    }
    let room = mine().rooms.pop().unwrap_or_else(|| {
        COUNTS[1].fetch_add(1, Relaxed);
        let mut new = Box::<State>::default();
        new.clear_for_recycle();
        new
    });
    let mut bare = std::mem::replace(&mut *state, room);
    drop(state);
    // (What it lets go of can be the last of an object: outside the locks.)
    bare.has_run();
    let mut mine = mine();
    if mine.bare.len() < MOST {
        mine.bare.push(bare);
    }
}

/// A list was closed: what its submission needs stays with it, the rest goes back to the thread.
pub(super) fn closed(state: &Mutex<Box<State>>) {
    if on() {
        leave(state);
    }
}

fn leave(state: &Mutex<Box<State>>) {
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    if state.is_bare() {
        return;
    }
    let bare = mine().bare.pop().unwrap_or_else(State::bare);
    let mut room = std::mem::replace(&mut *state, bare);
    room.leaves_to(&mut state);
    drop(state);
    room.clear_for_recycle();
    COUNTS[0].fetch_add(1, Relaxed);
    let mut mine = mine();
    if mine.rooms.len() < MOST {
        mine.rooms.push(room);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(state: &Mutex<Box<State>>) -> usize {
        std::ptr::from_ref::<State>(&state.lock().unwrap()) as usize
    }

    /// Lists recorded one after the other by a thread are recorded in one state; each keeps its own bare one, and gives it
    /// back at its next opening.
    #[test]
    fn a_threads_lists_are_recorded_in_the_state_of_the_one_before() {
        std::thread::spawn(|| {
            let lists: [Mutex<Box<State>>; 3] = std::array::from_fn(|_| Mutex::new(Box::default()));
            let first = at(&lists[0]);
            leave(&lists[0]);
            assert!(lists[0].lock().unwrap().is_bare() && at(&lists[0]) != first);
            // A second close changes nothing.
            let kept = at(&lists[0]);
            leave(&lists[0]);
            assert_eq!(at(&lists[0]), kept);
            // A list whose state is its own is recorded there.
            let own = at(&lists[1]);
            opened(&lists[1]);
            assert_eq!(at(&lists[1]), own);
            leave(&lists[1]);
            // The last closed is the warmest.
            for list in [&lists[0], &lists[1], &lists[0]] {
                opened(list);
                assert_eq!(at(list), own);
                assert!(!list.lock().unwrap().is_bare());
                list.lock().unwrap().mark_used();
                leave(list);
            }
            // With both open at once each has a room.
            opened(&lists[0]);
            opened(&lists[1]);
            assert_eq!([at(&lists[0]), at(&lists[1])], [own, first]);
        })
        .join()
        .unwrap();
    }

    /// Lists closed on one thread and opened on another go on, and no thread keeps more than its share.
    #[test]
    fn lists_opened_and_closed_on_other_threads_go_on() {
        let lists: Vec<_> = (0..3 * MOST).map(|_| std::sync::Arc::new(Mutex::new(Box::<State>::default()))).collect();
        for _ in 0..4 {
            for what in [leave as fn(&Mutex<Box<State>>), opened] {
                let lists = lists.clone();
                std::thread::spawn(move || {
                    lists.iter().for_each(|list| what(list));
                    let mine = mine();
                    assert!(mine.rooms.len() <= MOST && mine.bare.len() <= MOST);
                })
                .join()
                .unwrap();
            }
        }
        assert!(lists.iter().all(|list| !list.lock().unwrap().is_bare()));
    }
}
