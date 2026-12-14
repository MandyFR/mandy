//! The lists' constant buffers on the card (`HostList::card_constants`).
//!
//! A host list copies constants on the card into a device-local buffer of
//! [`BLOCK`] bytes of `Pool::Bind`, taken at its first such copy. Without the
//! reserve (`LEONIDA_CONST_POOL` unset, the default) the list keeps that
//! buffer for its whole life, idle or not: up to 1,024 idle lists
//! (`crate::list`'s `IDLE_MOST`) each pin one. With it, the buffer goes back
//! to one reserve shared by every list once the list's submissions have run
//! (`HostList::clear`, the moment the list already starts its buffer over
//! from byte 0), and the next list that needs one takes it from there. The
//! reserve keeps at most [`SPARE_MOST`] bytes; the buffers past that are
//! released. A buffer is the same size and filled at the same offsets either
//! way: the shaders read the same bytes.
//!
//! The counts ([`report`]) say how many buffers live, how many lists hold
//! one, and how many lists have taken one in their life: without the reserve
//! the last two are equal, and that is what the old way pins.

// Adapted from skuza-oss/vodka v0.7.2 (CardConstPool), GPL-3.0-or-later.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// The bytes of one list's constant buffer on the card.
pub(crate) const BLOCK: u64 = 1 << 20;

/// The most bytes of buffers the reserve keeps while no list holds them.
pub(crate) const SPARE_MOST: u64 = 32 << 20;

/// Buffers alive (made and not released), wherever they are.
static ALIVE: AtomicU64 = AtomicU64::new(0);
/// Of them, in the reserve.
static SPARE: AtomicU64 = AtomicU64::new(0);
/// Live lists that have taken a buffer at least once in their life.
static TOOK: AtomicU64 = AtomicU64::new(0);
/// Since the start: buffers made, taken from the reserve, released for the
/// reserve's cap.
static MADE: AtomicU64 = AtomicU64::new(0);
static REUSED: AtomicU64 = AtomicU64::new(0);
static FREED: AtomicU64 = AtomicU64::new(0);

/// The reserve: buffers no list holds, the last given back first out.
/// Generic so that its rule is tested without a device.
pub(crate) struct Reserve<T> {
    free: Vec<T>,
    most: usize,
}

impl<T> Reserve<T> {
    pub(crate) const fn new(most: usize) -> Self {
        Reserve { free: Vec::new(), most }
    }

    /// A buffer of the reserve, if it has one.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.free.pop()
    }

    /// Keeps `block`, or gives it back when the reserve is full: the caller
    /// releases it then, out of the reserve's lock.
    pub(crate) fn give(&mut self, block: T) -> Option<T> {
        if self.free.len() >= self.most {
            return Some(block);
        }
        self.free.push(block);
        None
    }

    pub(crate) fn len(&self) -> usize {
        self.free.len()
    }
}

static RESERVE: Mutex<Reserve<Block>> = Mutex::new(Reserve::new((SPARE_MOST / BLOCK) as usize));

/// A buffer of [`BLOCK`] bytes, counted in [`ALIVE`] while it lives.
pub(crate) struct Block(ID3D12Resource);

impl Block {
    fn made(buffer: ID3D12Resource) -> Block {
        ALIVE.fetch_add(1, Ordering::Relaxed);
        MADE.fetch_add(1, Ordering::Relaxed);
        Block(buffer)
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        ALIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One host list's constants on the card: its buffer, the bytes used in it,
/// and whether the buffer is in the constant buffer state (it decays to the
/// common state when a submission has run).
#[derive(Default)]
pub(crate) struct ListConstants {
    block: Option<Block>,
    pub(crate) used: u64,
    pub(crate) readable: bool,
    /// The list took a buffer once in its life (counted in [`TOOK`]).
    took: bool,
}

impl ListConstants {
    /// The list's buffer: the one it holds, or one from the reserve (with
    /// it on), or one `make` makes. `None` when none could be made.
    pub(crate) fn buffer(&mut self, make: impl FnOnce() -> Option<ID3D12Resource>) -> Option<&ID3D12Resource> {
        if self.block.is_none() {
            let spare = if crate::perf_flags::const_pool() { take_spare() } else { None };
            let block = match spare {
                Some(block) => block,
                None => Block::made(make()?),
            };
            // Taken after the last list's submissions ran (`Self::ran`):
            // decayed to the common state, and none of its bytes used.
            (self.used, self.readable) = (0, false);
            self.block = Some(block);
            if !self.took {
                self.took = true;
                TOOK.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.block.as_ref().map(|b| &b.0)
    }

    /// Every submission of the list has run: the buffer is free, and in the
    /// common state again. With the reserve on it goes back there.
    pub(crate) fn ran(&mut self) {
        (self.used, self.readable) = (0, false);
        if crate::perf_flags::const_pool()
            && let Some(block) = self.block.take()
        {
            give_spare(block);
        }
        tick();
    }
}

impl Drop for ListConstants {
    fn drop(&mut self) {
        // The list's buffer, if it holds one, is released with it as before
        // the reserve: a list dropped is not known to have run here.
        if self.took {
            TOOK.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn take_spare() -> Option<Block> {
    let block = RESERVE.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    SPARE.fetch_sub(1, Ordering::Relaxed);
    REUSED.fetch_add(1, Ordering::Relaxed);
    Some(block)
}

fn give_spare(block: Block) {
    let over = RESERVE.lock().unwrap_or_else(|e| e.into_inner()).give(block);
    match over {
        // Released here, out of the lock.
        Some(block) => {
            FREED.fetch_add(1, Ordering::Relaxed);
            drop(block);
        }
        None => {
            SPARE.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The counts, as [`report`] says them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Buffers alive, of them in the reserve, the rest held by lists.
    pub(crate) alive: u64,
    pub(crate) spare: u64,
    /// Live lists that took a buffer once: what one buffer a list for its
    /// whole life would hold.
    pub(crate) took: u64,
    pub(crate) made: u64,
    pub(crate) reused: u64,
    pub(crate) freed: u64,
}

impl Counts {
    pub(crate) fn now() -> Counts {
        Counts {
            alive: ALIVE.load(Ordering::Relaxed),
            spare: SPARE.load(Ordering::Relaxed),
            took: TOOK.load(Ordering::Relaxed),
            made: MADE.load(Ordering::Relaxed),
            reused: REUSED.load(Ordering::Relaxed),
            freed: FREED.load(Ordering::Relaxed),
        }
    }

    /// The MiB of `Pool::Bind` the reserve saves against one buffer a list
    /// for its life (0 without the reserve: the two are the same).
    pub(crate) fn saved_mib(&self) -> u64 {
        self.took.saturating_sub(self.alive) * (BLOCK >> 20)
    }

    pub(crate) fn line(&self, on: bool) -> String {
        format!(
            "list constants on the card (reserve {}): {} buffers of {} MiB alive, {} held by lists, {} in reserve; \
             {} lists took one; {} MiB of Bind saved; made {}, reused {}, freed {}",
            if on { "on" } else { "off" },
            self.alive,
            BLOCK >> 20,
            self.alive.saturating_sub(self.spare),
            self.spare,
            self.took,
            self.saved_mib(),
            self.made,
            self.reused,
            self.freed,
        )
    }
}

/// Calls of [`tick`], and the second of the next report since the first.
static TICKS: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(0);
/// How often the report line is written.
const EVERY_S: u64 = 30;

/// Once in a while (lists' resets), the report line every [`EVERY_S`]
/// seconds at most.
fn tick() {
    if !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(1024) {
        return;
    }
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let next = NEXT.load(Ordering::Relaxed);
    if now < next || NEXT.compare_exchange(next, now + EVERY_S, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    report();
}

/// The line of the counts, at info.
pub(crate) fn report() {
    tracing::info!("{}", Counts::now().line(crate::perf_flags::const_pool()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reserve_keeps_up_to_its_cap_and_hands_back_the_last_first() {
        let mut reserve: Reserve<u32> = Reserve::new(2);
        assert_eq!(reserve.take(), None);
        assert_eq!(reserve.give(1), None);
        assert_eq!(reserve.give(2), None);
        // Past the cap: the caller gets it back to release.
        assert_eq!(reserve.give(3), Some(3));
        assert_eq!(reserve.len(), 2);
        assert_eq!(reserve.take(), Some(2));
        assert_eq!(reserve.take(), Some(1));
        assert_eq!(reserve.take(), None);
    }

    #[test]
    fn the_cap_is_32_blocks_of_1_mib() {
        assert_eq!(BLOCK, 1 << 20);
        assert_eq!(SPARE_MOST / BLOCK, 32);
    }

    #[test]
    fn the_saving_is_what_lists_took_less_what_lives() {
        let c = Counts { alive: 40, spare: 30, took: 700, made: 40, reused: 9000, freed: 5 };
        assert_eq!(c.saved_mib(), 660);
        let line = c.line(true);
        assert!(line.contains("40 buffers of 1 MiB alive, 10 held by lists, 30 in reserve"), "{line}");
        assert!(line.contains("700 lists took one; 660 MiB of Bind saved"), "{line}");
        // Without the reserve every list keeps its own: nothing saved.
        let off = Counts { alive: 700, spare: 0, took: 700, made: 700, reused: 0, freed: 0 };
        assert_eq!(off.saved_mib(), 0);
    }
}
