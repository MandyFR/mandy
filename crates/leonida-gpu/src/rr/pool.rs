//! The textures of ours that one list of the title's writes and a later one reads: the copies of
//! what the title holds for a moment only ([`super::hit`], [`super::water`]).
//!
//! A list that names a slot holds a share of it until the list is reset, so a slot with the pool's
//! share alone is read and written by nothing on the card, and is taken again. One is made only
//! where a frame finds none free: [`WARM`] of them whatever the card's memory has left, because a
//! frame that finds no slot goes without its guide, and a guide that comes and goes is seen; one
//! more where there is room for it, given back where the card is over its line. A slot of another
//! size or format is never taken, and counts with the others until its last list has gone.
//!
//! The rules are from a GPL-3.0 port (see docs/credits.md).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use crate::host::HostList;

/// What the frames in flight need: made whatever the card's memory has left.
pub(super) const WARM: usize = 3;
/// With the spare one.
#[cfg(test)]
const MOST: usize = WARM + 1;

/// What a slot's textures are made as: their size, and what tells one use of a pool from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kind {
    pub(super) size: [u32; 2],
    pub(super) format: DXGI_FORMAT,
}

pub(super) struct Slot<T> {
    pub(super) kind: Kind,
    pub(super) of: T,
}

/// What the card's memory allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// The bytes asked for.
    Enough,
    /// Not these.
    Short,
    /// Not what is in use either.
    Over,
}

/// [`Room`] for `bytes` more by the frame's figures; without any, there is.
fn room(bytes: u64) -> Room {
    match crate::cardmem::figures() {
        Some(f) if f.used > f.target() => Room::Over,
        Some(f) if f.used.saturating_add(bytes) > f.target() => Room::Short,
        _ => Room::Enough,
    }
}

pub(super) struct Pool<T> {
    slots: Vec<Arc<Slot<T>>>,
}

impl<T> Pool<T> {
    pub(super) const fn new() -> Self {
        Pool { slots: Vec::new() }
    }

    /// Lets go of every slot; the lists that name one keep their own share.
    pub(super) fn clear(&mut self) -> Vec<Arc<Slot<T>>> {
        std::mem::take(&mut self.slots)
    }

    /// A slot of `kind` that nothing names, made with `make` (`bytes` on the card) where there is
    /// none and one more may be. None: the lists still to run hold them all, or it was not made.
    pub(super) fn take(&mut self, kind: Kind, bytes: u64, make: impl FnOnce() -> Option<T>) -> Option<Arc<Slot<T>>> {
        self.take_in(kind, bytes, room, make)
    }

    fn take_in(
        &mut self,
        kind: Kind,
        bytes: u64,
        room: impl Fn(u64) -> Room,
        make: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<Slot<T>>> {
        self.slots.retain(|s| s.kind == kind || Arc::strong_count(s) > 1);
        // (Its kind is asked here again: one of another kind may have come free since.)
        if let Some(at) = self.free(|s| s.kind == kind) {
            let slot = self.slots[at].clone();
            if self.slots.len() > WARM
                && room(0) == Room::Over
                && let Some(spare) = self.free(|_| true)
            {
                self.slots.swap_remove(spare);
            }
            return Some(slot);
        }
        let more = self.slots.len() < WARM || (self.slots.len() == WARM && room(bytes) == Room::Enough);
        let slot = Arc::new(Slot { kind, of: more.then(make)?? });
        self.slots.push(slot.clone());
        Some(slot)
    }

    /// The place of a slot that `fits` and that nothing but the pool names. (`get_mut` sees the
    /// last share go, and what its list did before.)
    fn free(&mut self, fits: impl Fn(&Slot<T>) -> bool) -> Option<usize> {
        self.slots.iter_mut().position(|s| fits(s) && Arc::get_mut(s).is_some())
    }
}

/// Held by a list that writes a slot: runs what it has if the list is given up without having been
/// sent to the card.
struct Lost {
    sent: Arc<AtomicBool>,
    then: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Lost {
    fn drop(&mut self) {
        if !self.sent.load(Relaxed)
            && let Some(then) = self.then.take()
        {
            then();
        }
    }
}

/// `then` runs once `list` is given up, if it was never sent: the slot it was to write still holds
/// what an older frame left there, and must not be read as this frame's.
pub(super) fn if_never_sent(list: &HostList, then: impl FnOnce() + Send + 'static) {
    let sent = Arc::new(AtomicBool::new(false));
    let told = sent.clone();
    list.defer_host(move || told.store(true, Relaxed));
    list.hold(Box::new(Lost { sent, then: Some(Box::new(then)) }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT};

    const HALF: Kind = Kind { size: [854, 480], format: DXGI_FORMAT_R16G16B16A16_FLOAT };

    /// Takes a slot, a new one numbered `next`.
    fn take(pool: &mut Pool<u32>, kind: Kind, room: Room, next: &mut u32) -> Option<Arc<Slot<u32>>> {
        pool.take_in(kind, 1, |_| room, || {
            *next += 1;
            Some(*next)
        })
    }

    #[test]
    fn slots_are_made_one_by_one_and_taken_again_once_free() {
        let (mut pool, mut next) = (Pool::new(), 0);
        for _ in 0..5 {
            // (A frame whose lists have all gone before the next one.)
            assert_eq!(take(&mut pool, HALF, Room::Enough, &mut next).unwrap().of, 1);
        }
        assert_eq!(pool.slots.len(), 1, "one is enough where one frame is in flight");
        let held = take(&mut pool, HALF, Room::Enough, &mut next).unwrap();
        assert_eq!(take(&mut pool, HALF, Room::Enough, &mut next).unwrap().of, 2);
        drop(held);
        assert_eq!(take(&mut pool, HALF, Room::Enough, &mut next).unwrap().of, 1);
        assert_eq!(next, 2);
    }

    #[test]
    fn three_are_made_on_a_full_card_and_a_fourth_only_where_there_is_room() {
        for room in [Room::Short, Room::Over] {
            let (mut pool, mut next) = (Pool::new(), 0);
            let held: Vec<_> = (0..WARM).map(|_| take(&mut pool, HALF, room, &mut next).unwrap()).collect();
            assert!(take(&mut pool, HALF, room, &mut next).is_none(), "{room:?}");
            assert_eq!((held.len(), next), (WARM, WARM as u32));
        }
        let (mut pool, mut next) = (Pool::new(), 0);
        let held: Vec<_> = (0..MOST).map(|_| take(&mut pool, HALF, Room::Enough, &mut next).unwrap()).collect();
        assert!(take(&mut pool, HALF, Room::Enough, &mut next).is_none(), "never a fifth");
        assert_eq!((held.len(), pool.slots.len()), (MOST, MOST));
    }

    #[test]
    fn only_the_spare_goes_when_the_card_is_over_and_never_one_that_is_named() {
        let (mut pool, mut next) = (Pool::new(), 0);
        let mut held: Vec<_> = (0..MOST).map(|_| take(&mut pool, HALF, Room::Enough, &mut next).unwrap()).collect();
        // One is free: it is this frame's, and no other can go.
        held.pop();
        let last = take(&mut pool, HALF, Room::Over, &mut next).unwrap();
        assert_eq!((last.of, pool.slots.len()), (4, MOST));
        // All are free: the spare goes, the three stay however full the card is.
        drop(last);
        held.clear();
        for _ in 0..4 {
            assert!(take(&mut pool, HALF, Room::Over, &mut next).is_some());
            assert_eq!(pool.slots.len(), WARM);
        }
        assert!(take(&mut pool, HALF, Room::Short, &mut next).is_some());
        assert_eq!((pool.slots.len(), next), (WARM, 4));
    }

    #[test]
    fn a_slot_of_another_size_or_format_is_never_taken_and_counts_while_it_is_named() {
        let (mut pool, mut next) = (Pool::new(), 0);
        let old: Vec<_> = (0..WARM).map(|_| take(&mut pool, HALF, Room::Short, &mut next).unwrap()).collect();
        for other in [Kind { size: [1280, 720], ..HALF }, Kind { format: DXGI_FORMAT_R16G16_FLOAT, ..HALF }] {
            assert!(take(&mut pool, other, Room::Short, &mut next).is_none(), "the old ones are still on the card");
        }
        drop(old);
        let new = take(&mut pool, Kind { size: [1280, 720], ..HALF }, Room::Short, &mut next).unwrap();
        assert_eq!((new.of, new.kind.size), (4, [1280, 720]));
        assert_eq!(pool.slots.len(), 1, "the old ones went");
        // A texture that cannot be made leaves the pool as it was.
        assert!(pool.take_in(new.kind, 1, |_| Room::Enough, || None).is_none());
        assert_eq!(pool.slots.len(), 1);
    }

    #[test]
    fn what_a_list_was_to_write_is_forgotten_only_if_it_was_never_sent() {
        for sent in [false, true] {
            let forgotten = Arc::new(AtomicBool::new(false));
            let told = forgotten.clone();
            drop(Lost { sent: Arc::new(AtomicBool::new(sent)), then: Some(Box::new(move || told.store(true, Relaxed))) });
            assert_eq!(forgotten.load(Relaxed), !sent);
        }
    }
}
