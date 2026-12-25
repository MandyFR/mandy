//! The buffers a request reads its source into and inflates its first stage
//! into, used again by the worker's next request (`LEONIDA_DSTORAGE_SCRATCH`,
//! on by default; with `0` each request makes its own, zeroed). A worker keeps one of
//! each, [`RETAIN_CAP`] bytes together at most. Only the part a request asked
//! for is shown to it, and a read that does not fill it fails the request.
//! Source: `docs/credits.md`.

use std::cell::RefCell;
use std::collections::TryReserveError;
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;

/// `LEONIDA_DSTORAGE_SCRATCH`, read once.
fn pooled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test)
        || *ON.get_or_init(|| {
            let on = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_SCRATCH");
            if on {
                tracing::info!("dstorage: read and inflate buffers are used again (LEONIDA_DSTORAGE_SCRATCH)");
            }
            on
        })
}

pub(super) const RETAIN_CAP: usize = 8 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Read,
    Intermediate,
}

const MIB: usize = 1 << 20;

struct Pool {
    idle: [Vec<u8>; 2],
    live: usize,
    streak: Option<(Slot, usize, u8)>,
}

thread_local! {
    static POOL: RefCell<Pool> = const { RefCell::new(Pool {
        idle: [Vec::new(), Vec::new()],
        live: 0,
        streak: None,
    }) };
}

/// A request owns its bytes until its last use, including on decoder replay.
/// The vector keeps its initialized high-water mark. Only the current prefix
/// is visible, and file reads must fill it completely before it can be used.
pub(super) struct Scratch {
    bytes: Vec<u8>,
    len: usize,
    slot: Slot,
    /// From the pool, and so given back to it.
    pooled: bool,
    // The live-borrow count belongs to the thread that issued this buffer.
    _local: std::marker::PhantomData<*mut ()>,
}

impl Scratch {
    pub(super) fn read(len: usize) -> Result<Self, TryReserveError> {
        Self::take(Slot::Read, len)
    }

    pub(super) fn intermediate(len: usize) -> Result<Self, TryReserveError> {
        Self::take(Slot::Intermediate, len)
    }

    fn take(slot: Slot, len: usize) -> Result<Self, TryReserveError> {
        if !pooled() {
            // (Zeroed by the allocator, as before: fresh pages cost nothing.)
            return Ok(Self { bytes: vec![0; len], len, slot, pooled: false, _local: std::marker::PhantomData });
        }
        Self::take_or_release(slot, len, Vec::try_reserve_exact, super::release_caches)
    }

    /// [`Self::take_with`], and once more where it finds no memory: after
    /// the thread's idle buffers and what `release` gives back are gone. A
    /// second failure is the request's, as the first was.
    fn take_or_release(
        slot: Slot,
        len: usize,
        mut reserve: impl FnMut(&mut Vec<u8>, usize) -> Result<(), TryReserveError>,
        release: impl FnOnce(),
    ) -> Result<Self, TryReserveError> {
        Self::take_with(slot, len, &mut reserve).or_else(|_| {
            drop(POOL.with_borrow_mut(|pool| std::mem::take(&mut pool.idle)));
            release();
            Self::take_with(slot, len, reserve)
        })
    }

    fn take_with(
        slot: Slot,
        len: usize,
        reserve: impl FnOnce(&mut Vec<u8>, usize) -> Result<(), TryReserveError>,
    ) -> Result<Self, TryReserveError> {
        let mut bytes = POOL.with_borrow_mut(|pool| {
            let previous = pool.streak.take();
            pool.live += 1;
            if !(1..=RETAIN_CAP).contains(&len) {
                return Vec::new();
            }
            let index = slot as usize;
            let other = 1 - index;
            if len + pool.idle[other].capacity() <= RETAIN_CAP {
                return std::mem::take(&mut pool.idle[index]);
            }
            // A previous two-stage decode may occupy the entire allowance.
            if slot == Slot::Read && pool.idle[other].len() >= len {
                return std::mem::take(&mut pool.idle[other]);
            }
            // Nested stages interrupt the streak, even if dropped out of order.
            if pool.live == 1 {
                let mib = len.div_ceil(MIB);
                let count = match previous {
                    Some((s, size, n)) if s == slot && size == mib => n + 1,
                    _ => 1,
                };
                pool.streak = Some((slot, mib, count));
            }
            Vec::new()
        });
        if bytes.len() < len {
            let extra = len - bytes.len();
            if let Err(error) = reserve(&mut bytes, extra) {
                POOL.with_borrow_mut(|pool| {
                    pool.live -= 1;
                    pool.streak = None;
                });
                return Err(error);
            }
            bytes.resize(len, 0);
        }
        Ok(Self { bytes, len, slot, pooled: true, _local: std::marker::PhantomData })
    }

    pub(super) fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl Deref for Scratch {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.len]
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.pooled {
            return;
        }
        let cap = self.bytes.capacity();
        let _ = POOL.try_with(|cell| {
            let Ok(mut pool) = cell.try_borrow_mut() else {
                return;
            };
            pool.live -= 1;
            if !(1..=RETAIN_CAP).contains(&cap) {
                pool.streak = None;
                return;
            }
            let slot = self.slot as usize;
            if pool.live == 0 && matches!(pool.streak, Some((_, _, 3))) {
                pool.streak = None;
                // A conflict always allocated a fresh vector. Its initialized
                // length still holds the original request after truncate().
                if pool.idle[slot].capacity() < self.bytes.len() {
                    pool.idle[1 - slot] = Vec::new();
                    pool.idle[slot] = std::mem::take(&mut self.bytes);
                    return;
                }
            }
            if cap > pool.idle[slot].capacity() && cap + pool.idle[1 - slot].capacity() <= RETAIN_CAP {
                pool.idle[slot] = std::mem::take(&mut self.bytes);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_memory_gives_back_the_caches_and_tries_once_more() {
        for second in [true, false] {
            let mut source = Scratch::read(16).unwrap();
            source.fill(42);
            let (mut tries, mut releases) = (0, 0);
            let taken = Scratch::take_or_release(
                Slot::Intermediate,
                RETAIN_CAP + 1,
                |v, extra| {
                    tries += 1;
                    v.try_reserve_exact(if second && tries == 2 { extra } else { usize::MAX })
                },
                || releases += 1,
            );
            assert_eq!((taken.is_ok(), tries, releases), (second, 2, 1));
            assert_eq!(&*source, &[42; 16], "the source under way is left alone");
            drop(taken);
            POOL.with_borrow(|pool| assert_eq!(pool.live, 1));
            drop(source);
            POOL.with_borrow(|pool| assert_eq!(pool.live, 0));
        }
        // With memory there: nothing is given back.
        assert!(Scratch::take_or_release(Slot::Read, 16, Vec::try_reserve_exact, || panic!("not asked for")).is_ok());
    }

    #[test]
    fn simultaneous_stages_expose_only_their_prefix_and_reuse_initialized_bytes() {
        let mut source = Scratch::read(8192).unwrap();
        source.fill(0x2a);
        let mut packed = Scratch::intermediate(16384).unwrap();
        packed.fill(0x7a);
        packed.truncate(12);
        assert_eq!(&*packed, &[0x7a; 12]);
        assert_eq!(&*source, &[0x2a; 8192]);
        let addresses = (source.as_ptr(), packed.as_ptr());
        drop((source, packed));
        let source = Scratch::read(4).unwrap();
        let packed = Scratch::intermediate(512).unwrap();
        assert_eq!((source.as_ptr(), packed.as_ptr()), addresses);
        assert_eq!(&*source, &[0x2a; 4]);
        assert_eq!(&*packed, &[0x7a; 512]);
    }

    fn warm_pair() {
        drop(Scratch::read(4 * MIB).unwrap());
        drop(Scratch::intermediate(4 * MIB).unwrap());
        assert_eq!(capacities(), [4 * MIB; 2]);
    }

    fn capacities() -> [usize; 2] {
        POOL.with_borrow(|pool| {
            let caps = pool.idle.each_ref().map(Vec::capacity);
            assert!(caps.iter().sum::<usize>() <= RETAIN_CAP);
            caps
        })
    }

    #[test]
    fn third_conflict_replaces_the_idle_pair_and_reuses_the_initialized_prefix() {
        warm_pair();
        let mut allocations = 0;
        for i in 0..6 {
            let mut read = Scratch::take_with(Slot::Read, 5 * MIB, |v, extra| {
                allocations += 1;
                v.try_reserve_exact(extra)
            }).unwrap();
            if i == 2 {
                read[5 * MIB - 1] = 42;
                read.truncate(7);
            } else if i > 2 {
                assert_eq!(read[5 * MIB - 1], 42);
            }
            drop(read);
            assert_eq!(capacities(), if i < 2 { [4 * MIB; 2] } else { [5 * MIB, 0] });
        }
        assert_eq!(allocations, 3);
    }

    #[test]
    fn reuse_outliers_failed_reserve_and_nested_borrows_interrupt_conflicts() {
        warm_pair();
        for _ in 0..4 {
            drop(Scratch::read(5 * MIB).unwrap());
            drop(Scratch::read(4 * MIB).unwrap());
        }
        let twice = || {
            for _ in 0..2 {
                drop(Scratch::read(5 * MIB).unwrap());
                assert_eq!(capacities(), [4 * MIB; 2]);
            }
        };
        twice();
        drop(Scratch::read(RETAIN_CAP + 1).unwrap());
        twice();
        assert!(Scratch::take_with(Slot::Read, 5 * MIB, |v, _| v.try_reserve_exact(usize::MAX)).is_err());
        twice();
        // Even a retainable request may receive an over-cap allocation.
        let oversized = Scratch::take_with(Slot::Read, 5 * MIB, |v, _| {
            v.try_reserve_exact(RETAIN_CAP + 1)
        }).unwrap();
        drop(oversized);
        twice();
        let third = Scratch::read(5 * MIB).unwrap();
        let live = Scratch::read(1).unwrap();
        drop(third);
        assert_eq!(capacities(), [0, 4 * MIB]);
        drop(live);
        assert_eq!(capacities(), [4 * MIB; 2]);
        POOL.with_borrow(|pool| assert!(pool.live == 0 && pool.streak.is_none()));
    }

    #[test]
    fn streak_requires_the_same_slot_and_rounded_size() {
        warm_pair();
        for (slot, len) in [
            (Slot::Read, 5 * MIB), (Slot::Read, 5 * MIB),
            (Slot::Intermediate, 5 * MIB), (Slot::Intermediate, 5 * MIB),
            (Slot::Intermediate, 5 * MIB + 1), (Slot::Intermediate, 6 * MIB - 1),
        ] {
            drop(Scratch::take(slot, len).unwrap());
            assert_eq!(capacities(), [4 * MIB; 2]);
        }
        drop(Scratch::intermediate(6 * MIB).unwrap());
        assert_eq!(capacities(), [0, 6 * MIB]);
    }

    #[test]
    fn a_large_idle_intermediate_becomes_the_read_buffer() {
        let packed = Scratch::intermediate(RETAIN_CAP).unwrap();
        let at = packed.as_ptr();
        drop(packed);
        for _ in 0..3 {
            let source = Scratch::read(1 << 20).unwrap();
            assert_eq!(source.as_ptr(), at);
            assert_eq!(source.len(), 1 << 20);
        }
        POOL.with_borrow(|pool| assert_eq!(pool.idle.iter().map(Vec::capacity).sum::<usize>(), RETAIN_CAP));
    }

    #[test]
    fn two_stages_share_one_retention_limit_and_outliers_leave_warm_storage_intact() {
        let source = Scratch::read(RETAIN_CAP / 2).unwrap();
        let at = source.as_ptr();
        drop(source);
        drop(Scratch::intermediate(RETAIN_CAP / 2).unwrap());
        drop(Scratch::read(RETAIN_CAP / 2 + 1).unwrap());
        drop(Scratch::intermediate(RETAIN_CAP / 2 + 1).unwrap());
        drop(Scratch::read(RETAIN_CAP + 1).unwrap());
        POOL.with_borrow(|pool| {
            assert!(pool.idle.iter().map(Vec::capacity).sum::<usize>() <= RETAIN_CAP)
        });
        assert_eq!(Scratch::read(1).unwrap().as_ptr(), at);
    }
}
