//! A view slot the title frees is given back by the host too (`LEONIDA_VIEW_SLOT_RETURN=1`, off by default).
//!
//! The first step only.
//!
//! The title gives a slot of its pool of single views back with `desc_view_pool_free(slot)`: it stores the free
//! list's link in the first dword of the 32-byte record and makes no device call. The host slot of a view heap
//! shows the host resource of that view and holds it ([`crate::descriptor::host`], `kept`) until the title writes
//! the slot again, which for a render-size target of a settings or zone change can be a long time: the old
//! targets stayed alive next to the new ones, in video memory and in the process's commit.
//!
//! With the switch on, the loader's detour of that function (`leonida_loader::view_slot_return`) tells [`freed`]
//! before the title's own function runs. A slot whose host slot shows or holds something is queued with the
//! frame and the submission number of the free; it is looked at again by [`drain`] when [`FRAMES`] frames have
//! begun since and every submission started by then has finished (lists recorded before the free, and lists of
//! the frame being recorded, may still pick the slot by its index). If the record is still no view then (the
//! title's link is in it), the host slot is made from it as for any record that names no view: a null view, and
//! the resource it held is retired, which drops it only after the submissions that may use it
//! (`crate::host::retire_resource`). A slot the title has written a view in meanwhile is left to the ordinary
//! path. Nothing is held back from the title's pool: the title's function runs as it was, at once.
//!
//! Off: no detour is placed (`leonida_loader::view_slot_return`), nothing here runs.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// `LEONIDA_VIEW_SLOT_RETURN=1`: the host lets go of what a freed view slot showed.
pub const VIEW_SLOT_RETURN_ENV: &str = "LEONIDA_VIEW_SLOT_RETURN";

/// Frames the title's submit thread must have begun since a free before the slot is looked at again (the
/// count: the render thread waits for the present before the last, and the update thread builds the next frame).
const FRAMES: u64 = 3;

/// Slots waiting at most; past that a free is left to the old way (counted).
const LIMIT: usize = 65_536;

/// Whether the switch is on; read once.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("LEONIDA_VIEW_SLOT_RETURN"))
}

/// A slot that waits: where its record is, the frame it was freed in and the submission number after which it
/// may be looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waiting {
    handle: u64,
    frame: u64,
    after: u64,
}

/// The waiting slots, oldest first.
#[derive(Default)]
struct Line {
    queue: VecDeque<Waiting>,
    /// How many times each record is in `queue`: a slot freed, written again and freed again is in it twice, and
    /// the first entry's turn must not make null the view written between.
    times: std::collections::HashMap<u64, u32>,
}

impl Line {
    /// Whether the line has room.
    fn has_room(&self) -> bool {
        self.queue.len() < LIMIT
    }

    fn push(&mut self, waiting: Waiting) {
        *self.times.entry(waiting.handle).or_default() += 1;
        self.queue.push_back(waiting);
    }

    /// Takes the slots whose wait is over at `frame` with submissions finished up to `finished`.
    fn take_ready(&mut self, frame: u64, finished: u64) -> Vec<Waiting> {
        let mut ready = Vec::new();
        // In order of their frames: the first that is not ready ends it, as one freed later is not ready either
        // (`after` rises with the free too, but a thread may overtake another by a number).
        while let Some(front) = self.queue.front() {
            if frame < front.frame + FRAMES || finished < front.after {
                break;
            }
            let Some(taken) = self.queue.pop_front() else { break };
            let left = self.times.get_mut(&taken.handle).map_or(0, |n| {
                *n -= 1;
                *n
            });
            if left == 0 {
                self.times.remove(&taken.handle);
                ready.push(taken);
            }
            // Else the slot was freed again later: that entry's turn comes with its own wait.
        }
        ready
    }
}

static LINE: std::sync::LazyLock<Mutex<Line>> = std::sync::LazyLock::new(Default::default);

const SEEN: usize = 0;
const QUEUED: usize = 1;
const OVERFLOW: usize = 2;
const RELEASED: usize = 3;
const REUSED: usize = 4;
const EMPTY: usize = 5;
const COUNTS: usize = 6;
/// Counts since the start: slots freed by the title in a view heap, queued (they showed or held something),
/// left alone for a full line, released (the host slot held something and no longer does), found written again
/// meanwhile, and found with nothing to let go.
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// When the stats line was said last, in [`crate::host::coarse_ms`].
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// Diagnostics: whether the title freed the view slot at `handle` and the host has not looked at it again yet (a slot held
/// back from the title's pool, as `crate::tableslots` says).
#[cfg(feature = "diagnostics")]
pub(crate) fn waits(handle: u64) -> bool {
    LINE.lock().unwrap_or_else(|e| e.into_inner()).times.contains_key(&handle)
}

/// How many view slots the host let go of since the start (a post of `LEONIDA_COMMIT_BREAKDOWN`).
pub fn released() -> u64 {
    COUNT[RELEASED].load(Relaxed)
}

/// The title is about to free the view slot whose record is at `handle` (`desc_view_pool_free`, not yet run).
/// Called on any thread of the title; the slot is only noted.
#[cfg(windows)]
pub fn freed(handle: u64) {
    // With `LEONIDA_EVENT_MEMORY` the slot is held back from the title's pool (`crate::slotfree`): the registry's hold on
    // what the slot showed ends first, the record reads as no view, and the slot is pushed when no list can name it.
    if crate::event_memory::on() {
        static WARNED: std::sync::Once = std::sync::Once::new();
        if !crate::slotfree::push_placed() {
            WARNED.call_once(|| {
                tracing::warn!("view slots are deferred but the push of the title's pool is not placed (slotfree): they stay held back");
            });
        }
        let _ = std::panic::catch_unwind(|| {
            crate::texevents::slot_freed(handle);
            crate::slotfree::defer(handle);
        });
        return;
    }
    if !on() {
        return;
    }
    // Nothing here may unwind into the title.
    let _ = std::panic::catch_unwind(|| {
        COUNT[SEEN].fetch_add(1, Relaxed);
        if !crate::descriptor::view_slot_holds(handle) {
            drain();
            return;
        }
        let waiting = Waiting {
            handle,
            frame: crate::frame::current(),
            after: crate::host::submissions().0 + crate::queue::queued(),
        };
        {
            let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
            if line.has_room() {
                line.push(waiting);
                COUNT[QUEUED].fetch_add(1, Relaxed);
            } else {
                COUNT[OVERFLOW].fetch_add(1, Relaxed);
            }
        }
        drain();
    });
}

/// Lets go of the slots whose wait is over; from [`freed`] and from the landing of a texture's copy
/// (`descriptor::host::flip_now`). Nothing when the switch is off.
#[cfg(windows)]
pub(crate) fn drain() {
    if !on() {
        return;
    }
    let ready = {
        let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
        if line.queue.is_empty() {
            return;
        }
        line.take_ready(crate::frame::current(), crate::host::submissions().1)
    };
    for waiting in ready {
        match crate::descriptor::view_slot_return(waiting.handle) {
            Some(true) => COUNT[RELEASED].fetch_add(1, Relaxed),
            Some(false) => COUNT[EMPTY].fetch_add(1, Relaxed),
            None => COUNT[REUSED].fetch_add(1, Relaxed),
        };
    }
    say();
}

/// The stats line, at most every 10 s.
#[cfg(windows)]
fn say() {
    let now = crate::host::coarse_ms();
    let before = SAID_AT.load(Relaxed);
    if now.saturating_sub(before) < 10_000 || SAID_AT.compare_exchange(before, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let waiting = LINE.lock().unwrap_or_else(|e| e.into_inner()).queue.len();
    tracing::info!(
        seen = COUNT[SEEN].load(Relaxed),
        queued = COUNT[QUEUED].load(Relaxed),
        released = COUNT[RELEASED].load(Relaxed),
        written_again = COUNT[REUSED].load(Relaxed),
        nothing_held = COUNT[EMPTY].load(Relaxed),
        line_full = COUNT[OVERFLOW].load(Relaxed),
        waiting,
        "view slot return ({VIEW_SLOT_RETURN_ENV}): freed view slots the host let go of"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(handle: u64, frame: u64, after: u64) -> Waiting {
        Waiting { handle, frame, after }
    }

    #[test]
    fn a_slot_waits_for_three_frames_and_the_submissions() {
        let mut line = Line::default();
        line.push(at(0x100, 10, 40));
        assert!(line.take_ready(12, 100).is_empty(), "two frames are not enough");
        assert!(line.take_ready(13, 39).is_empty(), "a submission begun by the free has not finished");
        assert_eq!(line.take_ready(13, 40), vec![at(0x100, 10, 40)]);
        assert!(line.queue.is_empty());
    }

    #[test]
    fn slots_are_taken_in_order_and_the_first_unready_one_stops_the_rest() {
        let mut line = Line::default();
        line.push(at(1, 1, 5));
        line.push(at(2, 2, 6));
        line.push(at(3, 9, 7));
        let ready = line.take_ready(6, 100);
        assert_eq!(ready.iter().map(|w| w.handle).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(line.queue.len(), 1);
    }

    #[test]
    fn a_slot_freed_again_is_let_go_only_at_its_last_free() {
        // At frame 4 the first entry is due, the second (frame 2) is not: the slot was written again and freed
        // again, so the first entry must not make it null.
        let mut line = Line::default();
        line.push(at(7, 1, 5));
        line.push(at(7, 2, 9));
        assert!(line.take_ready(4, 100).is_empty());
        assert_eq!(line.queue.len(), 1);
        assert_eq!(line.take_ready(5, 100), vec![at(7, 2, 9)]);
        assert!(line.times.is_empty());
    }

    #[test]
    fn a_full_line_refuses_more() {
        let mut line = Line::default();
        for n in 0..LIMIT as u64 {
            line.push(at(n, 0, 0));
        }
        assert!(!line.has_room());
    }

    #[test]
    fn nothing_is_counted_while_off() {
        assert_eq!(released(), 0);
    }
}
