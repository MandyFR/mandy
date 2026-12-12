//! Host copies of memory the GPU owns outside the title's alias pool
//! (`crate::shadow`'s owned copies), placed in heaps shared by many.
//!
//! Each such copy was a committed buffer of its own. Making one is a call
//! into the kernel, 1 to 3 ms on an RTX 5060, on the title's render thread
//! that binds the view asking for it. A frame reset made about 210 of them
//! in one frame (190 to 370 ms of the reset's stall), and the world's entry
//! 2,320 (640 ms). Placing a buffer in a heap made already takes
//! microseconds.
//!
//! A copy is placed at the next free offset of the heap made last, and a
//! range is never placed twice: a heap is zeroed when it is made, so a copy
//! starts with zeroed bytes, as a committed buffer did. When a copy does not
//! fit, a new heap is made and the last one is let go here: each placed copy
//! holds its heap (`crate::poolheap::hold`), so a heap goes with the last
//! copy in it, after the card is done with that copy. A copy larger than
//! [`LARGEST`] is committed as before, and so is one whose heap or placement
//! the host refuses.
//!
//! **What heaps keep.** A copy that lives on keeps its whole heap, with the
//! ranges of copies gone before it. So the bytes of the copies alive
//! (`Counts::live`) and of the heaps they keep (`Counts::kept`) are
//! counted, and a heap is made only while the heaps kept, with it, stay
//! within twice the copies alive and [`SLACK`] ([`may_grow`]). Past that a
//! copy is committed on its own until copies are let go. So the heaps
//! kept never pass twice the most bytes of copies alive at once, the slack
//! and the heap being filled; a committed buffer each kept the bytes alive.
//!
//! **Other copies** (`LEONIDA_SHADOW_SLABS`, off by default). The copies of
//! buffer objects in the card's memory and the copies the CPU maps (title
//! buffers, loose windows) of 1 MiB or less are placed the same way, each
//! kind in heaps and counts of its own, at the residency priority their
//! committed buffers had ([`card_copy`], [`shared_copy`]).
//!
//! **Counts.** A placed copy, of any set, is not one of the host's buffers
//! made (`crate::host::MADE`, `crate::made::at`): those count buffers made
//! on their own, each an allocation of the kernel's. Its heap is counted in
//! `crate::hostmem` (`Pool::Copies`), and the `zoom stalls` line counts the
//! card and mapped copies placed and committed (`crate::stallcost`). So
//! with `LEONIDA_SHADOW_SLABS` the buffers made the memory line says fall
//! by the copies placed instead.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, ID3D12Heap,
};

/// The bytes of a heap.
const HEAP: u64 = 16 << 20;
/// The largest copy placed: one heap holds 16 of them at least.
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;

/// The bytes of copies placed and alive, and of the heaps that hold them
/// (with the one placed in now).
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

/// A heap's share of `Counts::kept`, given back when the last copy in it
/// and the heap's turn as the one placed in are over.
struct Book {
    counts: &'static Counts,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.counts.kept.fetch_sub(HEAP, Relaxed);
    }
}

/// A copy's place: kept with the copy, it counts the copy's bytes as alive
/// and its heap as kept until the copy is let go.
pub(crate) struct Placed {
    book: Arc<Book>,
    bytes: u64,
}

impl Drop for Placed {
    fn drop(&mut self) {
        self.book.counts.live.fetch_sub(self.bytes, Relaxed);
    }
}

/// Where in a heap whose next free offset is `next` a buffer of `size`
/// bytes goes (the offset, and the next free one after it); `None` if it
/// does not fit.
fn fit(next: u64, size: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(ALIGN)?;
    let end = at.checked_add(size.checked_next_multiple_of(ALIGN)?)?;
    (end <= HEAP).then_some((at, end))
}

/// Whether one more heap may be made for a copy of `size` bytes, with
/// `live` bytes of copies alive and `kept` bytes of heaps kept.
fn may_grow(live: u64, kept: u64, size: u64) -> bool {
    kept.saturating_add(HEAP)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(SLACK)
}

/// The heap placed in now, and its next free offset.
struct Now<H> {
    heap: H,
    next: u64,
    book: Arc<Book>,
}

/// The heaps copies are placed in, of `H` (a host heap; a stand-in in the
/// tests).
struct Slabs<H> {
    counts: &'static Counts,
    now: Option<Now<H>>,
}

impl<H: Clone> Slabs<H> {
    /// A heap and an offset in it, never placed before, for a buffer of
    /// `size` bytes, made by `make` if the last does not hold it; `None`
    /// for a copy to commit on its own.
    fn place(&mut self, size: u64, make: impl FnOnce() -> Option<H>) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit(n.next, bytes)
        {
            n.next = end;
            counts.live.fetch_add(bytes, Relaxed);
            let placed = Placed {
                book: n.book.clone(),
                bytes,
            };
            return Some((n.heap.clone(), at, placed));
        }
        // The last heap is let go here: the copies in it hold it.
        self.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes) {
            return None;
        }
        let heap = make()?;
        counts.kept.fetch_add(HEAP, Relaxed);
        let book = Arc::new(Book { counts });
        let (at, end) = fit(0, bytes)?;
        counts.live.fetch_add(bytes, Relaxed);
        let placed = Placed {
            book: book.clone(),
            bytes,
        };
        self.now = Some(Now {
            heap: heap.clone(),
            next: end,
            book,
        });
        Some((heap, at, placed))
    }
}

static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs {
    counts: &COUNTS,
    now: None,
});

/// The heaps of `LEONIDA_SHADOW_SLABS` (`crate::perf_flags::shadow_slabs`),
/// each set with its own counts so that one kind of memory never holds the
/// other back: copies of buffer objects in the card's memory
/// ([`card_copy`]), and copies of title buffers and loose windows in the
/// PC's memory the CPU maps ([`shared_copy`]). Adapted from VODKA v0.6.2
/// (GPL-3.0-or-later).
static CARD_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static SHARED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static CARD: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs { counts: &CARD_COUNTS, now: None });
static SHARED: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs { counts: &SHARED_COUNTS, now: None });

/// Which heaps a buffer is placed in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    /// Copies of memory the GPU owns ([`place`]).
    Owned,
    /// Copies of buffer objects (`LEONIDA_SHADOW_SLABS`).
    Card,
    /// Copies the CPU maps (`LEONIDA_SHADOW_SLABS`).
    Shared,
}

/// A heap and an offset in it, never placed before, for a buffer of
/// `size` bytes, and the place to keep with the copy; `None` for a copy to
/// commit on its own.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    SLABS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .place(size, || make(Set::Owned))
}

/// With `LEONIDA_SHADOW_SLABS`, the buffer of a host copy of `size` bytes
/// in the card's memory that shaders may write, as `Host::uav_buffer`
/// makes it but placed in a heap shared with other copies: zeroed (a range
/// never placed before of a heap made zeroed), the same description and
/// state, the heap at the committed buffer's residency priority. `None`
/// without the switch, past [`LARGEST`] or on a refusal: the caller
/// commits it as before.
pub(crate) fn card_copy(size: u64) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, Placed)> {
    if size == 0 || size > LARGEST || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    let (heap, offset, placed) = CARD.lock().unwrap_or_else(|e| e.into_inner()).place(size, || make(Set::Card))?;
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    // The buffer holds its heap: the heap goes after the last buffer in it.
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    crate::host::note_buffer("unordered access", &buffer, size);
    Some((buffer, placed))
}

/// With `LEONIDA_SHADOW_SLABS`, the buffer of a host copy of `size` bytes
/// in the PC's memory, mapped whole, as `Host::shared_buffer` makes it but
/// placed in a heap shared with other copies (custom heap, write-back
/// pages, L0: the same memory; zeroed as [`card_copy`]'s). `None` as there.
pub(crate) fn shared_copy(size: u64) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, *mut u8, Placed)> {
    if size == 0 || size > LARGEST || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    let (heap, offset, placed) = SHARED.lock().unwrap_or_else(|e| e.into_inner()).place(size, || make(Set::Shared))?;
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    let mut data = std::ptr::null_mut();
    // SAFETY: a live buffer in a heap the CPU maps, mapped whole. On a
    // refusal the buffer goes here, and its place with it.
    unsafe { buffer.Map(0, None, Some(&mut data)) }.ok()?;
    if data.is_null() {
        return None;
    }
    crate::host::note_buffer("shared", &buffer, size);
    Some((buffer, data.cast(), placed))
}

/// The properties of a heap of `set`: the card's memory, or for
/// [`Set::Shared`] the PC's memory with write-back pages, as
/// `Host::shared_buffer`'s committed buffers.
fn properties(set: Set) -> D3D12_HEAP_PROPERTIES {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
    };
    match set {
        Set::Owned | Set::Card => D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Set::Shared => D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        },
    }
}

fn make(set: Set) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let counts = match set {
        Set::Owned => &COUNTS,
        Set::Card => &CARD_COUNTS,
        Set::Shared => &SHARED_COUNTS,
    };
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: HEAP,
        Properties: properties(set),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 3] = [const { std::sync::Once::new() }; 3];
        SAID[set as usize].call_once(|| {
            tracing::warn!(error = ?made.err(), ?set, "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    // The priority the committed buffers of the set had (`Host::uav_buffer`,
    // `Host::shared_buffer`); the owned copies' heaps keep the default.
    match set {
        Set::Owned => {}
        Set::Card => {
            crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Elevated);
        }
        Set::Shared => {
            crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Low);
        }
    }
    crate::host::name(&heap, || {
        match set {
            Set::Owned => "host copies of memory the GPU owns",
            Set::Card => "host copies of buffer objects",
            Set::Shared => "host copies the CPU maps",
        }
        .to_owned()
    });
    tracing::debug!(
        ?set,
        live_mb = counts.live.load(Relaxed) >> 20,
        kept_mb = (counts.kept.load(Relaxed) + HEAP) >> 20,
        "host copies: a heap made for copies"
    );
    Some(heap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    /// The shared heaps are the committed shared buffers' memory; each set
    /// has its own counts; nothing is placed without the switch (unset in
    /// tests) or past the largest size.
    #[test]
    fn shadow_sets_match_the_committed_buffers_and_count_apart() {
        use windows::Win32::Graphics::Direct3D12::*;
        let shared = properties(Set::Shared);
        assert_eq!(shared.Type, D3D12_HEAP_TYPE_CUSTOM);
        assert_eq!(shared.CPUPageProperty, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK);
        assert_eq!(shared.MemoryPoolPreference, D3D12_MEMORY_POOL_L0);
        assert_eq!(properties(Set::Card).Type, D3D12_HEAP_TYPE_DEFAULT);
        assert_eq!(properties(Set::Owned).Type, D3D12_HEAP_TYPE_DEFAULT);
        assert!(!std::ptr::eq(&COUNTS, &CARD_COUNTS));
        assert!(!std::ptr::eq(&COUNTS, &SHARED_COUNTS));
        assert!(!std::ptr::eq(&CARD_COUNTS, &SHARED_COUNTS));
        assert!(card_copy(0).is_none());
        assert!(shared_copy(LARGEST + 1).is_none());
        if !crate::perf_flags::shadow_slabs() {
            assert!(card_copy(ALIGN).is_none());
            assert!(shared_copy(ALIGN).is_none());
        }
    }

    /// On a device, with `LEONIDA_SHADOW_SLABS=1` (said skipped without): a
    /// card copy and a mapped copy are placed in the heap their set places
    /// in now, of that set's memory, and each holds that heap
    /// (`crate::poolheap::hold`), so the heap stays with the copy once the
    /// set has let it go; the mapped copy starts zeroed and is written
    /// through its mapping.
    #[test]
    #[ignore = "requires a D3D12 device and LEONIDA_SHADOW_SLABS=1"]
    fn placed_copies_hold_their_heaps_on_a_device() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::core::Interface;
        if !crate::perf_flags::shadow_slabs() {
            eprintln!("skipped: LEONIDA_SHADOW_SLABS is not set");
            return;
        }
        crate::host::host().expect("a D3D12 device");
        let now = |set: &Mutex<Slabs<ID3D12Heap>>| {
            set.lock()
                .unwrap_or_else(|e| e.into_inner())
                .now
                .as_ref()
                .map(|n| n.heap.as_raw())
        };

        let (card, card_placed) = card_copy(ALIGN).expect("a card copy placed");
        let held = crate::poolheap::held_heap(&card).expect("the card copy holds its heap");
        assert_eq!(
            Some(held.as_raw()),
            now(&CARD),
            "the heap held is the one the card copy was placed in"
        );
        // SAFETY: a plain query on a live heap.
        let desc = unsafe { held.GetDesc() };
        assert_eq!(
            (desc.SizeInBytes, desc.Properties.Type),
            (HEAP, D3D12_HEAP_TYPE_DEFAULT)
        );
        drop(held);
        // The set lets its heap go (as when a copy no longer fits): the
        // copy still holds it.
        CARD.lock().unwrap_or_else(|e| e.into_inner()).now = None;
        let held = crate::poolheap::held_heap(&card).expect("the card copy still holds its heap");
        // SAFETY: as above; the heap is alive through the copy's reference.
        assert_eq!(unsafe { held.GetDesc() }.SizeInBytes, HEAP);
        drop((held, card, card_placed));

        let (shared, data, shared_placed) = shared_copy(ALIGN).expect("a mapped copy placed");
        let held = crate::poolheap::held_heap(&shared).expect("the mapped copy holds its heap");
        assert_eq!(
            Some(held.as_raw()),
            now(&SHARED),
            "the heap held is the one the mapped copy was placed in"
        );
        // SAFETY: a plain query on a live heap.
        let props = unsafe { held.GetDesc() }.Properties;
        assert_eq!(
            (
                props.Type,
                props.CPUPageProperty,
                props.MemoryPoolPreference
            ),
            (
                D3D12_HEAP_TYPE_CUSTOM,
                D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                D3D12_MEMORY_POOL_L0
            )
        );
        // SAFETY: the copy's mapping, `ALIGN` bytes, live while the copy is.
        let bytes = unsafe { std::slice::from_raw_parts_mut(data, ALIGN as usize) };
        assert!(bytes.iter().all(|&b| b == 0), "a placed copy starts zeroed");
        bytes.fill(0x5A);
        assert!(bytes.iter().all(|&b| b == 0x5A));
        drop((held, shared, shared_placed));
    }

    #[test]
    fn copies_are_placed_one_after_another_on_64_kib() {
        assert_eq!(fit(0, 1), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN), Some((2 * ALIGN, 3 * ALIGN)));
    }

    #[test]
    fn a_copy_that_does_not_fit_asks_for_a_new_heap() {
        assert_eq!(fit(HEAP - ALIGN, ALIGN), Some((HEAP - ALIGN, HEAP)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN + 1), None);
        assert_eq!(fit(HEAP, 1), None);
        assert_eq!(fit(u64::MAX - 1, ALIGN), None);
    }

    #[test]
    fn the_largest_copy_fits_a_fresh_heap_many_times() {
        const { assert!(LARGEST <= HEAP / 16) };
        assert_eq!(fit(0, LARGEST), Some((0, LARGEST)));
    }

    #[test]
    fn copies_and_heaps_are_counted_until_let_go() {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let a = slabs.place(1, || Some(1)).unwrap();
        let b = slabs.place(ALIGN + 1, || unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (1, 0, 1, ALIGN));
        assert_eq!(
            (c.live.load(Relaxed), c.kept.load(Relaxed)),
            (3 * ALIGN, HEAP)
        );
        assert!(slabs.place(LARGEST + 1, || unreachable!()).is_none());
        drop((a, b));
        assert_eq!(c.live.load(Relaxed), 0);
        // The heap placed in now is still kept.
        assert_eq!(c.kept.load(Relaxed), HEAP);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    /// Places 200,000 copies of 64 KiB, the `n`th let go `life(n)` copies
    /// later (never for `None`), and checks after each that the heaps kept
    /// stay within twice the most copies alive so far, the slack and the
    /// heap being filled. Returns the copies placed, those left to commit,
    /// and the bytes of copies alive and of heaps kept at the end.
    fn churn(life: impl Fn(u32) -> Option<u32>) -> (u32, u32, u64, u64) {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed>> = Default::default();
        let mut forever = Vec::new();
        let (mut placed, mut committed, mut most) = (0, 0, 0);
        for n in 0..200_000u32 {
            alive.remove(&n);
            match slabs.place(ALIGN, || Some(n)) {
                Some((_, _, p)) => {
                    placed += 1;
                    match life(n) {
                        Some(l) => alive.entry(n + l.max(1)).or_default().push(p),
                        None => forever.push(p),
                    }
                }
                None => committed += 1,
            }
            let (live, kept) = (c.live.load(Relaxed), c.kept.load(Relaxed));
            most = most.max(live);
            assert!(
                kept <= 2 * most + SLACK + HEAP,
                "kept {kept} most alive {most} at {n}"
            );
        }
        (
            placed,
            committed,
            c.live.load(Relaxed),
            c.kept.load(Relaxed),
        )
    }

    /// Copies let go after a few hundred others, as a frame's are: all are
    /// placed.
    #[test]
    fn short_lived_copies_are_all_placed() {
        let (placed, committed, _, kept) = churn(|n| Some(200 + n % 300));
        assert_eq!((placed, committed), (200_000, 0));
        // The copies of about two heaps alive at the end.
        assert!(kept <= 3 * HEAP, "kept {kept}");
    }

    /// Lifetimes from one copy to about 100,000, spread: the heaps kept stay
    /// within the bound, and every copy is placed or committed.
    #[test]
    fn staggered_lifetimes_stay_within_the_bound() {
        let (placed, committed, _, _) = churn(|n| Some(n.wrapping_mul(2_654_435_761) % 100_000));
        assert_eq!(placed + committed, 200_000);
    }

    /// One copy in seven kept for good pins every heap: past the bound the
    /// rest are committed on their own, and the heaps kept stay within it.
    #[test]
    fn copies_kept_for_good_fall_back_to_their_own_buffers() {
        let (placed, committed, _, _) = churn(|n| (n % 7 != 0).then_some(300));
        assert!(
            placed > 0 && committed > 0,
            "placed {placed} committed {committed}"
        );
    }
}
