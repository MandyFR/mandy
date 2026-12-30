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

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_RANGE, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12Device, ID3D12Heap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// A mapping of card memory, `len` bytes, with a reference of its own to
/// the buffer it is of: the bytes stay mapped for as long as the value or
/// any clone of it lives, whatever becomes of the other holders of the
/// buffer ([`map_whole`], the one place that makes it).
///
/// Not `Copy`: a clone is a second writer, and is written where it is
/// made. The value orders nothing itself. Whoever writes through clones of
/// one mapping does so under one lock, and runs [`fence`] before that lock
/// is let go (the feed's lock for the fed heap's, `crate::heapfeed`); or
/// each range under the feed's count of writes in flight, fenced before
/// the writer leaves it (`LEONIDA_FED_INPLACE_UNLOCKED`), where two writes
/// of the same bytes at once leave either's.
#[derive(Clone)]
pub(crate) struct CardBytes {
    data: NonNull<u8>,
    len: usize,
    /// Held and never used: the buffer mapped at `data`. `None` only over
    /// memory of a test's own.
    _buffer: Option<ID3D12Resource>,
}

// SAFETY: mapped memory and a reference to a D3D12 buffer, which any
// thread may hold and release; its writers are ordered by their callers'
// locks (the feed's, the owned sends') or counted in flight by the feed,
// and the bytes are plain: writers of the same bytes at once leave some
// writer's byte in each place.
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
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The mapping from its byte `lead` on, for a copy that begins there in its buffer
    /// (`crate::ownedslab`): nothing of what lies before can be written through it. None
    /// where there is nothing behind.
    pub(crate) fn behind(mut self, lead: u64) -> Option<CardBytes> {
        let lead = usize::try_from(lead).ok().filter(|&lead| lead < self.len)?;
        // SAFETY: inside the mapping, checked above.
        self.data = unsafe { self.data.add(lead) };
        self.len -= lead;
        Some(self)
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
    #[cfg_attr(not(any(test, feature = "diagnostics")), allow(dead_code))]
    pub(crate) fn write(&self, at: usize, bytes: &[u8]) -> bool {
        let Some(to) = self.at(at, bytes.len()) else {
            return false;
        };
        // SAFETY: `to` is valid for `bytes.len()` writes (`map_whole`), apart from `bytes`.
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

    /// [`CardBytes::write_known`] with the wide copy
    /// (`crate::safecopy::copy_known_wide`; the caller knows the processor
    /// has AVX2): the same bytes, the same answers.
    pub(crate) fn write_known_wide(&self, at: usize, src: usize, len: usize) -> Wrote {
        let Some(to) = self.at(at, len) else {
            return Wrote::Outside;
        };
        if crate::safecopy::copy_known_wide(src as *const u8, to.as_ptr(), len) {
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
    /// read the source. The reader is given the first byte and no slice
    /// is made over the mapping: a slice could be read by whoever is
    /// handed it, here or further on, with nothing to stop it.
    fn through_reader(to: NonNull<u8>, src: usize, len: usize) -> Wrote {
        // SAFETY: `to` is valid for `len` writes. The reader only stores
        // there (`crate::host::read_title_to`: the copy in place of
        // `crate::safecopy::read`, one string-move instruction, else the
        // kernel's read into it).
        if unsafe { crate::host::read_title_to(src as *const u8, to.as_ptr(), len) } {
            Wrote::Whole
        } else {
            // SAFETY: as above.
            unsafe { std::ptr::write_bytes(to.as_ptr(), 0, len) };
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
    /// Whether a refusal was said already ([`Tally::refused`]).
    said: AtomicBool,
}

impl Tally {
    pub(crate) const fn new() -> Tally {
        Tally {
            made: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            refused: [const { AtomicU64::new(0) }; REFUSALS],
            said: AtomicBool::new(false),
        }
    }

    pub(crate) fn made(&self, bytes: u64) {
        self.made.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes, Relaxed);
    }

    /// Counts `why`; true the first time anything is refused (the caller
    /// says it once), to one caller only when several threads refuse at
    /// once.
    pub(crate) fn refused(&self, why: Refused) -> bool {
        self.refused[why as usize].fetch_add(1, Relaxed);
        !self.said.swap(true, Relaxed)
    }

    /// What was made and what was not, by reason, since the start.
    pub(crate) fn words(&self) -> String {
        format!("{}; not made: {}", self.made_words(), self.refused_words())
    }

    /// What was made since the start: how many, and their bytes.
    pub(crate) fn made_words(&self) -> String {
        format!(
            "{} made ({} MiB)",
            self.made.load(Relaxed),
            self.bytes.load(Relaxed) >> 20
        )
    }

    /// What was not made since the start, by reason.
    pub(crate) fn refused_words(&self) -> String {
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
        refused.join(", ")
    }

    /// For the tests: a tally that holds these counts.
    #[cfg(test)]
    pub(crate) fn of(made: u64, bytes: u64, refused: [u64; REFUSALS]) -> Tally {
        Tally {
            made: AtomicU64::new(made),
            bytes: AtomicU64::new(bytes),
            refused: refused.map(AtomicU64::new),
            said: AtomicBool::new(false),
        }
    }
}

/// Bytes alive in card memory the CPU maps, kept under a cap.
pub(crate) struct Live(AtomicU64);

impl Live {
    pub(crate) const fn new() -> Live {
        Live(AtomicU64::new(0))
    }

    /// Whether `bytes` more stay within `most`: counted if so.
    pub(crate) fn reserve(&self, bytes: u64, most: u64) -> bool {
        let mut now = self.0.load(Relaxed);
        loop {
            if now.saturating_add(bytes) > most {
                return false;
            }
            match self
                .0
                .compare_exchange_weak(now, now + bytes, Relaxed, Relaxed)
            {
                Ok(_) => return true,
                Err(seen) => now = seen,
            }
        }
    }

    /// `bytes` counted by [`Live::reserve`] are gone.
    pub(crate) fn release(&self, bytes: u64) {
        self.0.fetch_sub(bytes, Relaxed);
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.0.load(Relaxed)
    }
}

/// `buffer`, a buffer in card memory the CPU maps: mapped whole, with an
/// empty range of bytes the CPU will load (none). The length is the
/// buffer's own, and the value keeps a reference to the buffer, which is
/// never unmapped: the mapping holds for as long as the value or a clone
/// of it lives, also after every other holder let the buffer go. `None` if
/// the host does not map it (a buffer in memory the CPU cannot map).
pub(crate) fn map_whole(buffer: &ID3D12Resource) -> Option<CardBytes> {
    // SAFETY: a live buffer.
    let len = usize::try_from(unsafe { buffer.GetDesc().Width }).ok()?;
    let none_loaded = D3D12_RANGE { Begin: 0, End: 0 };
    let mut mapped = std::ptr::null_mut();
    // SAFETY: a live buffer; the out pointer is ours.
    unsafe { buffer.Map(0, Some(&raw const none_loaded), Some(&mut mapped)) }.ok()?;
    // The host mapped the buffer's `len` bytes there for the buffer's
    // life, which the reference kept here makes the value's.
    Some(CardBytes {
        data: NonNull::new(mapped.cast())?,
        len,
        _buffer: Some(buffer.clone()),
    })
}

/// A heap of its own in card memory the CPU maps (`GPU_UPLOAD`), for
/// buffers only, `lead + size` bytes, with an unordered-access buffer of
/// `size` bytes (a multiple of 64 KiB) placed at byte `lead` (a multiple of
/// 64 KiB) and mapped whole: `Host::uav_buffer_in_heap`'s shape, so that
/// further buffers placed in the heap show the same bytes from another
/// first byte. Zeroed: the heap is new. `None` if the host refuses the
/// heap, the buffer or the mapping.
pub(crate) fn mapped_uav_heap(
    device: &ID3D12Device,
    size: u64,
    lead: u64,
) -> Option<(ID3D12Resource, ID3D12Heap, CardBytes)> {
    let heap_desc = D3D12_HEAP_DESC {
        SizeInBytes: lead.saturating_add(size).max(1),
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(error) = unsafe { device.CreateHeap(&heap_desc, &mut heap) } {
        crate::nobuffer::said("no heap in card memory the CPU maps", &error, size);
        return None;
    }
    let heap = heap?;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation in a live heap.
    if let Err(error) = unsafe {
        device.CreatePlacedResource(
            &heap,
            lead,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut buffer,
        )
    } {
        crate::nobuffer::said("no unordered-access buffer placed in card memory the CPU maps", &error, size);
        return None;
    }
    let buffer = buffer?;
    let Some(card) = map_whole(&buffer) else {
        tracing::warn!(
            size,
            "host buffers: a buffer in card memory the CPU maps could not be mapped"
        );
        return None;
    };
    Some((buffer, heap, card))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    impl CardBytes {
        /// A mapping over memory that is no buffer's: the tests' own.
        ///
        /// # Safety
        /// `data` is valid for writes of `len` bytes for as long as the
        /// value or a clone of it is written through, and one thread at a
        /// time writes.
        pub(crate) unsafe fn new(data: *mut u8, len: usize) -> Option<CardBytes> {
            Some(CardBytes {
                data: NonNull::new(data)?,
                len,
                _buffer: None,
            })
        }
    }

    /// The value is not `Copy` (this does not compile if it is: both
    /// implementations below would then fit).
    #[test]
    fn a_second_writer_is_a_clone_written_out() {
        trait NotCopy<A> {
            fn held() {}
        }
        impl<T: ?Sized> NotCopy<()> for T {}
        impl<T: ?Sized + Copy> NotCopy<u8> for T {}
        <CardBytes as NotCopy<_>>::held();
        let mut memory = vec![0u8; 8];
        let card = over(&mut memory);
        let second = card.clone();
        assert!(second.write(4, &[7; 4]) && card.write(0, &[5; 4]));
        assert_eq!(memory, [5, 5, 5, 5, 7, 7, 7, 7]);
    }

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

    /// The wide copy lands the same bytes and answers the same as the
    /// one-instruction copy, whatever the length and where the range
    /// begins; a source that cannot be read goes in as zeros by either.
    #[test]
    fn title_bytes_go_in_the_same_by_either_routine() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 7 + i / 256 + 3) as u8).collect();
        for len in (0..=700usize).step_by(7).chain([1023, 1024, 1025, 4095, 4096, 4097, 6000]) {
            for at in [0usize, 1, 13, 31, 32, 39] {
                let src = (at * 5 + len) % 37;
                let (mut one, mut wide) = (vec![0xAAu8; 8192], vec![0xAAu8; 8192]);
                assert_eq!(over(&mut one).write_known(at, title.as_ptr() as usize + src, len), Wrote::Whole);
                assert_eq!(over(&mut wide).write_known_wide(at, title.as_ptr() as usize + src, len), Wrote::Whole, "len {len} at {at}");
                assert!(one == wide, "len {len} at {at}");
                assert_eq!(&wide[at..at + len], &title[src..src + len]);
            }
        }
        let mut memory = vec![0xAAu8; 8192];
        let card = over(&mut memory);
        assert_eq!(card.write_known_wide(8190, title.as_ptr() as usize, 8), Wrote::Outside);
        // The null page is not readable.
        assert_eq!(card.write_known_wide(100, 16, 300), Wrote::Zeros);
        assert_eq!(&memory[100..400], &[0; 300]);
        assert!(memory[..100].iter().chain(&memory[400..]).all(|&b| b == 0xAA));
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
    fn bytes_alive_stay_under_the_cap_and_come_back() {
        let live = Live::new();
        assert!(live.reserve(600, 1000));
        assert!(!live.reserve(500, 1000), "600 + 500 is past the cap");
        assert_eq!(live.bytes(), 600, "a refusal counts nothing");
        assert!(live.reserve(400, 1000), "up to the cap itself");
        live.release(600);
        assert_eq!(live.bytes(), 400);
        assert!(!live.reserve(u64::MAX, 1000), "no overflow");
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
            .split("#[cfg(test)]\npub(crate) mod tests")
            .next()
            .expect("the code before the tests");
        assert!(
            code.len() < source.len(),
            "the tests were not found: the check would read its own list"
        );
        for forbidden in [
            "from_raw_parts(",
            "from_raw_parts_mut(",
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

    /// Outside the tests a mapping is made in one place, `map_whole`, from
    /// the buffer itself: its length is the buffer's, and the value keeps
    /// a reference to the buffer, so the mapping lives as long as any
    /// clone of the value. The maker from a bare pointer is the tests'.
    #[test]
    fn a_mapping_is_made_only_from_its_buffer_and_keeps_it() {
        let source = include_str!("cardwrite.rs").replace("\r\n", "\n");
        let code = source
            .split("#[cfg(test)]\npub(crate) mod tests")
            .next()
            .expect("the code before the tests");
        assert!(code.len() < source.len(), "the tests were not found");
        assert_eq!(
            code.matches("CardBytes {").count(),
            5,
            "the type, its methods, Send, Sync, and one place that makes it"
        );
        assert!(
            !code.contains("unsafe fn new("),
            "a mapping over a bare pointer is made in the tests only"
        );
        let from = code
            .find("pub(crate) fn map_whole(buffer: &ID3D12Resource) -> Option<CardBytes> {")
            .expect("map_whole takes the buffer alone: no length a caller could get wrong");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert!(body.contains("buffer.GetDesc().Width"), "{body}");
        assert!(body.contains("_buffer: Some(buffer.clone()),"), "{body}");
        assert!(
            !code.contains("#[derive(Clone, Copy)]\npub(crate) struct CardBytes"),
            "a copy of the value would be a second writer nobody named"
        );
    }

    /// `fence` runs the processor's store fence where there is one: the
    /// instruction that flushes write-combining buffers. No test can see
    /// the instruction's effect (a kernel call or a locked instruction
    /// drains the buffers too), so its presence is held here.
    #[test]
    fn the_fence_is_the_processors_store_fence() {
        let source = include_str!("cardwrite.rs").replace("\r\n", "\n");
        let from = source
            .find("pub(crate) fn fence() {")
            .expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        let at = |what: &str| {
            assert_eq!(
                lines.iter().filter(|l| **l == what).count(),
                1,
                "`{what}` once, on a line of its own, in:\n{body}"
            );
            lines
                .iter()
                .position(|l| *l == what)
                .expect("counted above")
        };
        let x86 = at("#[cfg(target_arch = \"x86_64\")]");
        let sfence = at("core::arch::x86_64::_mm_sfence()");
        let other = at("#[cfg(not(target_arch = \"x86_64\"))]");
        assert!(x86 < sfence && sfence < other);
        assert!(
            lines[x86 + 1..sfence]
                .iter()
                .all(|l| l.starts_with("//") || *l == "unsafe {"),
            "between the target and the instruction: its comment and its block, nothing that could skip it:\n{body}"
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
        // The two halves, which the minute line says on a line each.
        assert_eq!(tally.made_words(), "1 made (174 MiB)");
        assert_eq!(
            tally.refused_words(),
            "0 no card memory the CPU maps, 0 the NVAPI route only, 0 under Wine, 0 past the cap, 2 no room on the \
             card, 1 refused by the host"
        );
        let set = Tally::of(7, 3 << 20, [1, 2, 3, 4, 5, 6]);
        assert_eq!(
            set.words(),
            "7 made (3 MiB); not made: 1 no card memory the CPU maps, 2 the NVAPI route only, 3 under Wine, 4 past the \
             cap, 5 no room on the card, 6 refused by the host"
        );
    }

    /// Two threads that both meet the first refusal: one of them says it.
    #[test]
    fn the_first_refusal_is_said_once_whatever_threads_refuse() {
        for round in 0..4000 {
            let tally = Tally::new();
            let together = std::sync::Barrier::new(4);
            let said = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            tally.refused(Refused::Host)
                        })
                    })
                    .collect();
                threads
                    .into_iter()
                    .map(|thread| thread.join().expect("the thread"))
                    .filter(|&first| first)
                    .count()
            });
            assert_eq!(said, 1, "round {round}: the first refusal is said once");
            assert!(tally.words().ends_with("4 refused by the host"));
        }
    }

    /// The D3D12 debug layer is turned on in one place of this crate's
    /// tests ([`debug_layer_before_device`]): turned on with a device
    /// alive, it removes that device.
    #[test]
    fn the_tests_turn_the_debug_layer_on_in_one_place() {
        let call = format!("{}{}", ".EnableDebug", "Layer()");
        // (Whatever line ends the checkout gave the file.)
        let here = include_str!("cardwrite.rs").replace("\r\n", "\n");
        assert_eq!(here.matches(&call).count(), 1, "cardwrite.rs");
        let from = here
            .find(&format!("{} fn debug_layer_before_device(", "pub(crate)"))
            .expect("the one place");
        let body = &here[from..from + here[from..].find("\n    }\n").expect("its end")];
        assert_eq!(body.matches(&call).count(), 1, "{body}");
        assert_eq!(
            include_str!("barriers.rs").matches(&call).count(),
            0,
            "barriers.rs"
        );
    }

    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4,
    };
    use windows::core::Interface as _;

    /// What this process's tests know of the D3D12 debug layer. Turning
    /// the layer on removes every device made before without it, so it is
    /// turned on at most once, and only before the first device.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Layer {
        /// No test made a device yet.
        Fresh,
        /// Turned on here: every device made since has it.
        On,
        /// Devices were made without it, or the system does not have it:
        /// it stays off for the rest of the process.
        Without,
    }

    impl Layer {
        /// A test is about to make a device. `ask`: it wants the layer.
        /// `host`: the layer's host exists already, with a device of its
        /// own (it turns the layer on itself when asked). `enable` turns
        /// the layer on and says whether the system has it; it is called
        /// at most once in a process, and never once a device exists.
        /// True if the test's device will have the layer, turned on here.
        pub(crate) fn before_device(
            &mut self,
            ask: bool,
            host: bool,
            enable: impl FnOnce() -> bool,
        ) -> bool {
            if *self == Layer::Fresh {
                *self = if ask && !host && enable() {
                    Layer::On
                } else {
                    Layer::Without
                };
            }
            *self == Layer::On
        }
    }

    #[test]
    fn the_debug_layer_is_turned_on_once_and_only_before_the_first_device() {
        let calls = std::cell::Cell::new(0);
        let has = |there: bool| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                there
            }
        };
        let mut layer = Layer::Fresh;
        assert!(layer.before_device(true, false, has(true)));
        assert!(layer.before_device(true, false, has(true)));
        assert!(
            layer.before_device(false, true, has(true)),
            "on for the process: a later device has it, asked or not"
        );
        assert_eq!(calls.get(), 1, "turned on once");
        // A device made without it: not turned on under that device.
        calls.set(0);
        let mut layer = Layer::Fresh;
        assert!(!layer.before_device(false, false, has(true)));
        assert!(!layer.before_device(true, false, has(true)));
        assert_eq!(
            calls.get(),
            0,
            "a device exists: turning it on would remove it"
        );
        // The host's device exists: the same.
        let mut layer = Layer::Fresh;
        assert!(!layer.before_device(true, true, has(true)));
        assert!(!layer.before_device(true, false, has(true)));
        assert_eq!(calls.get(), 0, "the host has a device");
        // A system without the layer is asked once.
        let mut layer = Layer::Fresh;
        assert!(!layer.before_device(true, false, has(false)));
        assert!(!layer.before_device(true, false, has(false)));
        assert_eq!(calls.get(), 1);
    }

    /// [`Layer::before_device`] for this process, with the real layer:
    /// called by a test before it makes a device of its own. True if the
    /// device will have the D3D12 debug layer, turned on here. What it
    /// does not see: a device another test made without calling it, and a
    /// host made later (which turns the layer on itself when
    /// `LEONIDA_D3D12_DEBUG=1` asks, as it does in the game).
    pub(crate) fn debug_layer_before_device(ask: bool) -> bool {
        static LAYER: std::sync::Mutex<Layer> = std::sync::Mutex::new(Layer::Fresh);
        let mut layer = LAYER.lock().unwrap_or_else(|e| e.into_inner());
        let host = crate::host::host_if_initialized().is_some();
        layer.before_device(ask, host, || {
            let mut debug: Option<ID3D12Debug> = None;
            // SAFETY: a plain query; the layer is turned on before any device of the tests'.
            match unsafe { D3D12GetDebugInterface(&mut debug) }
                .ok()
                .and(debug)
            {
                Some(debug) => {
                    // SAFETY: as above.
                    unsafe { debug.EnableDebugLayer() };
                    true
                }
                None => false,
            }
        })
    }

    /// Whether somebody said that tests may take a real card's device away (`LEONIDA_TEST_LOSES_THE_CARD=1`).
    pub(crate) fn loses_the_real_one() -> bool {
        std::env::var("LEONIDA_TEST_LOSES_THE_CARD").is_ok_and(|v| v.trim() == "1")
    }

    /// Windows' software adapter: the card of a test that takes its device away on purpose. Where there is none it says
    /// so, and the test is left out: a real card never stands in for it.
    pub(crate) fn software_adapter() -> Option<IDXGIAdapter> {
        // SAFETY: plain DXGI calls.
        let adapter = unsafe {
            CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumWarpAdapter())
        };
        if adapter.is_err() {
            eprintln!("SKIPPED a test that loses its card: there is no software adapter here");
        }
        adapter.ok()
    }

    /// Whether the device of the adapter `own` may be taken away on purpose.
    fn may_go(own: LUID, software: Option<LUID>, real_too: bool) -> bool {
        real_too || software == Some(own)
    }

    /// Takes a device away, as a driver or Windows does: whoever has it in this process has lost it. All tests that do so
    /// ask here. It is the software adapter's ([`software_adapter`]), or the process ends before anything is lost.
    pub(crate) fn take_away(device: &ID3D12Device) {
        // SAFETY: plain questions.
        let (own, software) =
            unsafe { (device.GetAdapterLuid(), software_adapter().and_then(|a| Some(a.GetDesc().ok()?.AdapterLuid))) };
        if !may_go(own, software, loses_the_real_one()) {
            eprintln!("a test would have taken a real card's device away (LEONIDA_TEST_LOSES_THE_CARD=1 lets it)");
            std::process::exit(101);
        }
        // SAFETY: Direct3D's own way to try this: this device is gone, and no other process's.
        unsafe { device.cast::<ID3D12Device5>().expect("a device that can be removed").RemoveDevice() };
    }

    #[test]
    fn only_the_software_adapter_is_taken_away() {
        let [software, card] = [1, 2].map(|n| LUID { LowPart: n, HighPart: 0 });
        assert!(may_go(software, Some(software), false));
        assert!(!may_go(card, Some(software), false) && !may_go(card, None, false), "a real card");
        assert!(may_go(card, Some(software), true), "somebody said so");
    }

    /// The hardware adapter and WARP, each with its vendor id and a device, where there is one.
    /// Prints each adapter's vendor and device ids. With `LEONIDA_D3D12_DEBUG=1` the devices
    /// are made with the D3D12 debug layer on, where the system has it and no device was made
    /// before without it ([`debug_layer_before_device`], [`debug_layer_said`]).
    pub(crate) unsafe fn devices() -> Vec<(&'static str, u32, ID3D12Device)> {
        let mut out = Vec::new();
        let asked = crate::host::d3d12_debug_on();
        if !debug_layer_before_device(asked) && asked {
            println!(
                "D3D12 debug layer: asked for and not turned on here (the system does not have it, or a device was made before without it)"
            );
        }
        // SAFETY: plain DXGI and D3D12 calls on objects made here.
        unsafe {
            let dxgi: IDXGIFactory4 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
            let adapters: [(&str, Option<IDXGIAdapter>); 2] = [
                ("hardware", dxgi.EnumAdapters(0).ok()),
                ("WARP", dxgi.EnumWarpAdapter().ok()),
            ];
            for (backend, adapter) in adapters {
                let Some(adapter) = adapter else {
                    println!("{backend}: no adapter");
                    continue;
                };
                let desc = adapter.GetDesc().expect("the adapter's description");
                let vendor = desc.VendorId;
                println!(
                    "{backend}: adapter vendor {vendor:#06x}, device {:#06x}",
                    desc.DeviceId
                );
                let mut device: Option<ID3D12Device> = None;
                if let Err(e) = D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                    println!("{backend} (vendor {vendor:#06x}): no device ({e})");
                    continue;
                }
                out.push((backend, vendor, device.expect("a device")));
            }
        }
        out
    }

    /// What the D3D12 debug layer said on `device` since the last call: each message's
    /// severity (0 corruption, 1 error, 2 warning, 3 info, 4 message), its id and its text.
    /// `None`: the device was made without the layer.
    pub(crate) fn debug_layer_said(device: &ID3D12Device) -> Option<Vec<(i32, i32, String)>> {
        let queue = device.cast::<ID3D12InfoQueue>().ok()?;
        let mut said = Vec::new();
        // SAFETY: each message is read into a buffer of the size the queue reports, then
        // the queue is emptied.
        unsafe {
            for i in 0..queue.GetNumStoredMessages() {
                let mut size = 0;
                if queue.GetMessage(i, None, &mut size).is_err() || size == 0 {
                    continue;
                }
                let mut buffer = vec![0u64; size.div_ceil(8)];
                let message = buffer.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if queue.GetMessage(i, Some(message), &mut size).is_ok() {
                    let m = &*message;
                    let text = std::slice::from_raw_parts(m.pDescription, m.DescriptionByteLength);
                    let text = String::from_utf8_lossy(text);
                    said.push((m.Severity.0, m.ID.0, text.trim_end_matches('\0').to_owned()));
                }
            }
            queue.ClearStoredMessages();
        }
        Some(said)
    }

    /// Prints what the debug layer said on `device` during `what`, and fails on an error or
    /// a corruption message. Says so when the device has no layer: nothing was checked then.
    pub(crate) fn no_debug_layer_error(what: &str, device: &ID3D12Device) {
        let Some(said) = debug_layer_said(device) else {
            println!(
                "{what}: no D3D12 debug layer on this device, its rules were not checked (LEONIDA_D3D12_DEBUG=1 asks for it, where the system has the layer)"
            );
            return;
        };
        println!("{what}: D3D12 debug layer on, {} messages", said.len());
        for (severity, id, text) in &said {
            println!("{what}: debug layer severity {severity}, id {id}: {text}");
        }
        assert!(
            said.iter().all(|&(severity, ..)| severity > 1),
            "{what}: the debug layer reported an error"
        );
    }

    /// Whether `device` has `GPU_UPLOAD` heaps.
    pub(crate) fn gpu_upload(device: &ID3D12Device) -> bool {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        // SAFETY: a plain query into a struct of its size.
        let asked = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS16,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        asked.is_ok() && options.GPUUploadHeapSupported.as_bool()
    }

    fn buffer_desc(len: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: len,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        }
    }

    /// Records one list with `record`, runs it on a queue of its own and waits for it.
    pub(crate) unsafe fn run(device: &ID3D12Device, record: &dyn Fn(&ID3D12GraphicsCommandList)) {
        // SAFETY: plain D3D12 calls on objects made here, waited for before they are dropped.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .expect("a queue");
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .expect("an allocator");
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .expect("a list");
            record(&list);
            list.Close().expect("the list closed");
            queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
            let fence: ID3D12Fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .expect("a fence");
            queue.Signal(&fence, 1).expect("a signal");
            let since = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 && since.elapsed().as_secs() < 30 {
                std::thread::yield_now();
            }
            assert!(
                fence.GetCompletedValue() >= 1 && device.GetDeviceRemovedReason().is_ok(),
                "the list did not run"
            );
        }
    }

    fn committed(
        device: &ID3D12Device,
        heap: D3D12_HEAP_TYPE,
        state: D3D12_RESOURCE_STATES,
        len: u64,
    ) -> ID3D12Resource {
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: heap,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &buffer_desc(len, D3D12_RESOURCE_FLAG_NONE),
                    state,
                    None,
                    &mut buffer,
                )
                .expect("a committed buffer");
        }
        buffer.expect("the buffer")
    }

    /// What the card holds in `[at, at + len)` of `buffer`: copied on the
    /// card into a readback buffer (the PC's memory) and read there.
    pub(crate) unsafe fn card_holds(
        device: &ID3D12Device,
        buffer: &ID3D12Resource,
        at: u64,
        len: u64,
    ) -> Vec<u8> {
        let readback = committed(
            device,
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_STATE_COPY_DEST,
            len,
        );
        // SAFETY: live buffers; the readback buffer is mapped after its copy ran.
        unsafe {
            run(device, &|list| {
                list.CopyBufferRegion(&readback, 0, buffer, at, len)
            });
            let mut data = std::ptr::null_mut();
            readback
                .Map(0, None, Some(&mut data))
                .expect("the readback buffer mapped");
            std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec()
        }
    }

    /// The card copies `bytes` into `buffer` at `at`, from upload memory.
    pub(crate) unsafe fn card_writes(
        device: &ID3D12Device,
        buffer: &ID3D12Resource,
        at: u64,
        bytes: &[u8],
    ) {
        let upload = committed(
            device,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            bytes.len() as u64,
        );
        // SAFETY: live buffers; the upload buffer is written before its copy is recorded.
        unsafe {
            let mut data = std::ptr::null_mut();
            upload
                .Map(0, None, Some(&mut data))
                .expect("the upload buffer mapped");
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
            run(device, &|list| {
                list.CopyBufferRegion(buffer, at, &upload, 0, bytes.len() as u64)
            });
        }
    }

    /// The device tests one at a time: they read and set process-wide
    /// counts (copies alive, writes in place, sends queued), so two at once
    /// would see each other's. Held for the test's length; a failed test
    /// does not keep the others out.
    ///
    /// And the tests that run shaders on the software adapter, for another
    /// reason: d3d10warp.dll (10.0.26100.10248) falls, an access violation
    /// inside its own shader compiler, in the caller's thread or in one of its
    /// own, where two tests give it theirs at once; that ends the whole test
    /// program with 0xC0000005 and no word of a test. (The layer itself never
    /// takes a software adapter where there is a card.)
    pub(crate) fn one_device_test() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        static NAMED: std::sync::Once = std::sync::Once::new();
        NAMED.call_once(the_runtime_named);
        one
    }

    /// The Direct3D 12 runtime `LEONIDA_TEST_D3D12` names for the devices made from here on, as
    /// `620 ..\\D3D12\\`: its SDK version, a space, its folder from the test program's. The one the
    /// layer ships knows features Windows' own does not (tight alignment).
    fn the_runtime_named() {
        use windows::Win32::Graphics::Direct3D12::*;
        let Ok(named) = std::env::var("LEONIDA_TEST_D3D12") else { return };
        let (version, folder) = named.split_once(' ').expect("the SDK's version, a space, its folder");
        let folder = std::ffi::CString::new(folder).expect("its folder");
        // SAFETY: plain calls; the folder's text outlives them.
        unsafe {
            let mut sdk: Option<ID3D12SDKConfiguration1> = None;
            D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut sdk).expect("the choice of a runtime");
            let version = version.parse().expect("the SDK's version");
            let factory: ID3D12DeviceFactory = sdk
                .expect("the choice of a runtime")
                .CreateDeviceFactory(version, windows::core::PCSTR(folder.as_ptr().cast()))
                .expect("that runtime");
            factory.ApplyToGlobalState().expect("that runtime for all devices");
        }
        println!("Direct3D 12 runtime: {named}");
    }

    /// Who names the software adapter has the lock first, or is known to need none: a test that forgets ends the
    /// whole program now and then, with nothing that says which one it was.
    #[test]
    fn who_runs_shaders_on_the_software_adapter_is_alone_on_it() {
        const KNOWN: [(&str, &str); 11] = [
            // Lists of devices: those who run shaders on them have the lock.
            ("barriers.rs", "devices"),
            ("cardwrite.rs", "devices"),
            // In a process of its own.
            ("barriers.rs", "shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device"),
            // No shader: fences, textures, buffers, root signatures.
            ("host.rs", "uses_answered_lately_note_what_uses_noted_one_by_one_do"),
            ("host.rs", "pipelines_answered_lately_note_what_binds_noted_one_by_one_do"),
            ("host.rs", "root_signatures_and_device2_are_kept_per_device"),
            ("rt.rs", "warp_device"),
            ("compact.rs", "warp_device"),
            ("one.rs", "software"),
            // Questions about the card alone.
            ("abilities.rs", "the_software_card_says_it_can_order_and_read_pairs"),
            // The adapter alone: who makes a device on it is found by its own test.
            ("cardwrite.rs", "software_adapter"),
        ];
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let (mut sites, mut alone_on_it) = (0, 0);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("the sources") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let file = path.file_name().unwrap().to_str().unwrap();
                let text = std::fs::read_to_string(&path).expect("a source");
                for (at, _) in text.match_indices(concat!("Enum", "WarpAdapter")) {
                    let from = text[..at].rfind("fn ").expect("a function");
                    let name = text[from + 3..].split(['(', '<']).next().unwrap();
                    let alone = text[from..at].contains("one_device_test()");
                    assert!(alone || KNOWN.contains(&(file, name)), "{}: {name} has not the lock", path.display());
                    (sites, alone_on_it) = (sites + 1, alone_on_it + usize::from(alone));
                }
            }
        }
        assert!(sites >= 10 && alone_on_it >= 2, "{sites} places, {alone_on_it} with the lock: the scan no longer sees them");
    }

    /// References held on `resource`, this call's own left out.
    unsafe fn references(resource: &ID3D12Resource) -> u32 {
        let unknown: windows::core::IUnknown = resource.cast().expect("IUnknown");
        // SAFETY: a live object; one reference taken and given back.
        unsafe {
            (unknown.vtable().AddRef)(unknown.as_raw());
            (unknown.vtable().Release)(unknown.as_raw()) - 1
        }
    }

    /// A mapping keeps its buffer: with the caller's buffer and heap let
    /// go, the bytes are still the card's and can be written, and the
    /// buffer goes when the last clone of the mapping does.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD heaps; run only when no game is running"]
    fn a_mapping_keeps_its_buffer_alive() {
        let _one = crate::cardwrite::tests::one_device_test();
        const LEAD: u64 = 1 << 16;
        const SIZE: u64 = 4 << 20;
        let mut ran = 0;
        // SAFETY: plain D3D12 calls on objects made here.
        unsafe {
            for (backend, vendor, device) in devices() {
                if !gpu_upload(&device) {
                    println!("{backend} (vendor {vendor:#06x}): skipped, no GPU_UPLOAD heaps");
                    continue;
                }
                let (buffer, heap, card) =
                    mapped_uav_heap(&device, SIZE, LEAD).expect("the mapped heap");
                assert_eq!(card.len() as u64, buffer.GetDesc().Width);
                let alone = references(&buffer);
                let second = card.clone();
                assert_eq!(
                    references(&buffer),
                    alone + 1,
                    "{backend}: a clone of the mapping holds the buffer too"
                );
                drop(second);
                assert_eq!(references(&buffer), alone);
                drop(card);
                assert_eq!(
                    references(&buffer),
                    alone - 1,
                    "{backend}: the mapping held a reference to its buffer"
                );
                let card = map_whole(&buffer).expect("mapped again");
                assert_eq!(card.len() as u64, SIZE);
                drop(buffer);
                drop(heap);
                // The caller's references are gone: the mapping's own keeps the bytes.
                assert!(card.zero(0, SIZE as usize));
                assert!(card.write(SIZE as usize - 4, &[1, 2, 3, 4]));
                fence();
                no_debug_layer_error(backend, &device);
                println!("{backend} (vendor {vendor:#06x}): a mapping kept its buffer");
                ran += 1;
            }
        }
        assert!(
            ran > 0,
            "no adapter here has GPU_UPLOAD heaps: nothing was tested"
        );
    }

    /// On the hardware adapter and on WARP, where each has GPU_UPLOAD
    /// heaps: the card reads what was written through the mapping, with no
    /// copy from upload memory; a buffer placed in the heap from another
    /// 64 KiB line shows the same bytes; what the card writes stays beside
    /// what the CPU writes.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD heaps; run only when no game is running"]
    fn the_card_reads_what_was_written_through_the_mapping() {
        let _one = crate::cardwrite::tests::one_device_test();
        const LEAD: u64 = 2 << 16;
        const SIZE: u64 = 64 << 20;
        const AT: usize = (1 << 20) + 12;
        const LEN: usize = 300_000;
        let mut ran = 0;
        // SAFETY: plain D3D12 calls on objects made here; every list is waited for.
        unsafe {
            for (backend, vendor, device) in devices() {
                if !gpu_upload(&device) {
                    println!("{backend} (vendor {vendor:#06x}): skipped, no GPU_UPLOAD heaps");
                    continue;
                }
                let (buffer, heap, card) =
                    mapped_uav_heap(&device, SIZE, LEAD).expect("the mapped heap");
                assert_eq!(card.len(), SIZE as usize);
                let pattern: Vec<u8> = (0..LEN).map(|i| (i * 7 + 3) as u8).collect();
                assert!(card.write(AT, &pattern));
                fence();
                assert_eq!(
                    card_holds(&device, &buffer, AT as u64, LEN as u64),
                    pattern,
                    "{backend}: the card did not read what the CPU wrote"
                );
                // A buffer from one line below the copy's start, as `Shadow::on_element` places them.
                let from = 1u64 << 16;
                let mut other: Option<ID3D12Resource> = None;
                device
                    .CreatePlacedResource(
                        &heap,
                        from,
                        &buffer_desc(
                            LEAD + SIZE - from,
                            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        ),
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut other,
                    )
                    .expect("a buffer placed from another line");
                let other = other.expect("the placed buffer");
                assert_eq!(
                    card_holds(&device, &other, LEAD - from + AT as u64, LEN as u64),
                    pattern,
                    "{backend}: a buffer from another line of the heap does not show the same bytes"
                );
                // The card's own write, then a CPU write elsewhere: both stand.
                let own = vec![0x5Au8; 4096];
                card_writes(&device, &buffer, 8 << 20, &own);
                assert!(card.write(AT, &[0xC3; 64]));
                fence();
                assert_eq!(
                    card_holds(&device, &buffer, 8 << 20, 4096),
                    own,
                    "{backend}: a CPU write elsewhere undid the card's write"
                );
                assert_eq!(card_holds(&device, &buffer, AT as u64, 64), vec![0xC3; 64]);
                assert!(card.zero(AT, 64));
                fence();
                assert_eq!(card_holds(&device, &buffer, AT as u64, 64), vec![0; 64]);
                // The writers the feed and the uploads use, on the real mapping: the copy
                // in place (one instruction storing into write-combined memory), the
                // kernel's read, and zeros for a source that cannot be read.
                let title: Vec<u8> = (0..LEN).map(|i| (i * 11 + 5) as u8).collect();
                assert_eq!(
                    card.write_known(AT, title.as_ptr() as usize, LEN),
                    Wrote::Whole
                );
                fence();
                assert!(
                    card_holds(&device, &buffer, AT as u64, LEN as u64) == title,
                    "{backend}: the card did not read what the copy in place wrote"
                );
                let other_title: Vec<u8> = (0..LEN).map(|i| (i * 13 + 1) as u8).collect();
                assert_eq!(
                    card.write_title(AT, other_title.as_ptr() as usize, LEN),
                    Wrote::Whole
                );
                fence();
                assert!(
                    card_holds(&device, &buffer, AT as u64, LEN as u64) == other_title,
                    "{backend}: the card did not read what the kernel's read wrote"
                );
                // The null page is not readable: zeros, by either writer, and nothing beside.
                assert_eq!(card.write_known(AT, 16, 4096), Wrote::Zeros);
                assert_eq!(card.write_title(AT + 8192, 16, 4096), Wrote::Zeros);
                fence();
                let after = card_holds(&device, &buffer, AT as u64, 16384);
                assert!(after[..4096].iter().all(|&b| b == 0), "{backend}");
                assert!(after[4096..8192] == other_title[4096..8192], "{backend}");
                assert!(after[8192..12288].iter().all(|&b| b == 0), "{backend}");
                assert!(after[12288..] == other_title[12288..16384], "{backend}");
                assert!(
                    !card.write(SIZE as usize - 8, &[0; 16]),
                    "past the buffer's end"
                );
                no_debug_layer_error(backend, &device);
                println!(
                    "{backend} (vendor {vendor:#06x}): the card read what was written through the mapping"
                );
                ran += 1;
            }
        }
        assert!(
            ran > 0,
            "no adapter here has GPU_UPLOAD heaps: nothing was tested"
        );
    }
}
