//! Deferred release of the placed buffers' heaps (`LEONIDA_HEAP_DEFER_RELEASE`,
//! off by default).
//!
//! A heap of `crate::heaps` that empties goes back to the system on the
//! thread that gave its last piece back: the thread where the host destroys
//! a buffer, often a list translator or the submission. The driver's
//! destruction of a 128 MiB heap can take that thread tens of
//! milliseconds. With the switch on, the heap is handed to a thread of its
//! own, at below-normal priority, which releases it there.
//!
//! Bounded: at most [`MOST_PENDING`] of heaps wait or are being released at
//! once (a heap counts until its release has returned), and at most
//! [`QUEUE`] batches wait. A heap that does not fit, one handed over while
//! the card's use is at or past its target or the RAM is short
//! (`crate::heaps::ram_short_now`: its memory is wanted back now), or one
//! the thread cannot take (not started, queue full) is released at once,
//! where it was before. Nothing drawn changes: no piece of a heap is in use
//! when it goes, and the heap goes all the same, a moment later.
//!
//! The memory line counts a deferred heap as gone a moment early: its
//! caller (`crate::heaps`, `release`) says `crate::hostmem::heap_of_pieces_gone`
//! before handing it here, so for the time it waits (at most
//! [`MOST_PENDING`]) the line shows up to that much less than the driver
//! still holds.
//!
//! The release thread is never stopped: it sleeps on its queue for the rest
//! of the run, and the heaps still queued at exit go with the process.
//! Adapted from skuza-oss/vodka v0.7.3, GPL-3.0-or-later.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;

use windows::Win32::Graphics::Direct3D12::ID3D12Heap;

/// The most bytes of heaps waiting for, or in, their deferred release.
const MOST_PENDING: u64 = 256 << 20;
/// The most heaps waiting for the release thread.
const QUEUE: usize = 8;

/// Bytes of heaps handed to the release thread and not yet released.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// Since the start: heaps released on the release thread, released at
/// once for the card's pressure, released at once for want of room
/// ([`MOST_PENDING`], the queue, no thread).
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
const DEFERRED: usize = 0;
const PRESSED: usize = 1;
const NO_ROOM: usize = 2;

/// `LEONIDA_HEAP_DEFER_RELEASE`: emptied heaps are released on a thread of
/// their own; off by default, read once.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_HEAP_DEFER_RELEASE");
        if on {
            tracing::info!(
                most_mb = MOST_PENDING >> 20,
                "placed buffers: an emptied heap is released on a thread of its own, at once while the card is past \
                 its target (LEONIDA_HEAP_DEFER_RELEASE)"
            );
        }
        on
    })
}

/// A heap's share of [`PENDING`], given back when dropped: after its release.
struct Reserved<'a> {
    pending: &'a AtomicU64,
    bytes: u64,
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.pending.fetch_sub(self.bytes, Relaxed);
    }
}

/// `bytes` more of `pending`, if the card is not `pressed` and the total
/// stays within [`MOST_PENDING`].
fn reserve(pending: &AtomicU64, bytes: u64, pressed: bool) -> Option<Reserved<'_>> {
    if pressed {
        return None;
    }
    pending
        .fetch_update(Relaxed, Relaxed, |used| used.checked_add(bytes).filter(|&total| total <= MOST_PENDING))
        .ok()?;
    Some(Reserved { pending, bytes })
}

/// Whether the card's use is at or past its target (`figures`) or the RAM
/// is short (`ram_short`, asked only when the card is not; never where
/// `crate::ram` runs, which has its own thread for the PC's heaps: want of RAM
/// is no reason to hold up the thread that let a heap go): an emptied heap goes
/// at once then.
fn pressed(figures: Option<crate::cardmem::Figures>, ram_short: impl FnOnce() -> bool) -> bool {
    figures.is_some_and(|f| f.budget != 0 && f.used >= f.target()) || ram_short()
}

/// A heap and its share of [`PENDING`]: dropped, the heap is released first.
struct Going {
    heap: Option<ID3D12Heap>,
    _reserved: Reserved<'static>,
}

// SAFETY: D3D12 objects are free-threaded; the heap has no piece in use.
unsafe impl Send for Going {}

impl Drop for Going {
    fn drop(&mut self) {
        drop(self.heap.take());
    }
}

/// The release thread's queue; none when the thread could not start.
fn reaper() -> Option<&'static mpsc::SyncSender<Going>> {
    static REAPER: OnceLock<Option<mpsc::SyncSender<Going>>> = OnceLock::new();
    REAPER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Going>(QUEUE);
            std::thread::Builder::new()
                .name("leonida heap release".into())
                .spawn(move || {
                    // SAFETY: lowers this thread's own priority only.
                    unsafe {
                        use windows::Win32::System::Threading::{
                            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                        };
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                    }
                    for going in rx {
                        drop(going);
                        count(DEFERRED);
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

fn count(which: usize) {
    let n = COUNTS[which].fetch_add(1, Relaxed) + 1;
    if crate::perf_flags::worth_saying(n) {
        let [deferred, pressed, no_room] = std::array::from_fn(|i| COUNTS[i].load(Relaxed));
        tracing::info!(
            deferred,
            at_once_pressed = pressed,
            at_once_no_room = no_room,
            pending_mb = PENDING.load(Relaxed) >> 20,
            "placed buffers: emptied heaps released (LEONIDA_HEAP_DEFER_RELEASE)"
        );
    }
}

/// Releases `heap` of `bytes`, emptied and out of its pool: here with the
/// switch off, else on the release thread where the comment above allows.
pub(crate) fn release(heap: ID3D12Heap, bytes: u64) {
    if !on() {
        drop(heap);
        return;
    }
    let is_pressed =
        pressed(crate::cardmem::figures(), || !crate::ram::running() && crate::heaps::ram_short_now());
    let Some(reserved) = reserve(&PENDING, bytes, is_pressed) else {
        drop(heap);
        count(if is_pressed { PRESSED } else { NO_ROOM });
        return;
    };
    let going = Going { heap: Some(heap), _reserved: reserved };
    let sent = reaper().map(|tx| tx.try_send(going));
    if !matches!(sent, Some(Ok(()))) {
        // The batch came back (or never left): dropped here, released now.
        drop(sent);
        count(NO_ROOM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_bytes_stay_within_the_bound_until_each_release_returns() {
        let pending = AtomicU64::new(0);
        let a = reserve(&pending, 128 << 20, false).unwrap();
        let b = reserve(&pending, 128 << 20, false).unwrap();
        assert_eq!(pending.load(Relaxed), 256 << 20);
        assert!(reserve(&pending, 1, false).is_none());
        assert!(reserve(&pending, u64::MAX, false).is_none());
        drop(a);
        assert_eq!(pending.load(Relaxed), 128 << 20);
        let c = reserve(&pending, 64 << 20, false).unwrap();
        drop((b, c));
        assert_eq!(pending.load(Relaxed), 0);
    }

    #[test]
    fn a_card_at_its_target_releases_at_once() {
        let pending = AtomicU64::new(0);
        assert!(reserve(&pending, 1 << 20, true).is_none());
        assert_eq!(pending.load(Relaxed), 0);
        assert!(!pressed(None, || false));
        assert!(pressed(None, || true), "a short RAM releases at once");
    }
}
