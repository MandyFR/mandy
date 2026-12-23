//! Copies of title memory made in the PC's memory for want of room on the card are looked at again, and put on the card
//! when it has room (`LEONIDA_PLACE_MOVE`, on; `0`: they stay where they were made, as before).
//!
//! A copy goes to the card or to the PC's memory as it is made ([`super::may_place`], and the most bytes of its kind),
//! and stays there for as long as it lives. What a loading, or a moment over the line, made in the PC's memory was then
//! read over the bus for the rest of the run, with the card half empty again.
//!
//! Such a copy is noted ([`Mark`]). Once a frame, under the submission's lock ([`mover`]): after [`CALM_FRAMES`] frames in
//! a row in which the card had room under the copies' line and the title's streaming was refused nothing, the noted
//! copies read lately are made again on the card, [`PER_FRAME`] bytes a frame at most. The new copy takes the place of the
//! old one in its table and is filled as any new copy is, from title memory at its next use; lists that hold the old one
//! keep it, and it goes once they have run.
//!
//! Only copies no shader ever wrote: title memory then holds every byte of them, so that what is read does not change.
//! One written while it stood in the PC's memory stays there.
// Adapted: see docs/credits.md.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::askwhy::Who;
use crate::shadow::Shadow;

const PER_FRAME: u64 = 64 << 20;
const CALM_FRAMES: u64 = 60;
const UNTRACKED: u64 = 0;
const SPILLED: u64 = 1;
const INELIGIBLE: u64 = u64::MAX;

/// `LEONIDA_PLACE_MOVE`, read once.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_PLACE_MOVE");
        tracing::info!(on, "card memory: copies made in the PC's memory for want of room go to the card later (LEONIDA_PLACE_MOVE)");
        on
    })
}

/// What a copy is to the mover: not looked at, made in the PC's memory for want of room, or that and the frame it was
/// last read in (two on).
pub(crate) struct Mark(AtomicU64);

impl Mark {
    pub(crate) const fn new() -> Self {
        Self(AtomicU64::new(UNTRACKED))
    }

    /// The copy was made in the PC's memory for want of room.
    pub(crate) fn spilled(&mut self) {
        if enabled() {
            *self.0.get_mut() = SPILLED;
        }
    }

    /// `who` reads the copy. (Not for the reads our own copies make of it, nor the structure builder's of a range: those
    /// are no reason to have it on the card.)
    pub(crate) fn asked(&self, who: Who) {
        let state = self.0.load(Relaxed);
        if state == UNTRACKED
            || state == INELIGIBLE
            || matches!(who, Who::CopySource | Who::CopyDest | Who::Fill | Who::RtRange)
        {
            return;
        }
        let now = crate::frame::current() + 2;
        if state < now {
            // A recording thread may declare a write while another is
            // recording a read. INELIGIBLE must remain terminal.
            self.0.fetch_max(now, Relaxed);
        }
    }

    /// Shaders may write the copy: it stays where it is.
    pub(crate) fn wrote(&self) {
        if self.0.load(Relaxed) != UNTRACKED {
            self.0.store(INELIGIBLE, Relaxed);
        }
    }

    /// Another took its place.
    pub(crate) fn promoted(&self) {
        self.0.store(INELIGIBLE, Relaxed);
    }

    fn eligible(&self) -> bool {
        !matches!(self.0.load(Relaxed), UNTRACKED | INELIGIBLE)
    }

    /// Read in frame `frame` or the one before.
    pub(crate) fn recent(&self, frame: u64) -> bool {
        let state = self.0.load(Relaxed);
        state > SPILLED && state != INELIGIBLE && state >= frame + 1
    }
}

static SPILLS: Mutex<Vec<Weak<Shadow>>> = Mutex::new(Vec::new());

/// Copies noted, put on the card and their bytes, since the start.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Called after a copy is stored, with neither table of copies locked.
pub(crate) fn note(copy: &Arc<Shadow>) {
    // A recording thread may already have bound the copy after the table
    // was unlocked. Its frame stamp still identifies an eligible spill.
    if copy.place.eligible() {
        COUNTS[0].fetch_add(1, Relaxed);
        SPILLS.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(copy));
    }
}

/// How many frames in a row the card had room.
#[derive(Default)]
struct Calm {
    last: u64,
    streak: u64,
}

impl Calm {
    /// The bytes that may be moved in frame `frame`: `room`, after enough calm frames; none while `pressed`.
    fn room(&mut self, frame: u64, pressed: bool, room: u64) -> u64 {
        if pressed || room == 0 {
            self.streak = 0;
        } else if self.last != frame {
            self.streak = if self.last.checked_add(1) == Some(frame) { self.streak.saturating_add(1) } else { 1 };
        }
        self.last = frame;
        if self.streak >= CALM_FRAMES { room } else { 0 }
    }
}

/// Moves what may be moved, once a frame. Called under the submission's lock, before anything of the submission is
/// planned.
pub(crate) fn mover() {
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    // (Nothing was ever noted: a card with room.)
    if COUNTS[0].load(Relaxed) == 0 || !enabled() {
        return;
    }
    let frame = crate::frame::current();
    if LAST.swap(frame, Relaxed) == frame {
        return;
    }

    // Sampled also without candidates, once a frame. Copies gone since are
    // let go of while the card is pressed too.
    static CALM: Mutex<Calm> = Mutex::new(Calm { last: 0, streak: 0 });
    static REFUSED: AtomicU64 = AtomicU64::new(0);
    let refused = crate::pager::budget_refusals();
    let pressed = REFUSED.swap(refused, Relaxed) != refused;
    let headroom =
        CALM.lock().unwrap_or_else(|e| e.into_inner()).room(frame, pressed, super::placement_room());
    let candidates: Vec<_> = {
        let mut spills = SPILLS.lock().unwrap_or_else(|e| e.into_inner());
        let mut candidates = Vec::new();
        spills.retain(|weak| {
            let Some(copy) = weak.upgrade() else { return false };
            if copy.place.recent(frame) {
                candidates.push(copy);
                true
            } else {
                copy.place.eligible()
            }
        });
        candidates
    };

    let mut room = headroom.min(PER_FRAME);
    let (mut copies, mut moved) = (0, 0);
    for copy in candidates {
        if room == 0 {
            break;
        }
        let (start, len) = copy.span();
        let bytes = len.next_multiple_of(1 << 16);
        if bytes > room {
            continue;
        }
        if crate::host::flights_write(start as usize, (start + len) as usize) || copy.writes_pending() {
            continue;
        }
        if crate::shadow::place_move(&copy, bytes, frame) {
            room -= bytes;
            moved += bytes;
            copies += 1;
        }
    }
    if copies != 0 {
        COUNTS[1].fetch_add(copies, Relaxed);
        COUNTS[2].fetch_add(moved, Relaxed);
        tracing::debug!(frame, copies, mb = moved >> 20, "card memory: copies put on the card");
    }
}

/// The part of the card budget's line (`super::line`): nothing while no copy was refused the card.
pub(super) fn said() -> String {
    let [noted, moved, bytes] = COUNTS.each_ref().map(|n| n.load(Relaxed));
    if noted == 0 {
        return String::new();
    }
    let waiting = SPILLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|w| w.upgrade().is_some_and(|copy| copy.place.eligible()))
        .count();
    format!(
        "; copies made in the PC's memory for want of room since the start {noted}, {moved} of them put on the card since \
         ({} MB), {waiting} still there (LEONIDA_PLACE_MOVE)",
        bytes >> 20
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_move_only_after_consecutive_calm_frames() {
        let mut calm = Calm::default();
        for frame in 1..60 {
            assert_eq!(calm.room(frame, false, 50), 0);
            assert_eq!(calm.room(frame, false, 50), 0, "twice in a frame counts once");
        }
        assert_eq!(calm.room(60, false, 50), 50);
        // The title's streaming is refused, or the card has no room.
        assert_eq!(calm.room(61, true, 50), 0);
        assert_eq!(calm.room(62, false, 50), 0);
        assert_eq!(calm.room(63, false, 0), 0);
        assert_eq!(calm.streak, 0);
        for frame in 64..123 {
            assert_eq!(calm.room(frame, false, 50), 0);
        }
        // A frame not looked at begins the count again.
        assert_eq!(calm.room(124, false, 50), 0);
        assert_eq!(calm.streak, 1);
    }

    #[test]
    fn only_recent_read_only_bindings_are_candidates() {
        let frame = crate::frame::current();
        let mark = Mark(AtomicU64::new(SPILLED));
        mark.asked(Who::CopySource);
        assert!(!mark.recent(frame));
        mark.asked(Who::Vertex);
        assert!(mark.eligible());
        assert!(mark.recent(frame));
        assert!(mark.recent(frame + 1));
        assert!(!mark.recent(frame + 2));
        mark.wrote();
        mark.asked(Who::Index);
        assert!(!mark.recent(frame));
        assert!(!mark.eligible());
        // A copy that had room is never one, read or written.
        let mark = Mark::new();
        mark.asked(Who::Vertex);
        assert!(!mark.recent(frame) && !mark.eligible());
        mark.wrote();
        assert!(!mark.eligible());
    }
}
