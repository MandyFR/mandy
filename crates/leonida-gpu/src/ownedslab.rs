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
//! A copy is placed at the next free offset of the heap made last: a heap
//! is zeroed when it is made, so a copy starts with zeroed bytes, as a
//! committed buffer did. When a copy does not fit, a new heap is made and
//! the last one is let go here: each placed copy holds its heap (its
//! [`Placed`], and `crate::poolheap::hold`), so a heap goes with the last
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
//! **Ranges placed again** (`LEONIDA_SHADOW_SLAB_REUSE`, on by default; `0`
//! turns it off). Without it a range is never placed twice, and in play a
//! few copies that live on among many that come and go pin every heap: on
//! a 4070 Laptop the heaps kept reached the limit about two minutes after
//! the world's entry, and from then on most copies were committed again,
//! about 1.7 ms each on the render thread instead of 0.04. With it, the
//! range of a copy of the PC's memory ([`shared_copy`]) or of a buffer
//! object's copy in the card's memory ([`card_copy`]) is kept as private
//! data of the copy's buffer ([`Return`]): when the host destroys the
//! buffer (every holder retires it first, as for a committed buffer), the
//! range goes to `crate::host::retire`, then back to its heap, merged with
//! the free ranges beside it. A copy that does not fit the last heap takes
//! a free range of a heap kept before a new heap is made. The CPU maps the
//! shared heaps, so a range placed again there is zeroed through the
//! mapping before the copy is handed out. A buffer object's copy placed
//! again in the card's memory ([`card_copy`]) is not zeroed here: its
//! first upload, queued before any list can find the copy, sends the whole
//! range with its tail past the object zeroed, and a copy whose first
//! upload finds no upload memory is made again in a fresh range
//! (`crate::shadow`), so the card never reads another copy's bytes. One
//! placed again in card memory the CPU maps ([`mapped_copy`], below) is
//! zeroed here, through its mapping, past the bytes its first upload
//! writes in place: that upload cuts no upload memory, so it is never left
//! out. The copies of memory the GPU owns placed in heaps of their own
//! ([`place`]) are not placed again.
//!
//! **Other copies** (`LEONIDA_SHADOW_SLABS`, on by default; `0` turns it off). The copies of
//! buffer objects in the card's memory and the copies the CPU maps (title
//! buffers, loose windows) of 1 MiB or less are placed the same way, each
//! kind in heaps and counts of its own, at the residency priority their
//! committed buffers had ([`card_copy`], [`shared_copy`]).
//!
//! **Copies written in place** (`LEONIDA_HOSTCOPY_INPLACE`, on by default;
//! with `LEONIDA_SHADOW_SLABS`). A fourth set of heaps, in card memory the
//! CPU maps (`GPU_UPLOAD`), with counts of its own, holds the copies of 1
//! MiB or less that `crate::shadow` writes in place ([`mapped_copy`]): here
//! two kinds share the heaps, buffer objects' copies and taken buffers',
//! each made by the creation call it has elsewhere. A taken buffer's copy
//! takes a fresh range only (it has no first upload to count on); the
//! range it leaves comes back like any other of the set and may be placed
//! again by a buffer object's copy, zeroed as said above.
//!
//! **On 4 KiB** (`LEONIDA_TIGHT_COPIES`, on by default on a small card,
//! `crate::cardmem::small_for_heaps`: a discrete one of 2 to 8.5 GiB). D3D12
//! places a buffer on 64 KiB and gives it whole 64 KiB, and nearly every copy
//! here is of a few KiB: 5,900 of them took 370 MB of an 8 GB card. With the
//! switch the copies in the card's memory of these heaps lie on [`FINE`]
//! instead, [`width`] bytes each. The copies of the PC's memory
//! ([`shared_copy`]) stay on 64 KiB. Two ways, the first the host has ([`Fine`]):
//! - **tight**: a runtime and a driver with tight alignment ([`takes_tight`]) place a
//!   buffer there itself, of its width;
//! - **lines**: elsewhere a copy's buffer is placed on a 64 KiB line at or below its
//!   range and ends with it: the copy begins [`Placed::lead`] bytes into its buffer
//!   ([`seat`]), and the copies before it on that line show in it too, below its lead,
//!   where none of its views begins. Buffers placed over the same bytes of one heap are
//!   what the fed graphics heap has on every card (`crate::shadow`'s `on_element`): the
//!   host is taken to read and write a buffer's bytes where they lie. The lead is a
//!   multiple of 12 KiB, so that a view of 12-byte elements is on one as before.
//!
//! What a shader reads past a copy's last byte stays as it was: a copy on 64 KiB
//! has zeros to the end of its last 64 KiB, one on 4 KiB has [`TAIL`] bytes of
//! them at least, or as many as it had where that is less. A view ends there and
//! gives zeros past it, as before. Only a root view, which has no end, read more
//! than 4 KiB past the title's buffer finds the next copy's bytes where it found
//! zeros. The range of a copy placed again is zeroed or written whole, its tail
//! with it, as on 64 KiB.
//!
//! **Who waits for a heap** (`LEONIDA_SLAB_MAKE_APART`, on by default; `0`: as
//! before). Making a heap is a call into the driver and the kernel, and was made
//! under the lock every placement of its set takes: each thread that wanted any
//! copy of the set waited for it. Now one thread makes it with that lock let go
//! ([`Heaps`]): a smaller copy still goes in the last heap's end or in a free range
//! meanwhile, and only those that need the new heap wait, and share it.
//! And the last heap nearly full ([`AHEAD`]), the next one is made on a thread of
//! its own (`LEONIDA_SLAB_HEAP_AHEAD`, on by default; `0`: made by the thread that
//! needs it), one at a time, within the same limit, and in the card's memory only
//! while the card has room.
//!
//! **Counts** ([`counts_line`], on the `zoom stalls` line): per set, the
//! copies placed in a fresh range, placed again, and left to commit, and
//! the refusals by reason: past [`LARGEST`], at the limit of [`may_grow`],
//! or refused by the host. And [`line`], once a minute: what the copies placed
//! here hold, take, and would take on 64 and on 4 KiB, with the switch or not.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::core::Interface as _;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_STATE_COMMON, ID3D12Device, ID3D12Heap, ID3D12Resource,
};

/// The bytes of a heap.
const HEAP: u64 = 16 << 20;
/// The largest copy placed: one heap holds 16 of them at least.
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// The same with `LEONIDA_TIGHT_COPIES`. The runtime asks for 256 bytes at most;
/// whole pages leave an offset in a copy on every alignment a view, a raw read or a
/// root constant view asks of it.
const FINE: u64 = 4 << 10;
/// The zeros kept behind a copy's last byte on [`FINE`] (the module's notes).
const TAIL: u64 = 4 << 10;
/// The room left in the last heap from which on the next is made ahead ([`Heaps::ahead`]).
const AHEAD: u64 = 4 << 20;
/// Where the first range of a heap begins with [`Fine::Lines`]: from there on every one
/// has a line for its buffer ([`seat`]).
const FIRST_LINE: u64 = 2 * ALIGN;

// Names of d3d12.h of the Agility SDK 1.618 and later, which the `windows` crate
// does not have.
/// `D3D12_RESOURCE_FLAG_USE_TIGHT_ALIGNMENT`.
const USE_TIGHT_ALIGNMENT: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(0x400);
/// `D3D12_FEATURE_D3D12_TIGHT_ALIGNMENT`: answered with one
/// `D3D12_TIGHT_ALIGNMENT_TIER`, of which 1 is for buffers.
const FEATURE_TIGHT_ALIGNMENT: D3D12_FEATURE = D3D12_FEATURE(54);

/// How the copies on the card are placed (the module's notes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fine {
    /// On 64 KiB.
    Off,
    Tight,
    Lines,
}

/// `LEONIDA_TIGHT_COPIES`: `lines` where that way is asked for; else, on, tight where the
/// host `takes` it. Not set, on where the card is `small`.
fn fine_of(asked: Option<&str>, small: impl Fn() -> bool, takes: impl FnOnce() -> bool) -> Fine {
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => Fine::Off,
        None | Some("") if !small() => Fine::Off,
        Some("lines") => Fine::Lines,
        _ if takes() => Fine::Tight,
        _ => Fine::Lines,
    }
}

/// Read once, so that the bytes a copy was counted with are those it is taken out with.
fn fine() -> Fine {
    static WAY: OnceLock<Fine> = OnceLock::new();
    *WAY.get_or_init(|| {
        let asked = std::env::var("LEONIDA_TIGHT_COPIES").ok();
        let mut takes = None;
        // (The host first: before it is made its card is not known.)
        let small = || crate::host::host().is_some() && crate::cardmem::small_for_heaps(crate::cardmem::host_card());
        let fine = fine_of(asked.as_deref(), small, || {
            let mapped = |host: &crate::host::Host| host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload);
            *takes.insert(crate::host::host().is_some_and(|host| takes_tight(&host.device, mapped(host))))
        });
        if fine != Fine::Off {
            tracing::info!(
                way = ?fine,
                source = if asked.is_some_and(|v| !v.trim().is_empty()) { "set" } else { "small card" },
                tight_alignment = ?takes,
                "small copies of title memory on the card: on 4 KiB in place of 64 (LEONIDA_TIGHT_COPIES; tight_alignment: what \
                 the Direct3D runtime loaded here and the driver answer, not asked for with `lines`)"
            );
        }
        fine
    })
}

/// Whether `device` has tight alignment for buffers, and places one so in a heap
/// of the card's memory, and with `mapped` in one the CPU maps (the
/// specification does not name that heap type): tried once each.
fn takes_tight(device: &ID3D12Device, mapped: bool) -> bool {
    let mut tier = 0i32;
    // SAFETY: a plain query into a value of the size the feature asks for; a
    // runtime that does not know the feature refuses it.
    let asked = unsafe { device.CheckFeatureSupport(FEATURE_TIGHT_ALIGNMENT, (&raw mut tier).cast(), size_of_val(&tier) as u32) };
    if asked.is_err() || tier < 1 {
        return false;
    }
    let desc = |size: u64| {
        let mut desc = crate::poolheap::buffer_desc(size);
        desc.Flags |= USE_TIGHT_ALIGNMENT;
        desc
    };
    let sized = [2 * FINE, 3 * FINE, ALIGN + FINE, LARGEST].into_iter().all(|size| {
        // SAFETY: a plain query on a live device.
        let info = unsafe { device.GetResourceAllocationInfo(0, &[desc(size)]) };
        info.SizeInBytes <= size && info.Alignment <= FINE
    });
    let placed = |kind: D3D12_HEAP_TYPE| {
        let heap = D3D12_HEAP_DESC {
            SizeInBytes: ALIGN,
            Properties: D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        let (mut made, mut buffer): (Option<ID3D12Heap>, Option<ID3D12Resource>) = (None, None);
        // SAFETY: plain creations; the buffer goes before its heap, and nothing
        // on the card had it.
        unsafe {
            device.CreateHeap(&heap, &mut made).is_ok()
                && made.as_ref().is_some_and(|heap| {
                    device
                        .CreatePlacedResource(heap, FINE, &desc(2 * FINE), D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)
                        .is_ok()
                        && buffer.is_some()
                })
        }
    };
    sized && placed(D3D12_HEAP_TYPE_DEFAULT) && (!mapped || placed(D3D12_HEAP_TYPE_GPU_UPLOAD))
}

/// The bytes of the host buffer of a copy of `len` bytes of title memory: on
/// 64 KiB, or for one placed here on [`FINE`] with [`TAIL`] bytes behind it, and
/// never more than on 64 KiB. (Its buffer has its lead before them.)
pub(crate) fn width(len: u64) -> u64 {
    width_of(len, fine() != Fine::Off)
}

fn width_of(len: u64, on: bool) -> u64 {
    let wide = len.next_multiple_of(ALIGN);
    if on && wide <= LARGEST { (len + TAIL).next_multiple_of(FINE).min(wide) } else { wide }
}

/// The line the buffer of a copy at byte `at` of its heap is placed on, and the copy's
/// first byte in it: a multiple of [`FINE`] and of three. Of three lines in a row one
/// gives such a lead, and from [`FIRST_LINE`] on a range has three at or below it.
fn seat(at: u64) -> (u64, u64) {
    let lead = at % ALIGN;
    (0..3)
        .map(|below| lead + below * ALIGN)
        .find(|lead| lead.is_multiple_of(3) && *lead <= at)
        .map_or((at, 0), |lead| (at - lead, lead))
}

/// What a buffer of `size` bytes placed at byte `at` of a heap is described with
/// besides (`Host::owned_title_buffer`, `Host::uav_buffer_from`): off 64 KiB, that
/// it is on its own alignment.
pub(crate) fn placed_flags(at: u64, size: u64) -> D3D12_RESOURCE_FLAGS {
    flags_of(at, size, || fine() == Fine::Tight)
}

fn flags_of(at: u64, size: u64, tight: impl FnOnce() -> bool) -> D3D12_RESOURCE_FLAGS {
    if (at | size) & (ALIGN - 1) != 0 && tight() { USE_TIGHT_ALIGNMENT } else { D3D12_RESOURCE_FLAG_NONE }
}

/// How a set lays its copies out: their alignment, where a heap's first range begins, and
/// whether a buffer has a lead ([`seat`]).
#[derive(Clone, Copy)]
struct Layout {
    align: u64,
    first: u64,
    leads: bool,
}

impl Layout {
    const WIDE: Layout = Layout { align: ALIGN, first: 0, leads: false };

    const fn of(fine: Fine) -> Layout {
        match fine {
            Fine::Off => Layout::WIDE,
            Fine::Tight => Layout { align: FINE, first: 0, leads: false },
            Fine::Lines => Layout { align: FINE, first: FIRST_LINE, leads: true },
        }
    }

    /// Where the buffer of a copy whose range begins at `at` is placed, and its lead.
    fn seat(self, at: u64) -> (u64, u64) {
        if self.leads { seat(at) } else { (at, 0) }
    }
}

/// That of the copies on the card.
fn on_card() -> Layout {
    Layout::of(fine())
}

/// The copies placed here and alive: how many, the title's bytes in them, and what
/// their buffers take on 64 and on 4 KiB.
static HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A copy of `len` bytes of title memory placed on the card is there, or gone.
pub(crate) fn holds(len: u64, there: bool) {
    for (count, n) in HELD.iter().zip([1, len, width_of(len, false), width_of(len, true)]) {
        if there { count.fetch_add(n, Relaxed) } else { count.fetch_sub(n, Relaxed) };
    }
}

/// Once a minute (`crate::shadow`'s memory line), with the switch or not.
pub(crate) fn line() {
    let held = HELD.each_ref().map(|n| n.load(Relaxed));
    let heaps = [&COUNTS, &CARD_COUNTS, &MAPPED_COUNTS];
    let [taken, kept] = [0, 1].map(|i| heaps.iter().map(|c| [&c.live, &c.kept][i].load(Relaxed)).sum::<u64>());
    // (No host is made for a line of the log: before there is one there is no copy, and the way is not known.)
    let way = if crate::host::host_if_initialized().is_some() { fine() } else { Fine::Off };
    tracing::info!("{}", line_text(held, taken, kept, way));
}

fn line_text([copies, bytes, wide, on_4k]: [u64; 4], taken: u64, kept: u64, fine: Fine) -> String {
    format!(
        "  small copies of title memory on the card (LEONIDA_TIGHT_COPIES, {fine:?}): {copies} alive hold {} MB and take {} MB of \
         heaps of {} MB; on 64 KiB each they take {} MB, on 4 KiB {} MB",
        bytes >> 20,
        taken >> 20,
        kept >> 20,
        wide >> 20,
        on_4k >> 20,
    )
}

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

/// What is done with a range given back: handed to `crate::host::retire`
/// in the game, so that it comes back to its heap's free ranges once the
/// card is done with the copy (dropped at once or later in the tests).
type Defer<H> = fn(Freed<H>);

/// A heap: its share of `Counts::kept`, given back when the last copy in
/// it, the last range waiting to come back to it and its turn as the one
/// placed in are over; and, where ranges are placed again, the heap and
/// its free ranges (offset to bytes, merged with their neighbours).
struct Book<H: 'static> {
    counts: &'static Counts,
    heap: H,
    /// Where ranges let go go; `None`: never placed again.
    defer: Option<Defer<H>>,
    free: Mutex<BTreeMap<u64, u64>>,
    /// No free range is larger: on 4 KiB a heap has holes by the hundred, and a
    /// copy that fits none of them passes the heap over without a look at each.
    largest: AtomicU64,
}

impl<H: 'static> Drop for Book<H> {
    fn drop(&mut self) {
        self.counts.kept.fetch_sub(HEAP, Relaxed);
    }
}

impl<H: 'static> Book<H> {
    /// Gives `[at, at + bytes)` back to the free ranges, merged with the
    /// ranges just before and after it.
    fn give_back(&self, mut at: u64, mut bytes: u64) {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        debug_assert!(
            free.range(..=at).next_back().is_none_or(|(&b, &l)| b + l <= at)
                && free.range(at..).next().is_none_or(|(&n, _)| n >= at + bytes),
            "a range given back twice, or over a free one: {at:#x}+{bytes:#x}"
        );
        if let Some((&before, &len)) = free.range(..at).next_back()
            && before + len == at
        {
            free.remove(&before);
            at = before;
            bytes += len;
        }
        if let Some(len) = free.remove(&(at + bytes)) {
            bytes += len;
        }
        free.insert(at, bytes);
        self.largest.fetch_max(bytes, Relaxed);
    }

    /// Whether a free range of at least `bytes` is there.
    fn has_room(&self, bytes: u64) -> bool {
        if self.largest.load(Relaxed) < bytes {
            return false;
        }
        // (Not lowered when the largest range is taken: looked at again here.)
        let free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let largest = free.values().copied().max().unwrap_or(0);
        self.largest.store(largest, Relaxed);
        largest >= bytes
    }

    /// The offset of a free range of at least `bytes` (the first such by
    /// offset), cut from the free ranges.
    fn take(&self, bytes: u64) -> Option<u64> {
        if self.largest.load(Relaxed) < bytes {
            return None;
        }
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let Some((&at, &len)) = free.iter().find(|&(_, &len)| len >= bytes) else {
            // (Under the ranges' lock, as every rise of it.)
            self.largest.store(free.values().copied().max().unwrap_or(0), Relaxed);
            return None;
        };
        free.remove(&at);
        if len > bytes {
            free.insert(at + bytes, len - bytes);
        }
        Some(at)
    }
}

/// A copy's place: kept with the copy, it counts the copy's bytes as alive
/// and its heap as kept until the copy is let go; then, where ranges are
/// placed again, its range waits for the card ([`Freed`]). Once handed to
/// the copy's buffer ([`Placed::hand_over`], [`attach`]) the range goes back
/// with the buffer, not with this.
pub(crate) struct Placed<H: 'static = ID3D12Heap> {
    book: Arc<Book<H>>,
    at: u64,
    bytes: u64,
    /// The range was placed before: its bytes are not zeroed.
    again: bool,
    /// The range was handed over ([`Placed::hand_over`]): nothing to do here.
    handed: bool,
    /// The copy's first byte in its buffer.
    lead: u64,
}

impl<H: 'static> Placed<H> {
    /// The bytes of its buffer before the copy's own ([`Fine::Lines`]; else none).
    pub(crate) fn lead(&self) -> u64 {
        self.lead
    }

    /// Whether the copy's range was placed before (its bytes are another
    /// copy's, not zeros): a copy in the card's memory placed again must
    /// have its whole range written before the card reads it
    /// (`crate::shadow`'s first upload of a buffer object's copy).
    pub(crate) fn again(&self) -> bool {
        self.again
    }

    /// For the tests: whether `other` is a place in the same heap.
    #[cfg(test)]
    pub(crate) fn same_heap(&self, other: &Placed<H>) -> bool {
        Arc::ptr_eq(&self.book, &other.book)
    }

    /// For the tests: the place's first byte in its heap.
    #[cfg(test)]
    pub(crate) fn offset(&self) -> u64 {
        self.at
    }

    /// The range, to go back when what takes it is dropped (the copy's
    /// buffer, [`attach`]) instead of with this place; `None` for a set
    /// whose ranges are never placed again, or once handed over.
    fn hand_over(&mut self) -> Option<Freed<H>> {
        if self.handed || self.book.defer.is_none() {
            return None;
        }
        self.handed = true;
        Some(Freed {
            book: self.book.clone(),
            at: self.at,
            bytes: self.bytes,
        })
    }
}

impl<H: 'static> Drop for Placed<H> {
    fn drop(&mut self) {
        if self.handed {
            return;
        }
        match self.book.defer {
            Some(defer) => defer(Freed {
                book: self.book.clone(),
                at: self.at,
                bytes: self.bytes,
            }),
            None => {
                self.book.counts.live.fetch_sub(self.bytes, Relaxed);
            }
        }
    }
}

/// The range of a copy let go, on its way back to its heap: still counted
/// alive, and its heap kept, until it is dropped, which gives the range
/// back. Dropped by `crate::host::retire` once every submission running
/// when the copy was let go has finished.
pub(crate) struct Freed<H: 'static = ID3D12Heap> {
    book: Arc<Book<H>>,
    at: u64,
    bytes: u64,
}

impl<H: 'static> Freed<H> {
    /// Sends the range where its heap's ranges go ([`Book::defer`]:
    /// `crate::host::retire`, [`retire_freed`]); given back at once for a
    /// heap whose ranges are never placed again (none is handed over).
    fn send(self) {
        match self.book.defer {
            Some(defer) => defer(self),
            None => drop(self),
        }
    }
}

impl<H: 'static> Drop for Freed<H> {
    fn drop(&mut self) {
        self.book.give_back(self.at, self.bytes);
        self.book.counts.live.fetch_sub(self.bytes, Relaxed);
    }
}

/// Where in a heap whose next free offset is `next` a buffer of `size`
/// bytes goes on `align` (the offset, and the next free one after it); `None`
/// if it does not fit.
fn fit(next: u64, size: u64, align: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(align)?;
    let end = at.checked_add(size.checked_next_multiple_of(align)?)?;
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
struct Now<H: 'static> {
    next: u64,
    book: Arc<Book<H>>,
}

/// Why a copy is committed on its own.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Refusal {
    /// No bytes, or past [`LARGEST`].
    Size,
    /// The heaps kept are at the limit of [`may_grow`].
    Limit,
    /// The host made no heap, or no buffer in it.
    Host,
}

/// A place for a copy: its heap and offset, the place to keep with the
/// copy, and whether the range was placed before (its bytes then are not
/// zeroed: the caller zeroes them). `at`: where its buffer is placed, its lead
/// ([`Placed::lead`]) before the range.
struct Spot<H: 'static> {
    heap: H,
    at: u64,
    placed: Placed<H>,
    again: bool,
}

/// The heaps copies are placed in, of `H` (a host heap; a stand-in in the
/// tests).
struct Slabs<H: 'static> {
    counts: &'static Counts,
    /// How its copies lie: [`on_card`], or [`Layout::WIDE`] always.
    layout: fn() -> Layout,
    now: Option<Now<H>>,
    /// The heap made ahead, placed in once `now` is full.
    spare: Option<Arc<Book<H>>>,
    /// The one after `now` was asked for (once a heap, whatever came of it).
    asked: bool,
    /// Where ranges of copies let go go, for a set whose ranges may be
    /// placed again; `None` for the others.
    defer: Option<Defer<H>>,
    /// The heaps made with `defer`, while they are kept.
    books: Vec<Weak<Book<H>>>,
}

impl<H: Clone + 'static> Slabs<H> {
    const fn new(counts: &'static Counts, layout: fn() -> Layout, defer: Option<Defer<H>>) -> Self {
        Slabs {
            counts,
            layout,
            now: None,
            spare: None,
            asked: false,
            defer,
            books: Vec::new(),
        }
    }

    /// [`Slabs::place_with`] where the switch and the wish are one: with
    /// `again`, ranges are placed again (the tests' switch).
    #[cfg(test)]
    fn place(&mut self, size: u64, again: bool, make: impl FnOnce() -> Option<H>) -> Result<Spot<H>, Refusal> {
        self.place_with(size, again, again, make)
    }

    /// A heap and an offset in it for a buffer of `size` bytes: in the last
    /// heap made, past its last copy; else, with `search` (and `reuse`, and
    /// a `defer`), in a free range of a heap kept; else in a heap made by
    /// `make`. The reason a copy is to be committed on its own otherwise.
    ///
    /// `reuse` is the switch (`LEONIDA_SHADOW_SLAB_REUSE`): with it, a heap
    /// made here gives its ranges back to be placed again, whatever this
    /// copy asks. `search` is this copy's wish: without it the copy takes a
    /// fresh range only (never placed before: zeroed), and the heap it may
    /// make still gives back the ranges of the copies placed in it later.
    fn place_with(
        &mut self,
        size: u64,
        reuse: bool,
        search: bool,
        make: impl FnOnce() -> Option<H>,
    ) -> Result<Spot<H>, Refusal> {
        if let Some(spot) = self.find(size, reuse, search)? {
            return Ok(spot);
        }
        let counts = self.counts;
        // The last heap is let go here: the copies in it hold it.
        self.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), self.bytes(size)) {
            return Err(Refusal::Limit);
        }
        let heap = make().ok_or(Refusal::Host)?;
        self.grown(heap, Charge::of(counts), size, reuse).0
    }

    /// What a copy of `size` bytes takes of a heap.
    fn bytes(&self, size: u64) -> u64 {
        size.next_multiple_of((self.layout)().align)
    }

    /// The copy's place at `at` of `book`'s heap, counted alive.
    fn spot(&self, book: Arc<Book<H>>, at: u64, bytes: u64, again: bool) -> Spot<H> {
        self.counts.live.fetch_add(bytes, Relaxed);
        let (line, lead) = (self.layout)().seat(at);
        let heap = book.heap.clone();
        Spot { heap, at: line, placed: Placed { book, at, bytes, again, handed: false, lead }, again }
    }

    /// [`Slabs::place_with`] in the heaps there are: `None` where one is to be made.
    fn find(&mut self, size: u64, reuse: bool, search: bool) -> Result<Option<Spot<H>>, Refusal> {
        if size == 0 || size > LARGEST {
            return Err(Refusal::Size);
        }
        let (align, bytes) = ((self.layout)().align, self.bytes(size));
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit(n.next, bytes, align)
        {
            n.next = end;
            let book = n.book.clone();
            return Ok(Some(self.spot(book, at, bytes, false)));
        }
        if reuse && search && self.defer.is_some() {
            self.books.retain(|b| b.strong_count() > 0);
            let found = self.books.iter().filter_map(Weak::upgrade).find_map(|book| book.take(bytes).map(|at| (book, at)));
            if let Some((book, at)) = found {
                return Ok(Some(self.spot(book, at, bytes, true)));
            }
        }
        match self.spare.take() {
            Some(book) => self.begin(book, bytes).0.map(Some),
            None => Ok(None),
        }
    }

    /// Room for one more heap in the limit, for a copy that takes `bytes`: counted as kept from here on, so
    /// that no other is made on the same room, until the heap is there or the [`Charge`] is dropped. The last
    /// heap stays the one placed in till then; one that no copy is left in goes where the limit asks for it.
    fn reserve(&mut self, bytes: u64) -> Result<Charge, Refusal> {
        let counts = self.counts;
        let room = || may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes);
        if !room() {
            self.now.take_if(|n| Arc::strong_count(&n.book) == 1);
            if !room() {
                return Err(Refusal::Limit);
            }
        }
        Ok(Charge::of(counts))
    }

    /// The books of a heap just made.
    fn booked(&mut self, heap: H, charge: Charge, reuse: bool) -> Arc<Book<H>> {
        let defer = self.defer.filter(|_| reuse);
        let book = Arc::new(Book {
            counts: charge.kept(),
            heap,
            defer,
            free: Mutex::new(BTreeMap::new()),
            largest: AtomicU64::new(0),
        });
        if defer.is_some() {
            self.books.push(Arc::downgrade(&book));
        }
        book
    }

    /// The heap just made is the one placed in from now on, first by the copy of `size` bytes it was made for. With
    /// the last one: to be dropped with no lock held, as its heap may go with it.
    fn grown(&mut self, heap: H, charge: Charge, size: u64, reuse: bool) -> (Result<Spot<H>, Refusal>, Option<Now<H>>) {
        let bytes = self.bytes(size);
        let book = self.booked(heap, charge, reuse);
        self.begin(book, bytes)
    }

    fn begin(&mut self, book: Arc<Book<H>>, bytes: u64) -> (Result<Spot<H>, Refusal>, Option<Now<H>>) {
        let layout = (self.layout)();
        let Some((at, end)) = fit(layout.first, bytes, layout.align) else {
            return (Err(Refusal::Size), None);
        };
        self.asked = false;
        let last = self.now.replace(Now { next: end, book: book.clone() });
        (Ok(self.spot(book, at, bytes, false)), last)
    }

    /// Whether the next heap is to be made ahead now: the last one is nearly full, and no heap has a hole left for
    /// the largest copy (one would be made that nothing is placed in for long). Said once a heap.
    fn wants_next(&mut self) -> bool {
        let wants = !self.asked
            && self.spare.is_none()
            && self.now.as_ref().is_some_and(|n| HEAP - n.next < AHEAD)
            && self.books.iter().filter_map(Weak::upgrade).all(|book| !book.has_room(LARGEST));
        self.asked |= wants;
        wants
    }
}

/// A heap's share of `Counts::kept` before it has a [`Book`]: given back if it never gets one.
struct Charge(&'static Counts);

impl Charge {
    fn of(counts: &'static Counts) -> Charge {
        counts.kept.fetch_add(HEAP, Relaxed);
        Charge(counts)
    }

    /// The share is the book's now.
    fn kept(self) -> &'static Counts {
        std::mem::ManuallyDrop::new(self).0
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.0.kept.fetch_sub(HEAP, Relaxed);
    }
}

/// A set's heaps, placed in by many threads (the module's notes, "Who waits for a heap"; origin: NOTICE.md).
struct Heaps<H: 'static> {
    slabs: Mutex<Slabs<H>>,
    /// Held by the one thread that makes a heap of the set. Never asked for with `slabs` held.
    growth: Mutex<()>,
}

impl<H: Clone + 'static> Heaps<H> {
    const fn new(counts: &'static Counts, layout: fn() -> Layout, defer: Option<Defer<H>>) -> Self {
        Heaps { slabs: Mutex::new(Slabs::new(counts, layout, defer)), growth: Mutex::new(()) }
    }

    fn slabs(&self) -> std::sync::MutexGuard<'_, Slabs<H>> {
        self.slabs.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// [`Slabs::place_with`]; `apart`: with the set's lock let go while `make` makes a heap.
    fn place(
        &self,
        size: u64,
        reuse: bool,
        search: bool,
        apart: bool,
        make: impl FnOnce() -> Option<H>,
    ) -> Result<Spot<H>, Refusal> {
        if !apart {
            return self.slabs().place_with(size, reuse, search, make);
        }
        let found = self.slabs().find(size, reuse, search)?;
        if let Some(spot) = found {
            return Ok(spot);
        }
        let _growing = self.growth.lock().unwrap_or_else(|e| e.into_inner());
        let charge = {
            let mut slabs = self.slabs();
            // Another thread's heap, made while this one waited.
            if let Some(spot) = slabs.find(size, reuse, search)? {
                return Ok(spot);
            }
            let bytes = slabs.bytes(size);
            slabs.reserve(bytes)?
        };
        let heap = make().ok_or(Refusal::Host)?;
        let (spot, last) = self.slabs().grown(heap, charge, size, reuse);
        drop(last);
        spot
    }

    /// Makes the heap after the one placed in now, if it is still wanted and within the limit.
    fn ahead(&self, reuse: bool, make: impl FnOnce() -> Option<H>) {
        let _growing = self.growth.lock().unwrap_or_else(|e| e.into_inner());
        let charge = {
            let mut slabs = self.slabs();
            // (Not asked any more: another thread made one, its copies too large for the last heap's end.)
            if slabs.spare.is_some() || !slabs.asked {
                return;
            }
            let bytes = slabs.bytes(1);
            let Ok(charge) = slabs.reserve(bytes) else { return };
            charge
        };
        let Some(heap) = make() else { return };
        let mut slabs = self.slabs();
        let book = slabs.booked(heap, charge, reuse);
        slabs.spare = Some(book);
    }
}

/// A range let go of a heap whose ranges are placed again: back to its
/// heap once every submission running now has finished.
fn retire_freed<H: 'static>(freed: Freed<H>) {
    crate::host::retire(freed);
}

/// The range of a placed copy, kept as private data of the copy's buffer
/// ([`attach`]): the host releases it when it destroys the buffer, and the
/// range then goes to [`retire_freed`]. Every holder of the buffer (the
/// copy, lists, the title's view slots that keep the resource) retires it
/// before letting it go, so a range is placed again only after the card is
/// done with the buffer, as a committed buffer's memory is given back. A
/// minimal COM object, as `crate::host`'s `Gone`: its first field is the
/// table of `IUnknown`'s three methods.
///
/// Of `H`, the heap's type: a host heap in the game, a stand-in in the
/// tests, whose ranges go where their heap's `defer` sends them.
#[repr(C)]
struct Return<H: 'static = ID3D12Heap> {
    methods: &'static ReturnMethods,
    refs: std::sync::atomic::AtomicU32,
    freed: Option<Freed<H>>,
}

#[repr(C)]
struct ReturnMethods {
    query: unsafe extern "system" fn(*mut std::ffi::c_void, *const windows::core::GUID, *mut *mut std::ffi::c_void) -> windows::core::HRESULT,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
}

/// The key of [`Return`] in a buffer's private data.
const RETURN_KEY: windows::core::GUID = windows::core::GUID::from_u128(0x3f6a_2c91_d4b7_4e58_a1c3_7b0e_95d2_4a61);

impl<H: 'static> Return<H> {
    /// The table of `IUnknown`'s methods for a [`Return`] of `H`.
    fn methods() -> &'static ReturnMethods {
        &const {
            ReturnMethods {
                query: Return::<H>::query,
                add_ref: Return::<H>::add_ref,
                release: Return::<H>::release,
            }
        }
    }

    unsafe extern "system" fn query(
        this: *mut std::ffi::c_void,
        iid: *const windows::core::GUID,
        out: *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller passes an interface id and a place for the answer.
        unsafe {
            if !iid.is_null() && *iid == windows::core::IUnknown::IID {
                Return::<H>::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut std::ffi::c_void) -> u32 {
        // SAFETY: a live `Return`.
        let r = unsafe { &*this.cast::<Return<H>>() };
        r.refs.fetch_add(1, Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut std::ffi::c_void) -> u32 {
        // SAFETY: a live `Return`.
        let left = unsafe { &*this.cast::<Return<H>>() }.refs.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `attach_with`.
            let r = unsafe { Box::from_raw(this.cast::<Return<H>>()) };
            if let Some(freed) = r.freed {
                freed.send();
            }
        }
        left
    }
}

/// Hands the range of `placed` to `buffer`, the copy's buffer placed there
/// ([`Return`]); `true` for a set whose ranges are never placed again
/// (nothing to hand). `false` where the buffer takes no private data: the
/// caller lets the buffer go and commits the copy; the range goes back
/// then, the card never having had the buffer.
fn attach(buffer: &windows::Win32::Graphics::Direct3D12::ID3D12Resource, placed: &mut Placed) -> bool {
    // SAFETY: a plain call on a live object; the host takes a reference of
    // its own and releases it when it destroys the buffer.
    attach_with(placed, |unknown| unsafe { buffer.SetPrivateDataInterface(&RETURN_KEY, unknown) })
}

/// [`attach`] with the buffer's `SetPrivateDataInterface` as `keep` (a
/// stand-in in the tests): the [`Return`] made here goes to `keep`, which
/// takes a reference of its own; this one is let go on the way out, so on a
/// refusal the range goes back at once.
fn attach_with<H: 'static>(
    placed: &mut Placed<H>,
    keep: impl FnOnce(&windows::core::IUnknown) -> windows::core::Result<()>,
) -> bool {
    let Some(freed) = placed.hand_over() else {
        return true;
    };
    let r = Box::into_raw(Box::new(Return {
        methods: Return::<H>::methods(),
        refs: std::sync::atomic::AtomicU32::new(1),
        freed: Some(freed),
    }));
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { windows::core::IUnknown::from_raw(r.cast()) };
    match keep(&unknown) {
        Ok(()) => true,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "host copies: a placed buffer takes no private data: made on its own (said once)"));
            false
        }
    }
}

static SLABS: Heaps<ID3D12Heap> = Heaps::new(&COUNTS, on_card, None);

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
static CARD: Heaps<ID3D12Heap> = Heaps::new(&CARD_COUNTS, on_card, Some(retire_freed));
static SHARED: Heaps<ID3D12Heap> = Heaps::new(&SHARED_COUNTS, || Layout::WIDE, Some(retire_freed));

/// The heaps of the copies written in place (`LEONIDA_HOSTCOPY_INPLACE`,
/// [`mapped_copy`]): card memory the CPU maps, with counts of their own.
static MAPPED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static MAPPED: Heaps<ID3D12Heap> = Heaps::new(&MAPPED_COUNTS, on_card, Some(retire_freed));

/// Of the mapped set: the bytes of the ranges placed and not yet back in
/// their heaps (copies alive, and ranges waiting for the card to be done
/// with a buffer let go), and the bytes of the heaps kept for them
/// (`crate::copyshare`'s minute line).
pub(crate) fn mapped_counts() -> [u64; 2] {
    [MAPPED_COUNTS.live.load(Relaxed), MAPPED_COUNTS.kept.load(Relaxed)]
}

/// Which heaps a buffer is placed in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    /// Copies of memory the GPU owns ([`place`]).
    Owned,
    /// Copies of buffer objects (`LEONIDA_SHADOW_SLABS`).
    Card,
    /// Copies the CPU maps (`LEONIDA_SHADOW_SLABS`).
    Shared,
    /// Copies in card memory the CPU maps, written in place
    /// (`LEONIDA_HOSTCOPY_INPLACE`, with `LEONIDA_SHADOW_SLABS`).
    Mapped,
}

impl Set {
    fn heaps(self) -> &'static Heaps<ID3D12Heap> {
        match self {
            Set::Owned => &SLABS,
            Set::Card => &CARD,
            Set::Shared => &SHARED,
            Set::Mapped => &MAPPED,
        }
    }
}

/// [`Heaps::place`] in the heaps of `set`, by the switches; the heap after the last asked for in time.
fn place_in(set: Set, size: u64, reuse: bool, search: bool) -> Result<Spot<ID3D12Heap>, Refusal> {
    let apart = crate::perf_flags::slab_make_apart();
    let spot = set.heaps().place(size, reuse, search, apart, || make(set));
    if apart
        && crate::perf_flags::slab_heap_ahead()
        && set.heaps().slabs().wants_next()
        && (set == Set::Shared || crate::cardmem::has_room())
    {
        ask_ahead(set);
    }
    spot
}

/// Has the next heap of `set` made on the thread that makes them ahead. Without one (it could not be started)
/// the thread that needs the heap makes it.
fn ask_ahead(set: Set) {
    static ASKS: OnceLock<Option<std::sync::mpsc::Sender<Set>>> = OnceLock::new();
    let asks = ASKS.get_or_init(|| {
        let (asks, sets) = std::sync::mpsc::channel::<Set>();
        let work = move || {
            for set in sets {
                set.heaps().ahead(crate::perf_flags::shadow_slab_reuse(), || make(set));
            }
        };
        std::thread::Builder::new().name("leonida-copy-heaps".into()).spawn(work).ok().map(|_| asks)
    });
    if let Some(asks) = asks {
        let _ = asks.send(set);
    }
}

/// Per set (`Set as usize`): copies placed in a fresh range, placed again,
/// refused past [`LARGEST`], at the limit, by the host; since the last
/// [`counts_line`].
static TALLY: [[AtomicU64; 5]; 4] = [const { [const { AtomicU64::new(0) }; 5] }; 4];

/// Counts where a copy of `set` went.
fn tally(set: Set, outcome: Result<bool, Refusal>) {
    let i = match outcome {
        Ok(false) => 0,
        Ok(true) => 1,
        Err(Refusal::Size) => 2,
        Err(Refusal::Limit) => 3,
        Err(Refusal::Host) => 4,
    };
    TALLY[set as usize][i].fetch_add(1, Relaxed);
}

/// The bytes alive and of the heaps kept, of the copies of memory the GPU
/// owns and of buffer objects' copies in the card's memory.
pub(crate) fn card_slabs() -> [[u64; 2]; 2] {
    [&COUNTS, &CARD_COUNTS].map(|c| [c.live.load(Relaxed), c.kept.load(Relaxed)])
}

/// Counts a copy placed by `crate::copyslab` with these: of memory the GPU
/// owns (`owned`) or a buffer object's, in a range placed before (`again`).
pub(crate) fn placed_elsewhere(owned: bool, again: bool) {
    tally(if owned { Set::Owned } else { Set::Card }, Ok(again));
}

/// The counts since the last call, for the `zoom stalls` line: per set the
/// copies placed fresh / placed again / committed, then the refusals by
/// reason; started again from 0.
pub(crate) fn counts_line() -> String {
    let t: [[u64; 5]; 4] = std::array::from_fn(|s| std::array::from_fn(|i| TALLY[s][i].swap(0, Relaxed)));
    let set = |s: usize| format!("{}/{}/{}", t[s][0], t[s][1], t[s][2] + t[s][3] + t[s][4]);
    let sum = |i: usize| t.iter().map(|s| s[i]).sum::<u64>();
    format!(
        "per set placed/again/committed: card {}, shared {}, owned {}, mapped {}; refused: {} past 1 MiB, {} at the limit, {} by the host",
        set(Set::Card as usize),
        set(Set::Shared as usize),
        set(Set::Owned as usize),
        set(Set::Mapped as usize),
        sum(2),
        sum(3),
        sum(4),
    )
}

/// A heap and an offset in it, never placed before, for a buffer of
/// `size` bytes behind the place's lead ([`Placed::lead`]), and the place to keep with
/// the copy; `None` for a copy to commit on its own.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    let spot = place_in(Set::Owned, size, false, false);
    tally(Set::Owned, spot.as_ref().map(|s| s.again).map_err(|&r| r));
    spot.ok().map(|s| (s.heap, s.at, s.placed))
}

/// With `LEONIDA_SHADOW_SLABS`, the buffer of a host copy of `size` bytes
/// in the card's memory that shaders may write, as `Host::uav_buffer`
/// makes it but placed in a heap shared with other copies, the same
/// description and state, the heap at the committed buffer's residency
/// priority. Zeroed when its range is fresh (a heap made zeroed); with
/// `LEONIDA_SHADOW_SLAB_REUSE` its range may have been placed before
/// ([`Placed::again`]): not zeroed then, the caller writes all of it before
/// the card reads it (only a buffer object's copy is made here, whose first
/// upload then sends the whole range, its tail zeroed: `crate::shadow`).
/// Without `reuse` (a copy made again in a fresh range) it takes a fresh
/// range only; a heap it makes still gives the ranges of later copies back
/// with the switch. `None` without `LEONIDA_SHADOW_SLABS`, past [`LARGEST`]
/// or on a refusal: the caller commits it as before.
pub(crate) fn card_copy(size: u64, reuse: bool) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, Placed)> {
    if size == 0 || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    if size > LARGEST {
        tally(Set::Card, Err(Refusal::Size));
        return None;
    }
    // The switch goes with every heap made; `reuse` only says whether this
    // copy may take a range placed before.
    let on = crate::perf_flags::shadow_slab_reuse();
    let spot = place_in(Set::Card, size, on, reuse);
    let Spot { heap, at, mut placed, again } = match spot {
        Ok(spot) => spot,
        Err(r) => {
            tally(Set::Card, Err(r));
            return None;
        }
    };
    let size = placed.lead + size;
    let buffer = crate::host::host()
        .and_then(|host| host.uav_buffer_from(&heap, at, size))
        // The buffer holds its heap: the heap goes after the last buffer in
        // it; and its range, given back when the buffer is destroyed.
        .filter(|buffer| crate::poolheap::hold(buffer, &heap) && attach(buffer, &mut placed));
    let Some(buffer) = buffer else {
        tally(Set::Card, Err(Refusal::Host));
        return None;
    };
    tally(Set::Card, Ok(again));
    crate::host::note_buffer("unordered access", &buffer, size);
    Some((buffer, placed))
}

/// With `LEONIDA_SHADOW_SLABS`, the buffer of a host copy of `size` bytes
/// in the PC's memory, mapped whole, as `Host::shared_buffer` makes it but
/// placed in a heap shared with other copies (custom heap, write-back
/// pages, L0: the same memory), zeroed: a fresh range of a heap made
/// zeroed, or with `LEONIDA_SHADOW_SLAB_REUSE` a range placed before,
/// zeroed here through the mapping. `None` as [`card_copy`]'s.
pub(crate) fn shared_copy(size: u64) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, *mut u8, Placed)> {
    if size == 0 || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    if size > LARGEST {
        tally(Set::Shared, Err(Refusal::Size));
        return None;
    }
    let on = crate::perf_flags::shadow_slab_reuse();
    let spot = place_in(Set::Shared, size, on, on);
    let Spot { heap, at, mut placed, again } = match spot {
        Ok(spot) => spot,
        Err(r) => {
            tally(Set::Shared, Err(r));
            return None;
        }
    };
    let mapped = crate::host::host()
        .and_then(|host| host.uav_buffer_from(&heap, at, size))
        .filter(|buffer| crate::poolheap::hold(buffer, &heap) && attach(buffer, &mut placed))
        .and_then(|buffer| {
            let mut data = std::ptr::null_mut();
            // SAFETY: a live buffer in a heap the CPU maps, mapped whole. On a
            // refusal the buffer goes here, and its place with it.
            unsafe { buffer.Map(0, None, Some(&mut data)) }.ok()?;
            (!data.is_null()).then_some((buffer, data.cast::<u8>()))
        });
    let Some((buffer, data)) = mapped else {
        tally(Set::Shared, Err(Refusal::Host));
        return None;
    };
    // SAFETY: the buffer is mapped whole and `size` bytes long; nothing else
    // reaches its range: the buffer placed there before was destroyed, and
    // the card done with it, before the range came back.
    unsafe { zero_again(&placed, data, size) };
    tally(Set::Shared, Ok(again));
    crate::host::note_buffer("shared", &buffer, size);
    Some((buffer, data, placed))
}

/// With `LEONIDA_SHADOW_SLABS`, the buffer of a host copy of `size` bytes
/// in card memory the CPU maps (`GPU_UPLOAD`), placed in a heap shared with
/// other such copies and mapped whole, with its mapping (written, never
/// read: `crate::cardwrite`): `enhanced` as `Host::owned_title_buffer`
/// makes a taken buffer's copy (no initial layout), else as
/// `Host::uav_buffer_from` makes a buffer object's. Zeroed: a fresh range
/// of a heap made zeroed, or, with `reuse` and `LEONIDA_SHADOW_SLAB_REUSE`,
/// a range placed before and zeroed here through the mapping, with a store
/// fence (the buffer placed there before was destroyed, and the card done
/// with it, before the range came back; nothing else holds this buffer
/// yet). Of such a range the first `written` bytes are left as they are:
/// the caller says so only for bytes the copy's first upload writes before
/// anything can find the copy (`crate::shadow`'s first use of a buffer
/// object's copy), so that they do not cross the bus twice; 0 zeroes the
/// whole buffer. Without `reuse` it takes a fresh range only. `None` as
/// [`card_copy`]'s: the caller commits it.
pub(crate) fn mapped_copy(
    size: u64,
    reuse: bool,
    written: u64,
    enhanced: bool,
) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, crate::cardwrite::CardBytes, Placed)> {
    if size == 0 || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    if size > LARGEST {
        tally(Set::Mapped, Err(Refusal::Size));
        return None;
    }
    let on = crate::perf_flags::shadow_slab_reuse();
    let spot = place_in(Set::Mapped, size, on, reuse);
    let Spot { heap, at, mut placed, again } = match spot {
        Ok(spot) => spot,
        Err(r) => {
            tally(Set::Mapped, Err(r));
            return None;
        }
    };
    let (lead, size) = (placed.lead, placed.lead + size);
    let mapped = crate::host::host()
        .and_then(|host| if enhanced { host.owned_title_buffer(size, Some((&heap, at))) } else { host.uav_buffer_from(&heap, at, size) })
        // As `card_copy`'s: the buffer holds its heap and its range. On a
        // refusal the buffer goes here, and its place with it.
        .filter(|buffer| crate::poolheap::hold(buffer, &heap) && attach(buffer, &mut placed))
        .and_then(|buffer| crate::cardwrite::map_whole(&buffer)?.behind(lead).map(|card| (buffer, card)));
    let Some((buffer, card)) = mapped else {
        tally(Set::Mapped, Err(Refusal::Host));
        return None;
    };
    zero_placed_again(&placed, &card, written);
    tally(Set::Mapped, Ok(again));
    crate::host::note_buffer("unordered access, mapped", &buffer, size);
    Some((buffer, card, placed))
}

/// Zeroes, through `card`, the mapping of the buffer at `placed` (the
/// buffer's own length, the copy's size or more), what a range placed
/// before still holds of the copy before it, from byte `written` to the
/// mapping's last, then runs the store fence: before the buffer is handed
/// out. Nothing for a fresh range (zeroed already, by the host). Written,
/// never read (`crate::cardwrite`).
fn zero_placed_again<H: 'static>(placed: &Placed<H>, card: &crate::cardwrite::CardBytes, written: u64) {
    if !placed.again() {
        return;
    }
    let from = usize::try_from(written).map_or(card.len(), |written| written.min(card.len()));
    card.zero(from, card.len() - from);
    crate::cardwrite::fence();
}

/// Zeroes the `size` bytes at `data`, the mapping of the buffer at
/// `placed`, if its range was placed before (a fresh range is zeroed
/// already, by the host).
///
/// # Safety
/// `data` is valid for writes of `size` bytes that nothing else reaches.
unsafe fn zero_again<H: 'static>(placed: &Placed<H>, data: *mut u8, size: u64) {
    if placed.again() {
        // SAFETY: as the caller promised.
        unsafe { std::ptr::write_bytes(data, 0, size as usize) };
    }
}

/// The properties of a heap of `set`: the card's memory, or for
/// [`Set::Shared`] the PC's memory with write-back pages, as
/// `Host::shared_buffer`'s committed buffers, or for [`Set::Mapped`] card
/// memory the CPU maps.
fn properties(set: Set) -> D3D12_HEAP_PROPERTIES {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_TYPE_CUSTOM, D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_MEMORY_POOL_L0,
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
        Set::Mapped => D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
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
        Set::Mapped => &MAPPED_COUNTS,
    };
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: HEAP,
        Properties: properties(set),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    let _noted = crate::stall::in_driver();
    let before = (set != Set::Shared).then(|| crate::demoted::before(&host.device)).flatten();
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    crate::demoted::made(&host.device, before, HEAP);
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 4] = [const { std::sync::Once::new() }; 4];
        SAID[set as usize].call_once(|| {
            tracing::warn!(error = ?made.err(), ?set, "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    // The priority the committed buffers of the set had (`Host::uav_buffer`,
    // `Host::shared_buffer`); the owned copies' heaps keep the default, but
    // where the ranks go by what Windows gives such buffers.
    match set {
        Set::Owned if !crate::residency::as_windows() => {}
        Set::Owned => {
            crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Elevated);
        }
        Set::Card | Set::Mapped => {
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
            Set::Mapped => "host copies written in place",
        }
        .to_owned()
    });
    tracing::debug!(
        ?set,
        live_mb = counts.live.load(Relaxed) >> 20,
        // (With this one: counted before it was made, but under the set's lock.)
        kept_mb = (counts.kept.load(Relaxed) + if crate::perf_flags::slab_make_apart() { 0 } else { HEAP }) >> 20,
        "host copies: a heap made for copies"
    );
    Some(heap)
}

/// A copy's place of a stand-in heap, for the tests of `crate::shadow`:
/// fresh, or `again` (its range placed before).
#[cfg(test)]
pub(crate) fn placed_for_tests(again: bool) -> Placed<u32> {
    static TEST_COUNTS: Counts = Counts {
        live: AtomicU64::new(0),
        kept: AtomicU64::new(0),
    };
    TEST_COUNTS.kept.fetch_add(HEAP, Relaxed);
    let book = Arc::new(Book {
        counts: &TEST_COUNTS,
        heap: 0u32,
        defer: None,
        free: Mutex::new(BTreeMap::new()),
        largest: AtomicU64::new(0),
    });
    TEST_COUNTS.live.fetch_add(ALIGN, Relaxed);
    Placed { book, at: 0, bytes: ALIGN, again, handed: false, lead: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    thread_local! {
        /// Ranges let go whose submissions have not finished (the tests'
        /// stand-in for `crate::host::retire`).
        static RUNNING: RefCell<Vec<Freed<u32>>> = const { RefCell::new(Vec::new()) };
    }

    /// The card is still on the submissions of the copies let go.
    fn defer(freed: Freed<u32>) {
        RUNNING.with(|r| r.borrow_mut().push(freed));
    }

    /// Every submission has finished: the ranges let go come back.
    fn finish() {
        let done = RUNNING.with(|r| std::mem::take(&mut *r.borrow_mut()));
        drop(done);
    }

    fn slabs(c: &'static Counts, defer: Option<Defer<u32>>) -> Slabs<u32> {
        Slabs::new(c, || Layout::WIDE, defer)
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
        assert!(card_copy(0, true).is_none());
        assert!(shared_copy(LARGEST + 1).is_none());
        if !crate::perf_flags::shadow_slabs() {
            assert!(card_copy(ALIGN, true).is_none());
            assert!(shared_copy(ALIGN).is_none());
        }
    }

    /// The mapped set's heaps are card memory the CPU maps, with counts of
    /// their own; nothing is placed for no bytes or past the largest size;
    /// the counts line names the set.
    #[test]
    fn the_mapped_set_is_card_memory_the_cpu_maps_and_counts_apart() {
        use windows::Win32::Graphics::Direct3D12::D3D12_HEAP_TYPE_GPU_UPLOAD;
        assert_eq!(properties(Set::Mapped).Type, D3D12_HEAP_TYPE_GPU_UPLOAD);
        assert!(!std::ptr::eq(&MAPPED_COUNTS, &CARD_COUNTS));
        assert!(!std::ptr::eq(&MAPPED_COUNTS, &SHARED_COUNTS));
        assert!(!std::ptr::eq(&MAPPED_COUNTS, &COUNTS));
        assert!(mapped_copy(0, true, 0, false).is_none());
        assert!(mapped_copy(LARGEST + 1, true, 0, true).is_none());
        tally(Set::Mapped, Ok(false));
        // (Other tests may count meanwhile: only the shape is checked.)
        assert!(counts_line().contains("mapped "));
        // The other sets keep their rows of the counts.
        assert_eq!((Set::Owned as usize, Set::Card as usize, Set::Shared as usize, Set::Mapped as usize), (0, 1, 2, 3));
    }

    /// A range placed before is zeroed through the mapping past what the
    /// copy's first upload writes, with a store fence; a fresh range (the
    /// host's zeros) is left alone, and nothing is written through the
    /// mapping for it.
    #[test]
    fn a_range_placed_again_is_zeroed_past_what_its_first_upload_writes() {
        let mapping = |memory: &mut Vec<u8>| {
            // SAFETY: the test's own bytes, written by this thread only.
            unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping")
        };
        let fences = crate::cardwrite::FENCES.get();
        let mut fresh = vec![0xAAu8; 4096];
        zero_placed_again(&placed_for_tests(false), &mapping(&mut fresh), 100);
        assert!(fresh.iter().all(|&b| b == 0xAA), "a fresh range: nothing to zero");
        assert_eq!(crate::cardwrite::FENCES.get(), fences, "and nothing stored");
        let mut again = vec![0xAAu8; 4096];
        zero_placed_again(&placed_for_tests(true), &mapping(&mut again), 100);
        assert!(again[..100].iter().all(|&b| b == 0xAA), "what the first upload writes is not written twice");
        assert!(again[100..].iter().all(|&b| b == 0), "all the rest of the buffer, to its last byte");
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1, "the store fence, before the buffer is handed out");
        let mut whole = vec![0xAAu8; 4096];
        zero_placed_again(&placed_for_tests(true), &mapping(&mut whole), 0);
        assert!(whole.iter().all(|&b| b == 0), "no first upload said: the whole buffer");
        let mut past = vec![0xAAu8; 4096];
        zero_placed_again(&placed_for_tests(true), &mapping(&mut past), 5000);
        assert!(past.iter().all(|&b| b == 0xAA), "a first upload of the whole mapping or more: nothing left to zero");
    }

    /// `mapped_copy` hands the range to the buffer placed in it (so the
    /// range comes back when the host destroys the buffer, not when the
    /// copy lets go of its place), then maps the buffer, and zeroes a range
    /// placed before ahead of handing the buffer out.
    #[test]
    fn a_mapped_copy_hands_its_range_to_its_buffer_and_is_zeroed_before_it_is_handed_out() {
        let source = include_str!("ownedslab.rs").replace("\r\n", "\n");
        let from = source.find("\npub(crate) fn mapped_copy(").expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        let at = |what: &str| {
            assert_eq!(body.matches(what).count(), 1, "`{what}` once in:\n{body}");
            body.find(what).unwrap()
        };
        let held = at(".filter(|buffer| crate::poolheap::hold(buffer, &heap) && attach(buffer, &mut placed))");
        let mapped = at("crate::cardwrite::map_whole(&buffer)");
        // At the function's own depth: under no condition of its own.
        let zeroed = at("\n    zero_placed_again(&placed, &card, written);\n");
        let out = at("Some((buffer, card, placed))");
        assert!(held < mapped && mapped < zeroed && zeroed < out, "{body}");
    }

    #[test]
    fn a_copy_on_4_kib_has_zeros_behind_it_and_is_never_larger_than_on_64() {
        assert_eq!(width_of(1, true), 2 * FINE);
        assert_eq!(width_of(FINE, true), 2 * FINE);
        assert_eq!(width_of(FINE + 1, true), 3 * FINE);
        assert_eq!(width_of(ALIGN, true), ALIGN, "none behind it on 64 KiB either");
        for len in (1..LARGEST + 3 * ALIGN).step_by(97) {
            let (tight, wide) = (width_of(len, true), width_of(len, false));
            assert_eq!(wide, len.next_multiple_of(ALIGN));
            assert!(tight <= wide && tight.is_multiple_of(FINE), "{len}");
            assert!(tight - len >= TAIL.min(wide - len), "{len}: {tight}");
            assert!(tight == wide || wide <= LARGEST, "{len}: one made on its own is as before");
        }
    }

    #[test]
    fn only_a_buffer_off_64_kib_says_it_is_on_its_own_alignment() {
        for (at, size, off) in [(0, ALIGN, false), (3 * ALIGN, 2 * ALIGN, false), (FINE, ALIGN, true), (ALIGN, 3 * FINE, true)] {
            assert_eq!(flags_of(at, size, || true) == USE_TIGHT_ALIGNMENT, off, "{at:#x}+{size:#x}");
            assert_eq!(flags_of(at, size, || false), D3D12_RESOURCE_FLAG_NONE);
        }
        assert_eq!(flags_of(0, ALIGN, || unreachable!("not asked")), D3D12_RESOURCE_FLAG_NONE);
    }

    /// On 4 KiB: copies side by side, a hole taken again, and a heap whose holes are
    /// all too small passed over until a larger one comes back.
    #[test]
    fn copies_on_4_kib_lie_side_by_side_and_their_holes_are_taken_again() {
        let c = counts();
        let mut slabs = Slabs::<u32>::new(c, || Layout::of(Fine::Tight), Some(defer));
        let mut first = Some(1);
        let mut spots: Vec<_> = (0..HEAP / (2 * FINE)).map(|_| slabs.place(2 * FINE, true, || first.take()).unwrap()).collect();
        assert!(spots.iter().enumerate().all(|(i, s)| s.at == i as u64 * 2 * FINE && s.heap == 1));
        assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (HEAP, HEAP));
        drop(spots.remove(9));
        finish();
        let book = slabs.books[0].upgrade().unwrap();
        assert_eq!(slabs.place(3 * FINE, true, || None).err(), Some(Refusal::Host), "it fits no hole");
        assert_eq!(book.largest.load(Relaxed), 2 * FINE);
        drop(spots.remove(9));
        finish();
        assert_eq!(book.largest.load(Relaxed), 4 * FINE, "two side by side are one");
        let again = slabs.place(3 * FINE, true, || unreachable!()).unwrap();
        assert_eq!((again.at, again.again), (18 * FINE, true));
        assert_eq!(free_of(&slabs), vec![(21 * FINE, FINE)]);
        assert_eq!(slabs.place(2 * FINE, true, || None).err(), Some(Refusal::Host));
        assert_eq!(book.largest.load(Relaxed), FINE, "looked through once, and lowered");
    }

    /// Without tight alignment: a buffer begins on a line at or below its copy, the copy on
    /// 4 KiB and on an element of 12 bytes in it.
    #[test]
    fn a_copys_buffer_begins_on_a_line_and_the_copy_on_every_element_of_it() {
        for at in (FIRST_LINE..HEAP).step_by(FINE as usize) {
            let (line, lead) = seat(at);
            assert_eq!(line + lead, at);
            assert!(line.is_multiple_of(ALIGN) && lead.is_multiple_of(12 << 10) && lead < 3 * ALIGN, "{at:#x}: {line:#x} {lead:#x}");
        }
        let c = counts();
        let mut slabs = Slabs::<u32>::new(c, || Layout::of(Fine::Lines), Some(defer));
        let mut first = Some(1);
        let spots: Vec<_> = (0..40).map(|_| slabs.place(2 * FINE, true, || first.take()).unwrap()).collect();
        for (i, s) in spots.iter().enumerate() {
            assert_eq!(s.at + s.placed.lead(), FIRST_LINE + i as u64 * 2 * FINE, "side by side");
            assert_eq!(s.placed.offset(), s.at + s.placed.lead());
        }
        // Copies on 64 KiB have none.
        assert_eq!(Slabs::<u32>::new(counts(), || Layout::WIDE, None).place(ALIGN, true, || Some(1)).unwrap().placed.lead(), 0);
    }

    #[test]
    fn the_way_is_the_hosts_unless_lines_are_asked_for() {
        let card = || -> bool { panic!("the card is not asked") };
        let host = || -> bool { panic!("the host is not asked") };
        for off in ["0", "off", " No "] {
            assert_eq!(fine_of(Some(off), card, host), Fine::Off, "{off:?}");
        }
        assert_eq!(fine_of(Some("lines"), card, host), Fine::Lines);
        for on in ["1", "on", "tight"] {
            assert_eq!([true, false].map(|takes| fine_of(Some(on), card, || takes)), [Fine::Tight, Fine::Lines], "{on}");
        }
    }

    #[test]
    fn not_set_the_copies_are_on_4_kib_on_a_small_card_alone() {
        use crate::cardmem::{CardMemory, small_for_heaps};
        for unset in [None, Some(""), Some(" ")] {
            assert_eq!(fine_of(unset, || false, || panic!("the host is not asked")), Fine::Off, "{unset:?}");
            assert_eq!([true, false].map(|takes| fine_of(unset, || true, || takes)), [Fine::Tight, Fine::Lines], "{unset:?}");
        }
        // Cards of 4, 6 and 8 GB; of 10 and 16; an APU with 4; one not known.
        let small = |mb, uma| small_for_heaps(Some(CardMemory { mb, uma }));
        assert!([4_080, 6_144, 8_188].into_iter().all(|mb| small(mb, false)));
        assert!(!small(10_240, false) && !small(16_376, false) && !small(4_096, true) && !small_for_heaps(None));
    }

    #[test]
    fn the_line_says_what_the_copies_take_and_would_take() {
        const MB: u64 = 1 << 20;
        assert_eq!(
            line_text([5_900, 14 * MB, 369 * MB, 46 * MB], 362 * MB, 416 * MB, Fine::Off),
            "  small copies of title memory on the card (LEONIDA_TIGHT_COPIES, Off): 5900 alive hold 14 MB and take 362 MB of \
             heaps of 416 MB; on 64 KiB each they take 369 MB, on 4 KiB 46 MB"
        );
    }

    /// Measured: what making a heap of each kind takes the thread that makes it.
    #[test]
    #[ignore = "GPU: needs a D3D12 device, a measure; run only when no game is running"]
    fn measure_the_making_of_a_heap() {
        let _one = crate::cardwrite::tests::one_device_test();
        crate::host::host().expect("a D3D12 device");
        for set in [Set::Owned, Set::Card, Set::Shared, Set::Mapped] {
            let mut held = Vec::new();
            let mut took: Vec<_> = (0..24)
                .map_while(|_| {
                    let began = std::time::Instant::now();
                    held.push(make(set)?);
                    Some(began.elapsed())
                })
                .collect();
            took.sort();
            if let (Some(mid), Some(most)) = (took.get(took.len() / 2), took.last()) {
                println!("{set:?}: {} heaps, half within {mid:?}, the longest {most:?}", took.len());
            }
        }
    }

    /// Copies on 4 KiB in one heap of card memory the CPU maps, both ways: the card reads each
    /// copy's own bytes and zeros behind them, none of a neighbour's, and writes none.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn copies_on_4_kib_of_the_card_keep_apart() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = crate::host::host().expect("a D3D12 device");
        let mapped = host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload);
        let takes = takes_tight(&host.device, mapped);
        println!("tight alignment here: {takes}; card memory the CPU maps: {mapped}");
        if !mapped {
            return;
        }
        for way in [Fine::Lines, Fine::Tight].into_iter().take(1 + usize::from(takes)) {
            let layout = Layout::of(way);
            let heap = make(Set::Mapped).expect("a heap");
            let lens = [100u64, 4_096, 5_000, 61_000, 256, 7, 12_000];
            let mut at = layout.first;
            let copies: Vec<_> = lens
                .iter()
                .enumerate()
                .map(|(i, &len)| {
                    let size = width_of(len, true);
                    let (line, lead) = layout.seat(at);
                    let mut desc = crate::poolheap::buffer_desc(lead + size);
                    desc.Flags |= flags_of(line, lead + size, || way == Fine::Tight);
                    let mut buffer: Option<ID3D12Resource> = None;
                    // SAFETY: a plain creation in a live heap.
                    unsafe { host.device.CreatePlacedResource(&heap, line, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer) }
                        .unwrap_or_else(|e| panic!("{way:?}: {size} bytes at {at:#x}: {e}"));
                    at += size;
                    let buffer = buffer.expect("a buffer");
                    let card = crate::cardwrite::map_whole(&buffer).and_then(|card| card.behind(lead)).expect("mapped");
                    assert_eq!(card.len() as u64, size);
                    assert!(card.write(0, &vec![i as u8 + 1; len as usize]));
                    (buffer, card, lead, size)
                })
                .collect();
            crate::cardwrite::fence();
            for (i, ((buffer, _, lead, size), len)) in copies.iter().zip(lens).enumerate() {
                // SAFETY: live objects of the host's device; the list is waited for.
                let held = unsafe { crate::cardwrite::tests::card_holds(&host.device, buffer, *lead, *size) };
                assert!(held[..len as usize].iter().all(|&b| b == i as u8 + 1), "{way:?}, copy {i}: its bytes");
                assert!(held[len as usize..].iter().all(|&b| b == 0), "{way:?}, copy {i}: zeros behind them");
            }
            println!("{way:?}: {} copies of {} bytes in {}", lens.len(), lens.iter().sum::<u64>(), at - layout.first);
        }
        crate::cardwrite::tests::no_debug_layer_error("copies on 4 KiB", &host.device);
    }

    #[test]
    fn copies_are_placed_one_after_another_on_64_kib() {
        assert_eq!(fit(0, 1, ALIGN), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN, ALIGN), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN, ALIGN), Some((2 * ALIGN, 3 * ALIGN)));
    }

    #[test]
    fn a_copy_that_does_not_fit_asks_for_a_new_heap() {
        assert_eq!(fit(HEAP - ALIGN, ALIGN, ALIGN), Some((HEAP - ALIGN, HEAP)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN + 1, ALIGN), None);
        assert_eq!(fit(HEAP, 1, ALIGN), None);
        assert_eq!(fit(u64::MAX - 1, ALIGN, ALIGN), None);
    }

    #[test]
    fn the_largest_copy_fits_a_fresh_heap_many_times() {
        const { assert!(LARGEST <= HEAP / 16) };
        assert_eq!(fit(0, LARGEST, ALIGN), Some((0, LARGEST)));
    }

    #[test]
    fn copies_and_heaps_are_counted_until_let_go() {
        let c = counts();
        let mut slabs = slabs(c, None);
        let a = slabs.place(1, true, || Some(1)).unwrap();
        let b = slabs.place(ALIGN + 1, true, || unreachable!()).unwrap();
        assert_eq!((a.heap, a.at, b.heap, b.at), (1, 0, 1, ALIGN));
        assert_eq!(
            (c.live.load(Relaxed), c.kept.load(Relaxed)),
            (3 * ALIGN, HEAP)
        );
        assert_eq!(
            slabs.place(LARGEST + 1, true, || unreachable!()).err(),
            Some(Refusal::Size)
        );
        drop((a, b));
        assert_eq!(c.live.load(Relaxed), 0);
        // The heap placed in now is still kept.
        assert_eq!(c.kept.load(Relaxed), HEAP);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    /// Fills the heap made first with copies of 64 KiB; returns them.
    fn fill(slabs: &mut Slabs<u32>) -> Vec<Spot<u32>> {
        let mut first = Some(1);
        let spots: Vec<_> = (0..HEAP / ALIGN)
            .map(|_| slabs.place(ALIGN, true, || first.take()).unwrap())
            .collect();
        assert!(spots.iter().all(|s| s.heap == 1 && !s.again));
        spots
    }

    /// A range let go is placed again once the card is done with it,
    /// before any new heap, and said to be placed again (the caller zeroes
    /// it); merged with the free range beside it.
    #[test]
    fn a_range_let_go_is_placed_again_after_the_card() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        let five = spots.remove(5);
        let six = spots.remove(5);
        drop((five, six));
        // Still alive until the submissions finish.
        assert_eq!(c.live.load(Relaxed), HEAP);
        finish();
        assert_eq!(c.live.load(Relaxed), HEAP - 2 * ALIGN);
        // The two ranges are one: a copy of 128 KiB fits there.
        let again = slabs.place(2 * ALIGN, true, || unreachable!()).unwrap();
        assert_eq!((again.heap, again.at, again.again), (1, 5 * ALIGN, true));
        // The copy kept knows it too (a buffer object's first upload then
        // sends its whole range).
        assert!(again.placed.again());
        assert!(!spots[0].placed.again());
        assert_eq!(c.kept.load(Relaxed), HEAP);
    }

    /// The copies of the PC's memory and the buffer objects' copies in the
    /// card's memory are placed again; the copies of memory the GPU owns
    /// never.
    #[test]
    fn card_and_shared_copies_are_placed_again_owned_ones_never() {
        let lock = |m: &'static Heaps<ID3D12Heap>| m.slabs().defer.is_some();
        assert!(lock(&CARD));
        assert!(lock(&SHARED));
        // The mapped set too (`LEONIDA_HOSTCOPY_INPLACE`): without it every
        // range let go would be lost to its heap.
        assert!(lock(&MAPPED));
        assert!(!lock(&SLABS));
    }

    fn heaps(c: &'static Counts, defer: Option<Defer<u32>>) -> Heaps<u32> {
        Heaps::new(c, || Layout::WIDE, defer)
    }

    /// One thread, copies of all sizes that come and go: with the heaps made apart every copy goes where it went
    /// with them made under the lock, up to the first left to commit at the limit, and no more are.
    #[test]
    fn made_apart_every_copy_goes_where_it_went() {
        for (reuse, owned) in [(true, false), (false, false), (false, true)] {
            let run = |apart: bool| {
                let (c, mut seed, mut made) = (counts(), 0x2545_f491_4f6c_dd1du64, 0);
                let heaps = heaps(c, (!owned).then_some(defer as Defer<u32>));
                let mut alive: BTreeMap<u32, Vec<Placed<u32>>> = BTreeMap::new();
                let mut went = Vec::new();
                for n in 0..20_000u32 {
                    alive.remove(&n);
                    if n % 64 == 0 {
                        finish();
                    }
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let spot = heaps.place(1 + seed % LARGEST, reuse, reuse, apart, || {
                        made += 1;
                        Some(made)
                    });
                    went.push(spot.as_ref().map(|s| (s.heap, s.at, s.again)).map_err(|&r| r));
                    if let Ok(spot) = spot {
                        // One in 16 lives on: the limit is met where no range is placed again.
                        let life = if seed >> 32 & 15 == 0 { 1 << 30 } else { 1 + (seed >> 36 & 255) as u32 };
                        alive.entry(n + life).or_default().push(spot.placed);
                    }
                }
                let kept = c.kept.load(Relaxed);
                drop((alive, heaps));
                finish();
                assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (0, 0));
                (went, made, kept)
            };
            let (before, apart) = (run(false), run(true));
            let refused = |went: &[Result<_, Refusal>]| went.iter().filter(|w| **w == Err(Refusal::Limit)).count();
            assert_eq!(refused(&before.0) > 0, !reuse, "the limit is met");
            // From the first refusal on, the last heap's end is still there for smaller copies: fewer are refused.
            let same = before.0.iter().position(|w| *w == Err(Refusal::Limit)).map_or(before.0.len(), |at| at + 1);
            assert!(before.0[..same] == apart.0[..same], "reuse {reuse}");
            assert!(refused(&apart.0) <= refused(&before.0));
            assert!(!reuse || (before.1, before.2) == (apart.1, apart.2));
        }
    }

    /// Threads that find no heap at once: one makes it, all are placed in it.
    #[test]
    fn threads_that_need_a_heap_at_once_share_the_one_made() {
        let (c, made) = (counts(), AtomicU64::new(0));
        let heaps = heaps(c, None);
        let start = std::sync::Barrier::new(8);
        let mut at: Vec<_> = std::thread::scope(|threads| {
            let place = || {
                start.wait();
                heaps.place(ALIGN - 1, false, false, true, || {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    Some(made.fetch_add(1, Relaxed) as u32)
                })
            };
            let all: Vec<_> = (0..8).map(|_| threads.spawn(place)).collect();
            all.into_iter().map(|t| t.join().unwrap().unwrap()).collect()
        });
        at.sort_by_key(|s| s.at);
        assert!(at.iter().enumerate().all(|(i, s)| (s.heap, s.at) == (0, i as u64 * ALIGN)));
        assert_eq!((made.load(Relaxed), c.live.load(Relaxed), c.kept.load(Relaxed)), (1, 8 * ALIGN, HEAP));
    }

    /// While a heap is being made, copies that fit the last heap's end or a free range are placed.
    #[test]
    fn copies_that_fit_are_placed_while_a_heap_is_made() {
        let c = counts();
        let heaps = heaps(c, Some(defer));
        let place = |size: u64, make: &dyn Fn() -> Option<u32>| heaps.place(size, true, true, true, make);
        let mut spots: Vec<_> = (0..HEAP / ALIGN - 1).map(|_| place(ALIGN, &|| Some(1)).unwrap()).collect();
        drop(spots.remove(9));
        finish();
        let meanwhile = RefCell::new(Vec::new());
        let big = place(LARGEST, &|| {
            assert_eq!(c.kept.load(Relaxed), 2 * HEAP, "counted before it is there");
            for _ in 0..2 {
                meanwhile.borrow_mut().push(place(ALIGN, &|| unreachable!()).unwrap());
            }
            Some(2)
        })
        .unwrap();
        assert_eq!((big.heap, big.at), (2, 0));
        let got: Vec<_> = meanwhile.borrow().iter().map(|s| (s.heap, s.at, s.again)).collect();
        assert_eq!(got, [(1, HEAP - ALIGN, false), (1, 9 * ALIGN, true)]);
        assert_eq!(c.kept.load(Relaxed), 2 * HEAP);
    }

    /// A heap that could not be made, or whose making panicked, leaves nothing counted, and the next copy asks again.
    #[test]
    fn a_heap_that_was_not_made_is_not_counted() {
        let c = counts();
        let heaps = heaps(c, None);
        assert_eq!(heaps.place(1, false, false, true, || None).err(), Some(Refusal::Host));
        assert_eq!(c.kept.load(Relaxed), 0);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            heaps.place(1, false, false, true, || panic!("the driver's wrapper")).is_ok()
        }));
        assert!(panicked.is_err());
        assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (0, 0));
        assert_eq!(heaps.place(1, false, false, true, || Some(3)).unwrap().heap, 3);
        assert_eq!(c.kept.load(Relaxed), HEAP);
    }

    /// At the limit, a last heap with a copy in it keeps its end for smaller ones; one with none makes room.
    #[test]
    fn at_the_limit_the_last_heap_goes_only_where_that_makes_room() {
        let c = counts();
        let heaps = heaps(c, None);
        let mut full: Vec<_> = (0..HEAP / LARGEST).map(|_| heaps.place(LARGEST, false, false, true, || Some(1)).unwrap()).collect();
        // Others keep heaps with nothing in them, up to the limit.
        c.kept.store(SLACK + 2 * HEAP, Relaxed);
        full.truncate(1);
        heaps.slabs().now.as_mut().unwrap().next = HEAP - ALIGN;
        assert_eq!(heaps.place(LARGEST, false, false, true, || unreachable!()).err(), Some(Refusal::Limit));
        assert_eq!(heaps.place(ALIGN, false, false, true, || unreachable!()).unwrap().at, HEAP - ALIGN);
        full.clear();
        c.kept.store(SLACK, Relaxed);
        assert_eq!(heaps.place(LARGEST, false, false, true, || Some(2)).unwrap().heap, 2);
        assert_eq!(c.kept.load(Relaxed), SLACK);
    }

    /// The next heap is asked for once, when the last is nearly full and no hole is left; the copy that needs it finds
    /// it made. One that was not made ahead is made by that copy's thread.
    #[test]
    fn the_next_heap_is_made_ahead_once() {
        let c = counts();
        let heaps = heaps(c, Some(defer));
        let place = |made: Option<u32>| heaps.place(LARGEST, true, true, true, || made).map(|s| (s.heap, s.at, s.placed));
        let mut held = Vec::new();
        let near = (HEAP - AHEAD) / LARGEST;
        for n in 0..=near {
            held.push(place(Some(1)).unwrap());
            assert_eq!(heaps.slabs().wants_next(), n == near, "{n}");
        }
        assert!(!heaps.slabs().wants_next(), "asked once");
        heaps.ahead(true, || Some(2));
        heaps.ahead(true, || unreachable!("there is one"));
        assert_eq!(c.kept.load(Relaxed), 2 * HEAP);
        for _ in near + 1..HEAP / LARGEST {
            held.push(place(None).unwrap());
        }
        assert_eq!(held.last().unwrap().0, 1);
        held.push(place(None).unwrap());
        assert_eq!((held.last().unwrap().0, held.last().unwrap().1), (2, 0));
        // The second one's ranges are placed again as the first one's are, and a hole asks for no heap.
        for _ in 1..=near {
            held.push(place(None).unwrap());
        }
        drop(held.remove(3));
        finish();
        assert!(!heaps.slabs().wants_next(), "a hole for the largest copy is left");
        // Taken by the tests' own look, once the last heap is full.
        while held.last().unwrap().0 == 2 && held.len() < 2 * (HEAP / LARGEST) as usize {
            held.push(place(None).unwrap());
        }
        assert!(heaps.slabs().wants_next());
        heaps.ahead(true, || None);
        assert_eq!(c.kept.load(Relaxed), 2 * HEAP, "refused: not counted");
        assert!(!heaps.slabs().wants_next(), "nor asked for again");
        held.push(place(Some(3)).unwrap());
        assert_eq!(held.last().unwrap().0, 3);
        // The heap was made by a copy's thread before the other came to it.
        heaps.ahead(true, || unreachable!("not wanted any more"));
        drop(held);
        finish();
        drop(heaps);
        assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (0, 0));
    }

    /// Measured: 8 threads place copies while heaps that take 0.9 ms ([`measure_the_making_of_a_heap`], an RTX 4070
    /// Laptop) are made; how long a placement took at worst and how many took over half a millisecond, under the
    /// lock, apart, and with the next made ahead: in one burst (each thread a copy every 40 us: the card cannot
    /// make heaps as fast as they fill) and spread out (one every 500 us).
    #[test]
    #[ignore = "a measure"]
    fn measure_the_waits_for_a_heap() {
        use std::time::{Duration, Instant};
        let ways = [("under the lock", false, false), ("apart", true, false), ("ahead", true, true)];
        for (gap, (name, apart, ahead)) in [40, 500].into_iter().flat_map(|gap| ways.map(|way| (gap, way))) {
            let heaps = heaps(counts(), None);
            let (asks, asked) = std::sync::mpsc::channel();
            let make = || {
                std::thread::sleep(Duration::from_micros(900));
                Some(0)
            };
            let (mut took, held): (Vec<Duration>, Vec<_>) = std::thread::scope(|threads| {
                let heaps = &heaps;
                threads.spawn(move || asked.iter().for_each(|()| heaps.ahead(false, make)));
                let all: Vec<_> = (0..8u64)
                    .map(|i| {
                        let asks = asks.clone();
                        threads.spawn(move || {
                            let (mut took, mut held) = (Vec::new(), Vec::new());
                            for n in 0..600u64 {
                                let size = if (n + i) % 64 == 0 { LARGEST } else { ALIGN };
                                let began = Instant::now();
                                held.push(heaps.place(size, false, false, apart, make).unwrap().placed);
                                if ahead && heaps.slabs().wants_next() {
                                    let _ = asks.send(());
                                }
                                took.push(began.elapsed());
                                let until = Instant::now() + Duration::from_micros(gap);
                                while Instant::now() < until {
                                    std::hint::spin_loop();
                                }
                            }
                            (took, held)
                        })
                    })
                    .collect();
                drop(asks);
                let (took, held): (Vec<_>, Vec<_>) = all.into_iter().map(|t| t.join().unwrap()).unzip();
                (took.into_iter().flatten().collect(), held)
            });
            drop(held);
            took.sort();
            let long: Vec<_> = took.iter().filter(|t| **t > Duration::from_micros(500)).collect();
            println!(
                "every {gap} us, {name}: {} placements, {} waited over 0.5 ms, {:.1} ms in all, the longest {:?}",
                took.len(),
                long.len(),
                long.iter().map(|t| t.as_secs_f64() * 1e3).sum::<f64>(),
                took.last().unwrap()
            );
        }
    }

    /// Before the submissions running when a copy was let go finish, its
    /// range is not placed again: a new heap is asked for (refused here).
    #[test]
    fn a_range_is_not_placed_again_before_the_card_is_done() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        drop(spots.remove(7));
        assert_eq!(
            slabs.place(ALIGN, true, || None).err(),
            Some(Refusal::Host)
        );
        finish();
        let again = slabs.place(ALIGN, true, || unreachable!()).unwrap();
        assert_eq!((again.at, again.again), (7 * ALIGN, true));
    }

    /// Without the switch (or for a set never placed again) a range let go
    /// stays unused and the heap is let go with its last copy.
    #[test]
    fn without_the_switch_no_range_is_placed_again() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots: Vec<_> = (0..HEAP / ALIGN)
            .map(|n| slabs.place(ALIGN, false, || Some(n as u32 + 1)).unwrap())
            .collect();
        drop(spots.remove(3));
        finish();
        let next = slabs.place(ALIGN, false, || Some(9)).unwrap();
        assert_eq!((next.heap, next.again), (9, false));
        drop((spots, next));
        finish();
        slabs.now = None;
        assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (0, 0));
    }

    /// A copy that asks for a fresh range only (a buffer object's copy made
    /// again, `crate::shadow`) and makes a heap for it: with the switch on,
    /// that heap, the one placed in next, still gives back the ranges of the
    /// copies in it, and they are placed again.
    #[test]
    fn a_fresh_copys_heap_still_gives_its_ranges_back() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        drop(spots.remove(4));
        finish();
        // Fresh only: the free range of heap 1 is not taken, heap 2 is made.
        let fresh = slabs.place_with(ALIGN, true, false, || Some(2)).unwrap();
        assert_eq!((fresh.heap, fresh.at, fresh.again), (2, 0, false));
        // The copies placed in heap 2 after it give their ranges back, and
        // so does the fresh copy itself.
        let mut later = slabs.place(ALIGN, true, || unreachable!()).unwrap();
        assert_eq!((later.heap, later.at), (2, ALIGN));
        assert!(later.placed.hand_over().is_some(), "heap 2's ranges go back");
        drop(later);
        drop(fresh);
        finish();
        let book = slabs.books[1].upgrade().expect("heap 2 is kept with the ones placed again");
        let free: Vec<_> = book.free.lock().unwrap().iter().map(|(&a, &l)| (a, l)).collect();
        // Both ranges, merged: the one handed over went back with its taker
        // (dropped at once here), the fresh copy's after the card.
        assert_eq!(free, vec![(0, 2 * ALIGN)]);
        assert_eq!(c.live.load(Relaxed), HEAP - ALIGN);
        // And without the switch nothing of the sort.
        let c = counts();
        let mut off = slabs_of(c, Some(defer));
        let mut spot = off.place_with(ALIGN, false, false, || Some(3)).unwrap();
        assert!(spot.placed.hand_over().is_none());
    }

    /// A range placed again is zeroed whole; a fresh one is left as the
    /// host made it.
    #[test]
    fn a_range_placed_again_is_zeroed() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        drop(spots.remove(2));
        finish();
        let again = slabs.place(ALIGN, true, || unreachable!()).unwrap();
        let mut bytes = vec![0xAAu8; ALIGN as usize];
        // SAFETY: a buffer of ours of that size.
        unsafe { zero_again(&spots[0].placed, bytes.as_mut_ptr(), ALIGN) };
        assert!(bytes.iter().all(|&b| b == 0xAA), "a fresh range is left as made");
        // SAFETY: as above.
        unsafe { zero_again(&again.placed, bytes.as_mut_ptr(), ALIGN) };
        assert!(bytes.iter().all(|&b| b == 0), "a range placed again is zeroed");
    }

    /// The free ranges of the first heap made by `slabs`.
    fn free_of(slabs: &Slabs<u32>) -> Vec<(u64, u64)> {
        let book = slabs.books[0].upgrade().unwrap();
        let free = book.free.lock().unwrap();
        free.iter().map(|(&a, &l)| (a, l)).collect()
    }

    /// Ranges given back in either order merge with the one before and the
    /// one after.
    #[test]
    fn ranges_merge_whichever_comes_back_first() {
        for order in [[4usize, 5, 6], [6, 5, 4], [5, 4, 6], [4, 6, 5]] {
            let c = counts();
            let mut slabs = slabs(c, Some(defer));
            let mut spots: Vec<Option<Spot<u32>>> = fill(&mut slabs).into_iter().map(Some).collect();
            for i in order {
                drop(spots[i].take());
                finish();
            }
            assert_eq!(free_of(&slabs), vec![(4 * ALIGN, 3 * ALIGN)], "{order:?}");
        }
    }

    /// A free range larger than the copy is cut: the copy at its start, the
    /// rest left free and placed next.
    #[test]
    fn a_larger_free_range_is_cut_and_the_rest_kept() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots: Vec<Option<Spot<u32>>> = fill(&mut slabs).into_iter().map(Some).collect();
        for i in [8, 9, 10] {
            drop(spots[i].take());
        }
        finish();
        let a = slabs.place(ALIGN, true, || unreachable!()).unwrap();
        assert_eq!((a.at, a.again), (8 * ALIGN, true));
        assert_eq!(free_of(&slabs), vec![(9 * ALIGN, 2 * ALIGN)]);
        let b = slabs.place(2 * ALIGN, true, || unreachable!()).unwrap();
        assert_eq!(b.at, 9 * ALIGN);
        assert!(free_of(&slabs).is_empty());
    }

    /// A range handed over (to the copy's buffer, `attach`) goes back when
    /// what took it is dropped, not with the copy's place.
    #[test]
    fn a_range_handed_over_goes_back_with_its_taker() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        let mut three = spots.remove(3);
        let freed = three.placed.hand_over().expect("a set placed again");
        assert!(three.placed.hand_over().is_none(), "handed once");
        drop(three);
        finish();
        assert!(free_of(&slabs).is_empty(), "the place's drop gives nothing back");
        assert_eq!(c.live.load(Relaxed), HEAP);
        drop(freed);
        assert_eq!(free_of(&slabs), vec![(3 * ALIGN, ALIGN)]);
        assert_eq!(c.live.load(Relaxed), HEAP - ALIGN);
        // A set never placed again hands nothing over.
        let c = counts();
        let mut never = slabs_of(c, None);
        let mut spot = never.place(ALIGN, true, || Some(1)).unwrap();
        assert!(spot.placed.hand_over().is_none());
    }

    /// A placed copy's range handed to its buffer ([`attach_with`], the
    /// buffer's private data a stand-in that keeps a reference as the host
    /// does) goes back when the buffer's last holder lets the [`Return`] go,
    /// and then only after the card: not with the copy's place, nor with
    /// `attach`'s own reference.
    #[test]
    fn a_range_attached_to_its_buffer_goes_back_with_the_buffer() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        let mut three = spots.remove(3);
        let mut kept: Option<windows::core::IUnknown> = None;
        assert!(attach_with(&mut three.placed, |u| {
            kept = Some(u.clone());
            Ok(())
        }));
        drop(three);
        finish();
        assert!(free_of(&slabs).is_empty(), "the buffer still holds its range");
        let buffer = kept.take().expect("the buffer keeps its private data");
        // Another holder (a list): the range waits for it too.
        let list = buffer.clone();
        drop(buffer);
        finish();
        assert!(free_of(&slabs).is_empty(), "a holder is left");
        drop(list);
        assert!(free_of(&slabs).is_empty(), "sent to wait for the card");
        assert_eq!(c.live.load(Relaxed), HEAP);
        finish();
        assert_eq!(free_of(&slabs), vec![(3 * ALIGN, ALIGN)]);
        assert_eq!(c.live.load(Relaxed), HEAP - ALIGN);
    }

    /// A buffer that takes no private data: `attach` says so, and the range
    /// goes back once (after the card) as the caller lets the buffer go; a
    /// set never placed again has nothing to attach.
    #[test]
    fn a_refused_attach_gives_the_range_back_once() {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        let mut six = spots.remove(6);
        assert!(!attach_with(&mut six.placed, |_| Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))));
        drop(six);
        finish();
        assert_eq!(free_of(&slabs), vec![(6 * ALIGN, ALIGN)]);
        assert_eq!(c.live.load(Relaxed), HEAP - ALIGN);
        let c = counts();
        let mut never = slabs_of(c, None);
        let mut spot = never.place(ALIGN, true, || Some(1)).unwrap();
        assert!(attach_with(&mut spot.placed, |_| unreachable!("nothing to attach")));
    }

    /// The [`Return`] answers `IUnknown` and nothing else, and counts its
    /// references.
    #[test]
    fn the_return_is_an_iunknown_that_counts_its_references() {
        use windows::core::Interface as _;
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut spots = fill(&mut slabs);
        let mut one = spots.remove(1);
        let mut kept: Option<windows::core::IUnknown> = None;
        assert!(attach_with(&mut one.placed, |u| {
            kept = Some(u.clone());
            Ok(())
        }));
        drop(one);
        let unknown = kept.take().unwrap();
        let again: windows::core::IUnknown = unknown.cast().expect("IUnknown");
        let mut out = std::ptr::null_mut();
        // SAFETY: a live object, a valid out pointer.
        let other = unsafe { unknown.query(&windows::Win32::Graphics::Direct3D12::ID3D12Resource::IID, &mut out) };
        assert_eq!(other, windows::Win32::Foundation::E_NOINTERFACE);
        assert!(out.is_null());
        // SAFETY: as above.
        assert_eq!(unsafe { unknown.query(&windows::core::IUnknown::IID, std::ptr::null_mut()) }, windows::Win32::Foundation::E_POINTER);
        drop(unknown);
        finish();
        assert!(free_of(&slabs).is_empty(), "the cast holds it");
        drop(again);
        finish();
        assert_eq!(free_of(&slabs), vec![(ALIGN, ALIGN)]);
    }

    fn slabs_of(c: &'static Counts, defer: Option<Defer<u32>>) -> Slabs<u32> {
        Slabs::new(c, || Layout::WIDE, defer)
    }

    /// The game's ranges go to `crate::host::retire`, which drops them once
    /// the submissions running have finished.
    #[test]
    fn ranges_let_go_go_through_retire() {
        let _state_lock = crate::host::test_state_lock();
        let c = counts();
        let mut slabs = slabs(c, Some(retire_freed::<u32>));
        let spot = slabs.place(ALIGN, true, || Some(1)).unwrap();
        let entered = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = entered.clone();
        crate::host::on_next_retire(Box::new(move || seen.set(true)));
        drop(spot);
        assert!(entered.get(), "the range went through host::retire");
    }

    /// Copies of mixed sizes (64 KiB to 1 MiB) come and go, some kept for
    /// good, the card done with them every 64 copies: no two copies alive
    /// (or waiting for the card) ever share a byte of a heap, every copy is
    /// inside its heap, and with ranges placed again none is committed.
    #[test]
    fn mixed_sizes_never_overlap() {
        for again in [false, true] {
            let c = counts();
            let mut slabs = slabs(c, Some(defer));
            // Per heap: offset -> end, of the copies alive or waiting.
            let taken: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u32, BTreeMap<u64, u64>>>> = Default::default();
            let mut alive: BTreeMap<u32, Vec<Placed<u32>>> = Default::default();
            let mut forever = Vec::new();
            let mut committed = 0;
            let mut seed = 0x2545_f491_4f6c_dd1du64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let release = |taken: &std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u32, BTreeMap<u64, u64>>>>| {
                let done = RUNNING.with(|r| std::mem::take(&mut *r.borrow_mut()));
                for f in &done {
                    let gone = taken.borrow_mut().get_mut(&f.book.heap).and_then(|m| m.remove(&f.at));
                    assert_eq!(gone, Some(f.at + f.bytes));
                }
                drop(done);
            };
            for n in 0..40_000u32 {
                if let Some(gone) = alive.remove(&n) {
                    for p in &gone {
                        // Placed with the switch off: gone at once.
                        if p.book.defer.is_none() {
                            taken.borrow_mut().get_mut(&p.book.heap).unwrap().remove(&p.at);
                        }
                    }
                    drop(gone);
                }
                if n % 64 == 0 {
                    release(&taken);
                }
                let size = ALIGN * (1 + next() % 16);
                match slabs.place(size, again, || Some(n)) {
                    Ok(spot) => {
                        let (heap, at, end) = (spot.heap, spot.at, spot.at + size);
                        assert!(end <= HEAP && at % ALIGN == 0, "{at:#x}+{size:#x}");
                        let mut t = taken.borrow_mut();
                        let m = t.entry(heap).or_default();
                        let before = m.range(..end).next_back();
                        assert!(before.is_none_or(|(_, &e)| e <= at), "heap {heap}: {at:#x}..{end:#x} over {before:?}");
                        m.insert(at, end);
                        match next() % 10 {
                            0 => forever.push(spot.placed),
                            r => alive.entry(n + 1 + (r as u32) * 40).or_default().push(spot.placed),
                        }
                    }
                    Err(_) => committed += 1,
                }
            }
            if again {
                assert_eq!(committed, 0);
            }
            drop(alive);
            release(&taken);
        }
    }

    /// Places 200,000 copies of 64 KiB, the `n`th let go `life(n)` copies
    /// later (never for `None`), the card done with them every 64 copies,
    /// and checks after each that the heaps kept stay within twice the most
    /// copies alive so far, the slack and the heap being filled. Returns
    /// the copies placed, those left to commit, and the bytes of copies
    /// alive and of heaps kept at the end.
    fn churn(again: bool, life: impl Fn(u32) -> Option<u32>) -> (u32, u32, u64, u64) {
        let c = counts();
        let mut slabs = slabs(c, Some(defer));
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed<u32>>> = Default::default();
        let mut forever = Vec::new();
        let (mut placed, mut committed, mut most) = (0, 0, 0);
        for n in 0..200_000u32 {
            alive.remove(&n);
            if n % 64 == 0 {
                finish();
            }
            match slabs.place(ALIGN, again, || Some(n)) {
                Ok(spot) => {
                    placed += 1;
                    match life(n) {
                        Some(l) => alive.entry(n + l.max(1)).or_default().push(spot.placed),
                        None => forever.push(spot.placed),
                    }
                }
                Err(_) => committed += 1,
            }
            let (live, kept) = (c.live.load(Relaxed), c.kept.load(Relaxed));
            most = most.max(live);
            assert!(
                kept <= 2 * most + SLACK + HEAP,
                "kept {kept} most alive {most} at {n}"
            );
        }
        finish();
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
        for again in [false, true] {
            let (placed, committed, _, kept) = churn(again, |n| Some(200 + n % 300));
            assert_eq!((placed, committed), (200_000, 0));
            // The copies of about two heaps alive at the end.
            assert!(kept <= 3 * HEAP, "kept {kept}");
        }
    }

    /// Lifetimes from one copy to about 100,000, spread: the heaps kept stay
    /// within the bound, and every copy is placed or committed.
    #[test]
    fn staggered_lifetimes_stay_within_the_bound() {
        for again in [false, true] {
            let (placed, committed, _, _) = churn(again, |n| Some(n.wrapping_mul(2_654_435_761) % 100_000));
            assert_eq!(placed + committed, 200_000);
        }
    }

    /// One copy in seven kept for good pins every heap: without placing
    /// ranges again, past the bound the rest are committed on their own,
    /// and the heaps kept stay within it. Placing them again, every copy is
    /// placed, in heaps the copies alive nearly fill.
    #[test]
    fn copies_kept_for_good_fall_back_to_their_own_buffers() {
        let (placed, committed, _, _) = churn(false, |n| (n % 7 != 0).then_some(300));
        assert!(
            placed > 0 && committed > 0,
            "placed {placed} committed {committed}"
        );
        let (placed, committed, live, kept) = churn(true, |n| (n % 7 != 0).then_some(300));
        assert_eq!((placed, committed), (200_000, 0));
        assert!(kept <= live + 3 * HEAP, "kept {kept} live {live}");
    }

    /// The counts line says each set's copies and the refusals by reason,
    /// and starts again from 0.
    #[test]
    fn the_counts_line_says_each_set_and_each_reason() {
        let _ = counts_line();
        tally(Set::Shared, Ok(true));
        tally(Set::Shared, Ok(false));
        tally(Set::Card, Err(Refusal::Limit));
        let line = counts_line();
        // (Other tests may count meanwhile: only the shape is checked.)
        assert!(line.contains("card ") && line.contains("shared ") && line.contains("owned ") && line.contains("mapped "), "{line}");
        assert!(line.contains("at the limit") && line.contains("past 1 MiB") && line.contains("by the host"), "{line}");
    }
}
