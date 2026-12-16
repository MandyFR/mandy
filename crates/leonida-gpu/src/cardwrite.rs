//! Card memory the CPU maps, as the layer uses it: written, never read.
//!
//! A buffer in a `GPU_UPLOAD` heap is the card's memory mapped over the
//! bus, write-combined. A CPU read of it costs a bus round trip per cache
//! line (a run's profile showed tens of milliseconds for under 1 MB a
//! frame, `crate::shadow`, `Shadow::closing`). So the mapping is held only
//! by [`CardBytes`], which can be written and nothing else: no method
//! gives its pointer or a slice of it, and a test of this file's own
//! source refuses a read of it written here by mistake. What must be
//! compared or hashed is taken from title memory into the PC's memory
//! first and written from there.
//!
//! Stores into write-combined memory gather in the processor's
//! write-combining buffers. [`fence`] flushes them; a writer calls it
//! before it lets go of the lock that orders its bytes, so that a list
//! submitted after the lock was free finds every byte on the card.

// Until the feed writes through it (and, for `zero`, `write_title`: the host copies).
#![allow(dead_code)]

use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A mapping of card memory, `len` bytes, valid while its buffer lives.
#[derive(Clone, Copy)]
pub(crate) struct CardBytes {
    data: NonNull<u8>,
    len: usize,
}

// SAFETY: plain mapped memory; its writers are ordered by their callers'
// locks (the feed's, the owned sends').
unsafe impl Send for CardBytes {}
// SAFETY: as above.
unsafe impl Sync for CardBytes {}

/// How title memory's bytes got into the mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wrote {
    /// All of them.
    Whole,
    /// All of them, by the kernel's read after the copy in place faulted.
    AfterFault,
    /// The source could not be read: zeros.
    Zeros,
    /// The range does not lie in the mapping: nothing was written.
    Outside,
}

impl CardBytes {
    /// # Safety
    /// `data` is valid for writes of `len` bytes for as long as any copy of
    /// the value is written through, and the callers' locks keep two
    /// writers off the same bytes.
    pub(crate) unsafe fn new(data: *mut u8, len: usize) -> Option<CardBytes> {
        Some(CardBytes {
            data: NonNull::new(data)?,
            len,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Where offsets `[at, at + len)` lie, if in the mapping.
    fn at(&self, at: usize, len: usize) -> Option<NonNull<u8>> {
        if at.checked_add(len)? > self.len {
            return None;
        }
        // SAFETY: inside the mapping, checked above.
        Some(unsafe { self.data.add(at) })
    }

    /// `bytes` to offset `at`; false, and nothing written, if they do not
    /// lie in the mapping.
    pub(crate) fn write(&self, at: usize, bytes: &[u8]) -> bool {
        let Some(to) = self.at(at, bytes.len()) else {
            return false;
        };
        // SAFETY: `to` is valid for `bytes.len()` writes (`CardBytes::new`), apart from `bytes`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.as_ptr(), bytes.len()) };
        true
    }

    /// `len` zeros at offset `at`; false as [`CardBytes::write`].
    pub(crate) fn zero(&self, at: usize, len: usize) -> bool {
        let Some(to) = self.at(at, len) else {
            return false;
        };
        // SAFETY: as `write`.
        unsafe { std::ptr::write_bytes(to.as_ptr(), 0, len) };
        true
    }

    /// `len` bytes of title memory at `src`, a source the caller knows
    /// committed (the fed heap's range), to offset `at`: copied in place,
    /// then by the kernel's read if a page faulted, then zeros.
    pub(crate) fn write_known(&self, at: usize, src: usize, len: usize) -> Wrote {
        let Some(to) = self.at(at, len) else {
            return Wrote::Outside;
        };
        if crate::safecopy::copy_known(src as *const u8, to.as_ptr(), len) {
            return Wrote::Whole;
        }
        match Self::through_reader(to, src, len) {
            Wrote::Whole => Wrote::AfterFault,
            other => other,
        }
    }

    /// `len` bytes of any title memory at `src` to offset `at`, through the
    /// layer's reader (`crate::host::read_title`); zeros if it cannot be
    /// read.
    pub(crate) fn write_title(&self, at: usize, src: usize, len: usize) -> Wrote {
        let Some(to) = self.at(at, len) else {
            return Wrote::Outside;
        };
        Self::through_reader(to, src, len)
    }

    /// `len` bytes at `src` to `to` by the layer's reader, which stores
    /// into its destination and does not load from it; zeros if it cannot
    /// read the source.
    fn through_reader(to: NonNull<u8>, src: usize, len: usize) -> Wrote {
        // SAFETY: `to` is valid for `len` writes; the slice goes to the
        // reader and to `fill` alone, which only store into it.
        let to = unsafe { std::slice::from_raw_parts_mut(to.as_ptr(), len) };
        if crate::host::read_title(src as *const u8, to) {
            Wrote::Whole
        } else {
            to.fill(0);
            Wrote::Zeros
        }
    }
}

#[cfg(test)]
thread_local! {
    /// [`fence`]s run on this thread.
    pub(crate) static FENCES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Every store this thread made into write-combined memory is on the bus
/// before any later store: `SFENCE`.
#[inline]
pub(crate) fn fence() {
    #[cfg(test)]
    FENCES.set(FENCES.get() + 1);
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE is in every x86-64 processor.
    unsafe {
        core::arch::x86_64::_mm_sfence()
    };
    #[cfg(not(target_arch = "x86_64"))]
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
}

/// Which card memory the CPU can map on this host (`Host::card_mapped_kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MappedKind {
    /// `D3D12_HEAP_TYPE_GPU_UPLOAD` heaps (`GPUUploadHeapSupported`).
    GpuUpload,
    /// NVAPI's CPU-visible card memory: committed buffers only, by its own
    /// heap call.
    Cvv,
}

/// Why a buffer is not made in card memory the CPU maps: the caller makes
/// it the old way, fed by copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Refused {
    /// The host has no card memory the CPU maps.
    NoMappedHeaps = 0,
    /// Only the NVAPI route is there: left on copies.
    Cvv = 1,
    /// Under Wine: not proven there.
    Wine = 2,
    /// Past the caller's cap.
    OverCap = 3,
    /// The card has no room (`crate::cardmem::may_place`).
    NoRoom = 4,
    /// The host refused the heap, the buffer or the mapping.
    Host = 5,
}

/// How many [`Refused`] there are.
pub(crate) const REFUSALS: usize = 6;

impl Refused {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Refused::NoMappedHeaps => "no card memory the CPU maps",
            Refused::Cvv => "the NVAPI route only",
            Refused::Wine => "under Wine",
            Refused::OverCap => "past the cap",
            Refused::NoRoom => "no room on the card",
            Refused::Host => "refused by the host",
        }
    }
}

/// Whether a buffer may be made in card memory the CPU maps. `capped` and
/// `room` are asked last and in that order, each only if everything before
/// it passed: they may count what they allow.
pub(crate) fn route(
    kind: Option<MappedKind>,
    wine: bool,
    capped: impl FnOnce() -> bool,
    room: impl FnOnce() -> bool,
) -> Result<(), Refused> {
    match kind {
        None => return Err(Refused::NoMappedHeaps),
        Some(MappedKind::Cvv) => return Err(Refused::Cvv),
        Some(MappedKind::GpuUpload) => {}
    }
    if wine {
        return Err(Refused::Wine);
    }
    if !capped() {
        return Err(Refused::OverCap);
    }
    if !room() {
        return Err(Refused::NoRoom);
    }
    Ok(())
}

/// Since the start: buffers made mapped and their bytes, and those not
/// made, by reason.
pub(crate) struct Tally {
    made: AtomicU64,
    bytes: AtomicU64,
    refused: [AtomicU64; REFUSALS],
}

impl Tally {
    pub(crate) const fn new() -> Tally {
        Tally {
            made: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            refused: [const { AtomicU64::new(0) }; REFUSALS],
        }
    }

    pub(crate) fn made(&self, bytes: u64) {
        self.made.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes, Relaxed);
    }

    /// Counts `why`; true the first time anything is refused (the caller
    /// says it once).
    pub(crate) fn refused(&self, why: Refused) -> bool {
        let before: u64 = self.refused.iter().map(|n| n.load(Relaxed)).sum();
        self.refused[why as usize].fetch_add(1, Relaxed);
        before == 0
    }

    /// What was made and what was not, by reason, since the start.
    pub(crate) fn words(&self) -> String {
        let all = [
            Refused::NoMappedHeaps,
            Refused::Cvv,
            Refused::Wine,
            Refused::OverCap,
            Refused::NoRoom,
            Refused::Host,
        ];
        let refused: Vec<String> = all
            .iter()
            .map(|&why| {
                format!(
                    "{} {}",
                    self.refused[why as usize].load(Relaxed),
                    why.words()
                )
            })
            .collect();
        format!(
            "{} made ({} MiB); not made: {}",
            self.made.load(Relaxed),
            self.bytes.load(Relaxed) >> 20,
            refused.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(memory: &mut [u8]) -> CardBytes {
        // SAFETY: the test's own bytes, written by this thread only.
        unsafe { CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping")
    }

    #[test]
    fn bytes_are_written_where_asked_and_nowhere_else() {
        let mut memory = vec![0xAAu8; 256];
        let card = over(&mut memory);
        assert_eq!(card.len(), 256);
        assert!(card.write(16, &[1, 2, 3, 4]));
        assert!(card.zero(32, 8));
        assert_eq!(&memory[16..20], &[1, 2, 3, 4]);
        assert_eq!(&memory[32..40], &[0; 8]);
        let mut untouched = (0..252).filter(|i| !(16..20).contains(i) && !(32..40).contains(i));
        assert!(untouched.all(|i| memory[i] == 0xAA));
        assert!(card.write(252, &[9; 4]), "up to the last byte");
        assert_eq!(&memory[252..], &[9; 4]);
    }

    #[test]
    fn a_range_outside_the_mapping_writes_nothing() {
        let mut memory = vec![0xAAu8; 64];
        let card = over(&mut memory);
        assert!(!card.write(61, &[1; 4]));
        assert!(!card.zero(64, 1));
        assert!(!card.write(usize::MAX, &[1]));
        assert_eq!(
            card.write_known(60, memory.as_ptr() as usize, 8),
            Wrote::Outside
        );
        assert_eq!(
            card.write_title(usize::MAX - 2, memory.as_ptr() as usize, 8),
            Wrote::Outside
        );
        assert!(memory.iter().all(|&b| b == 0xAA));
    }

    #[test]
    fn title_bytes_go_in_whole_and_an_unreadable_source_goes_in_as_zeros() {
        let title: Vec<u8> = (0..4096u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut memory = vec![0xAAu8; 8192];
        let card = over(&mut memory);
        assert_eq!(
            card.write_known(100, title.as_ptr() as usize + 10, 3000),
            Wrote::Whole
        );
        assert_eq!(&memory[100..3100], &title[10..3010]);
        assert_eq!(
            card.write_title(4096, title.as_ptr() as usize, 4096),
            Wrote::Whole
        );
        assert_eq!(&memory[4096..], &title[..]);
        // The null page is not readable.
        assert_eq!(card.write_title(0, 16, 64), Wrote::Zeros);
        assert_eq!(&memory[..64], &[0; 64]);
        assert_eq!(memory[64], 0xAA);
    }

    #[test]
    fn a_fence_is_counted_on_its_thread() {
        let before = FENCES.get();
        fence();
        fence();
        assert_eq!(FENCES.get() - before, 2);
    }

    /// The part of this file before its tests has no read of the mapping
    /// and no way to hand it out.
    #[test]
    fn nothing_here_reads_the_mapping_or_hands_it_out() {
        let source = include_str!("cardwrite.rs").replace("\r\n", "\n");
        let code = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .expect("the code before the tests");
        assert!(
            code.len() < source.len(),
            "the tests were not found: the check would read its own list"
        );
        for forbidden in [
            "from_raw_parts(",
            "ptr::read",
            ".read()",
            ".read_volatile(",
            ".read_unaligned(",
            "impl std::ops::Deref",
            "impl Deref",
            "pub(crate) data",
            "pub data",
            "fn as_ptr",
            "fn as_mut_ptr",
            "fn data",
            "-> *mut u8",
            "-> *const u8",
            "-> &[u8]",
            "-> &mut [u8]",
            "copy_nonoverlapping(self.data",
            "copy_nonoverlapping(into",
        ] {
            assert!(
                !code.contains(forbidden),
                "`{forbidden}` in cardwrite.rs outside its tests: the mapping is written, never read"
            );
        }
        assert!(
            code.contains("data: NonNull<u8>,"),
            "the pointer stays a private field"
        );
    }

    #[test]
    fn a_buffer_is_mapped_only_on_gpu_upload_heaps_off_wine_under_the_cap_and_with_room() {
        let yes = || true;
        assert_eq!(route(Some(MappedKind::GpuUpload), false, yes, yes), Ok(()));
        assert_eq!(route(None, false, yes, yes), Err(Refused::NoMappedHeaps));
        assert_eq!(
            route(Some(MappedKind::Cvv), false, yes, yes),
            Err(Refused::Cvv)
        );
        assert_eq!(
            route(Some(MappedKind::GpuUpload), true, yes, yes),
            Err(Refused::Wine)
        );
        assert_eq!(
            route(Some(MappedKind::GpuUpload), false, || false, yes),
            Err(Refused::OverCap)
        );
        assert_eq!(
            route(Some(MappedKind::GpuUpload), false, yes, || false),
            Err(Refused::NoRoom)
        );
    }

    #[test]
    fn the_cap_and_the_room_are_asked_only_when_the_rest_passed() {
        let asked = std::cell::Cell::new(0);
        let ask = || {
            asked.set(asked.get() + 1);
            true
        };
        assert!(route(None, false, ask, ask).is_err());
        assert!(route(Some(MappedKind::Cvv), false, ask, ask).is_err());
        assert!(route(Some(MappedKind::GpuUpload), true, ask, ask).is_err());
        assert_eq!(
            asked.get(),
            0,
            "a room check counts what it allows: not asked for nothing"
        );
        assert_eq!(
            route(Some(MappedKind::GpuUpload), false, || false, ask),
            Err(Refused::OverCap)
        );
        assert_eq!(asked.get(), 0, "past the cap, the room is not asked");
        assert!(route(Some(MappedKind::GpuUpload), false, ask, ask).is_ok());
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn the_tally_says_what_was_made_and_each_refusal() {
        let tally = Tally::new();
        assert_eq!(
            tally.words(),
            "0 made (0 MiB); not made: 0 no card memory the CPU maps, 0 the NVAPI route only, 0 under Wine, 0 past the \
             cap, 0 no room on the card, 0 refused by the host"
        );
        tally.made(174 << 20);
        assert!(
            tally.refused(Refused::NoRoom),
            "the first refusal is to be said"
        );
        assert!(!tally.refused(Refused::NoRoom));
        assert!(!tally.refused(Refused::Host));
        assert_eq!(
            tally.words(),
            "1 made (174 MiB); not made: 0 no card memory the CPU maps, 0 the NVAPI route only, 0 under Wine, 0 past the \
             cap, 2 no room on the card, 1 refused by the host"
        );
    }
}
