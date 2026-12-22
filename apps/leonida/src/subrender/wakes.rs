//! `LEONIDA_PHASES_WAKE_LATE` (off; on with `LEONIDA_FRAME_PACER=steady`
//! unless it says otherwise): a batch's recording threads are woken once the
//! whole batch is in the ring and its lock is free.
//!
//! The title's render thread puts a batch of tasks in the ring and wakes a
//! recording thread for each of the first ones as it goes. Then it queues a
//! null for each thread it woke, and takes the ring's lock for every one,
//! against the threads that take tasks by then; and only after the last does
//! it wait for a task. A thread woken early also finds only the tasks queued
//! so far ([`super::longfirst`]).
//!
//! Here the wakes are noted ([`hold`]) and made at that first wait
//! ([`wait`]). At the first null's lock ([`lock`]) the ring is looked at: the
//! wakes are held on only with one of them for each thread the title counts
//! as woken, and room in the ring for a null for each ([`may_hold`]), since
//! the title drops one it has no room for and nobody takes a task meanwhile.
//! Else they are made there and then. What a run of the phases leaves held
//! goes out at its end ([`run_ended`]). The tasks, their order and what is
//! submitted are the title's.
//!
//! Adapted from another port (`docs/credits.md`, GPL-3.0-or-later). There the
//! wakes were held to that first lock already, by its order of the batch, and
//! made while it was held.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use leonida_game::subrender::{PLACES, Subrender};

struct Live {
    set_event: usize,
    lock: usize,
    wait: usize,
    /// The ring's words ([`leonida_game::subrender::PhaseQueue`]).
    read: usize,
    count: usize,
    write: usize,
    woken: usize,
}

static LIVE: OnceLock<Live> = OnceLock::new();

/// More than the recording threads there can be.
const MOST: usize = 16;

/// The wakes noted, in order: `pending` until the batch's first null, `held`
/// from there to the render thread's first wait. Used on that thread alone.
struct Wakes {
    events: [AtomicUsize; MOST],
    pending: AtomicUsize,
    held: AtomicUsize,
}

static WAKES: Wakes = Wakes::new();
/// Batches whose wakes were held, and those whose were not.
static HELD: AtomicU64 = AtomicU64::new(0);
static NOT_HELD: AtomicU64 = AtomicU64::new(0);

impl Wakes {
    const fn new() -> Self {
        Self {
            events: [const { AtomicUsize::new(0) }; MOST],
            pending: AtomicUsize::new(0),
            held: AtomicUsize::new(0),
        }
    }

    /// Notes one; false where there is no room, and it is to be made now.
    fn note(&self, event: usize) -> bool {
        let at = self.pending.load(Ordering::Relaxed);
        let Some(slot) = self.events.get(at) else { return false };
        slot.store(event, Ordering::Relaxed);
        self.pending.store(at + 1, Ordering::Release);
        true
    }

    /// The pending ones are held on.
    fn hold(&self) {
        self.held.store(self.pending.swap(0, Ordering::AcqRel), Ordering::Release);
    }

    /// Makes the first `len` noted, once; how many.
    fn make(&self, len: &AtomicUsize, mut wake: impl FnMut(usize)) -> usize {
        let n = len.swap(0, Ordering::AcqRel).min(MOST);
        for event in &self.events[..n] {
            let event = event.load(Ordering::Relaxed);
            if event != 0 {
                wake(event);
            }
        }
        n
    }
}

/// Whether the `pending` wakes of a batch can wait until its nulls are queued:
/// one for each of the `woken` threads, a ring whose words agree, and room in
/// it for a null for each.
fn may_hold(pending: usize, woken: usize, count: usize, read: usize, write: usize) -> bool {
    pending != 0
        && pending <= MOST
        && pending == woken
        && read < PLACES
        && write < PLACES
        && count.checked_add(woken).is_some_and(|all| all <= PLACES)
        && (read + count) % PLACES == write
}

impl Live {
    fn wake(&self, event: usize) -> usize {
        // SAFETY: the title's `SetEvent`, which the call this stands in for
        // names, with an event it gave that call.
        let set_event: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(self.set_event) };
        set_event(event)
    }

    /// Makes what is held, if anything is.
    fn make_held(&self) {
        if WAKES.held.load(Ordering::Relaxed) == 0 || WAKES.make(&WAKES.held, |event| _ = self.wake(event)) == 0 {
            return;
        }
        if HELD.fetch_add(1, Ordering::Relaxed) == 0 {
            tracing::info!("recording threads: woken once their batch is queued, from here on (LEONIDA_PHASES_WAKE_LATE=1)");
        }
    }

    /// Makes what is held, and what is noted where no null followed: before
    /// this thread waits for what the woken ones do, or goes on without them.
    fn make_all(&self) {
        self.make_held();
        WAKES.make(&WAKES.pending, |event| _ = self.wake(event));
    }
}

/// In place of the title's `SetEvent` of a recording thread's start event.
extern "system" fn hold(event: usize) -> usize {
    let Some(live) = LIVE.get() else { return 0 };
    // The batch before had its first wait long ago; were a wake of it left, it
    // goes out before its place is taken.
    live.make_held();
    if WAKES.note(event) { 1 } else { live.wake(event) }
}

/// In place of the lock of the ring before each null is queued: the lock, and
/// at the batch's first one what becomes of its wakes.
extern "system" fn lock(mutex: usize) -> usize {
    let Some(live) = LIVE.get() else { return 0 };
    // SAFETY: the title's lock, which the call names, with its argument.
    let lock: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(live.lock) };
    let result = lock(mutex);
    let pending = WAKES.pending.load(Ordering::Acquire);
    if pending == 0 {
        return result;
    }
    // SAFETY: words of the title's: the ring's, under its lock, and the count
    // of threads woken, which this thread keeps.
    let [woken, count, read, write] =
        [live.woken, live.count, live.read, live.write].map(|at| unsafe { (at as *const u32).read_volatile() as usize });
    if may_hold(pending, woken, count, read, write) {
        WAKES.hold();
        return result;
    }
    WAKES.make(&WAKES.pending, |event| _ = live.wake(event));
    let n = NOT_HELD.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || (n >= 64 && n.is_power_of_two()) {
        tracing::warn!(
            pending, woken, count, read, write, batches = n,
            "recording threads: a batch's wakes made under the ring's lock (LEONIDA_PHASES_WAKE_LATE)"
        );
    }
    result
}

/// In place of the render thread's wait for a task: the first thing it waits
/// for once the batch is queued, with the ring's lock free.
extern "system" fn wait(event: usize) -> usize {
    let Some(live) = LIVE.get() else { return 0 };
    live.make_all();
    // SAFETY: the title's wait, which the call names, with its argument.
    let wait: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(live.wait) };
    wait(event)
}

/// The render thread has run its phases: no thread is left waiting for a wake.
pub(super) fn run_ended() {
    if let Some(live) = LIVE.get() {
        live.make_all();
    }
}

/// Places the three hooks in the title at `base`, all or none, where the
/// switch asks for it; whether they are. Needs `frame_run_render_phases`
/// detoured ([`run_ended`]), and no title code to have run.
pub(super) fn install(s: &Subrender, base: usize) -> bool {
    if !leonida_gpu::frame::comes_with_steady("LEONIDA_PHASES_WAKE_LATE") {
        return false;
    }
    let (q, w) = (&s.phase_queue, &s.phase_queue.wakes);
    // SAFETY: the table is for this exact image (its hash), mapped at `base`.
    let there = unsafe {
        w.around.iter().all(|site| site.old.read(base + site.rva).is_some())
            && [&w.wake, &w.lock, &w.wait].iter().all(|call| call.stands(base))
    };
    if !there {
        tracing::warn!("recording threads: the code that queues a batch is not this build's; woken as the title wakes them (LEONIDA_PHASES_WAKE_LATE)");
        return false;
    }
    let live = Live {
        set_event: base + w.wake.target,
        lock: base + w.lock.target,
        wait: base + w.wait.target,
        read: base + q.read,
        count: base + q.count,
        write: base + w.write,
        woken: base + w.woken,
    };
    if LIVE.set(live).is_err() {
        return false;
    }
    // The one that notes the wakes last: without it the other two do what the
    // title's calls do.
    for (call, hook) in [(&w.wait, wait as *const () as usize), (&w.lock, lock as *const () as usize), (&w.wake, hold as *const () as usize)] {
        // SAFETY: as above; `call_site` compares the bytes again.
        if let Err(e) = unsafe { leonida_loader::call_site(base + call.rva, &call.bytes(), hook) } {
            tracing::warn!("recording threads: a call at title+{:#x} not replaced: {e}; woken as the title wakes them (LEONIDA_PHASES_WAKE_LATE)", call.rva);
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noted(events: &[usize]) -> Wakes {
        let w = Wakes::new();
        for &event in events {
            assert!(w.note(event));
        }
        w
    }

    fn table() -> &'static Subrender {
        leonida_game::hooks::hooks(crate::join_wake::BUILD).and_then(|h| h.subrender).expect("the build's table")
    }

    #[test]
    fn held_wakes_are_made_once_after_the_nulls() {
        let w = noted(&[0x10, 0x20, 0, 0x40, 0x50, 0x60]);
        // The first null's lock holds them; the later ones find none pending.
        w.hold();
        assert_eq!(w.make(&w.pending, |_| panic!("none is pending")), 0);
        let mut woken = Vec::new();
        assert_eq!(w.make(&w.held, |event| woken.push(event)), 6);
        assert_eq!(woken, [0x10, 0x20, 0x40, 0x50, 0x60]);
        // The waits for the batch's other tasks make none again.
        assert_eq!(w.make(&w.held, |event| woken.push(event)), 0);
        assert_eq!(woken.len(), 5);
        // The next batch's take the same places.
        assert!(w.note(0x70));
        assert_eq!(w.make(&w.pending, |event| assert_eq!(event, 0x70)), 1);
    }

    #[test]
    fn a_wake_without_a_place_is_made_at_once() {
        let w = noted(&(1..=MOST).collect::<Vec<_>>());
        assert!(!w.note(99));
        let mut n = 0;
        assert_eq!(w.make(&w.pending, |_| n += 1), MOST);
        assert_eq!(n, MOST);
        w.held.store(99, Ordering::Relaxed);
        assert_eq!(w.make(&w.held, |_| {}), MOST, "a length past the places reads none past them");
    }

    #[test]
    fn wakes_are_held_only_over_a_ring_that_takes_every_null() {
        // Eight threads, forty tasks queued.
        assert!(may_hold(8, 8, 40, 10, 50));
        assert!(may_hold(8, 8, 30, 120, 22), "past the ring's end");
        // The nulls must all fit: the title drops one it has no room for.
        assert!(may_hold(8, 8, 120, 0, 120));
        assert!(!may_hold(8, 8, 121, 0, 121));
        assert!(may_hold(6, 6, 122, 100, 94));
        assert!(!may_hold(6, 6, 123, 100, 95));
        assert!(!may_hold(1, 1, 128, 5, 5), "a full ring");
        // Words that do not describe the ring.
        assert!(!may_hold(8, 8, 40, 10, 51));
        assert!(!may_hold(8, 8, 40, 128, 40));
        assert!(!may_hold(8, 8, 40, 10, 178));
        assert!(!may_hold(8, 8, u32::MAX as usize, 10, 9));
        assert!(!may_hold(8, 8, usize::MAX, 10, 9));
        // Not one for each thread the title woke.
        assert!(!may_hold(5, 8, 40, 10, 50));
        assert!(!may_hold(8, 5, 40, 10, 50));
        assert!(!may_hold(17, 17, 40, 10, 50));
        // No thread, or none noted.
        assert!(!may_hold(0, 0, 40, 10, 50));
        assert!(!may_hold(0, 8, 40, 10, 50));
        assert!(!may_hold(8, 0, 40, 10, 50));
    }

    #[test]
    fn without_the_hooks_nothing_is_held_or_made() {
        assert!(LIVE.get().is_none());
        run_ended();
        assert_eq!(HELD.load(Ordering::Relaxed) + NOT_HELD.load(Ordering::Relaxed), 0);
    }

    /// What is compared lies around the three calls without a gap that matters:
    /// the null's lock between the loop's entry and its push, the wait right
    /// behind the last piece.
    #[test]
    fn the_code_compared_is_around_the_calls() {
        let s = table();
        let w = &s.phase_queue.wakes;
        let [entry, push, end, before_wait, wait] = &w.around;
        assert_eq!(entry.rva + entry.old.length(), w.lock.rva);
        assert_eq!(push.rva, w.lock.rva + 5);
        assert!(push.rva + push.old.length() <= end.rva && end.rva < before_wait.rva);
        assert_eq!(before_wait.rva + before_wait.old.length(), w.wait.rva);
        assert_eq!(wait.rva, w.wait.target);
        // The same lock as before a task is taken.
        assert_eq!(w.lock.target, s.phase_queue.lock_to_take.target);
        // The ring's words follow each other: write, read, count.
        assert_eq!((w.write + 4, w.write + 8), (s.phase_queue.read, s.phase_queue.count));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its
    /// executable): the code compared and the calls replaced are in it.
    #[test]
    #[ignore = "reads the player's copy of the title"]
    fn the_calls_are_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        let s = table();
        let w = &s.phase_queue.wakes;
        for site in &w.around {
            let found = in_file(&file, site.rva, site.old.length()).expect("in the image");
            assert!(site.old.is(found), "{:#x}", site.rva);
        }
        for call in [&w.wake, &w.lock, &w.wait] {
            assert_eq!(in_file(&file, call.rva, 5).expect("in the image"), call.bytes(), "{:#x}", call.rva);
        }
    }
}
