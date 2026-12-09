//! Constants a list copies on the card into a buffer of its own, for constant views whose bytes only the card holds
//! and that cannot be read where they are: memory the GPU owns (a taken buffer of the write-combined heap,
//! `crate::wcheap`, with event memory) whose view does not lie on 256 bytes of its copy's buffer (a constant
//! view's alignment on the host; the console needs 16) or has no room there. Title memory does not hold those bytes (a
//! GPU copy into a taken buffer is made on the card only, `crate::list` `memory_sides`), so a fill of upload memory at
//! submission would read what the CPU last wrote, or zeros. `crate::draw` asks for them (a table's constant view, a
//! root constant view).
//!
//! After the reference port's host.rs::HostList::card_constants and card_constants_at: one buffer of [`SIZE`] bytes a
//! list, made the first time, used again from its start once the list is reset; `None` when it has no room left.
//! Where ours differs (`docs/event-memory-gaps.md`): the copy waits for everything recorded before it
//! ([`super::place::wait_for_all`], as `HostList::copy_on_card` does) where the reference waits for unordered access;
//! the copy's buffer is put back in the common state after it, so that a later use in the list may promote it again,
//! as our copies on the card do; no list of what the copies read is kept for an order between host queues (the
//! reference's `card_reads`): this host has one host queue; and the buffer has [`TAIL`] bytes past what copies take,
//! so that a root view of the last copy reads inside it.

use std::sync::atomic::AtomicU64;

use super::*;
use crate::shadow::Shadow;

/// The bytes of a list's buffer of constants on the card that copies take.
pub(crate) const SIZE: u64 = 1 << 20;

/// Bytes the buffer has past [`SIZE`], which no copy takes: a root constant view has no size, and one of the last
/// copy reads up to 64 KiB from its start (the host's largest constant buffer), which then lies inside the buffer.
/// (Ours; the reference makes the buffer of [`SIZE`] bytes.)
pub(crate) const TAIL: u64 = 1 << 16;

/// Since the last frame line: what was read from memory the GPU owns on the card (`crate::draw`, `crate::list`), by
/// kind ([`TABLE_AT`] to [`SOURCE_THROUGH`]), each counted once it is recorded. The first four are the reference port's
/// `CARD_CONSTANTS` 3 to 6 (its others count readers of flights' bytes and pieces, not ported); the last three are
/// ours.
static OWNED: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
const KINDS: usize = 7;
/// A table's constant view bound where it is, on 256 bytes of its copy's buffer with the view's room.
pub(crate) const TABLE_AT: usize = 0;
/// A table's constant view copied on the card for not lying on 256 bytes of its copy's buffer.
pub(crate) const TABLE_OFF_256: usize = 1;
/// A table's constant view copied on the card for the view's room in its copy's buffer.
pub(crate) const TABLE_ROOM: usize = 2;
/// A root constant view not on 256 bytes of its copy's buffer, copied on the card.
pub(crate) const ROOT_CARD: usize = 3;
/// A read back (a texture into a buffer) made into the copy on the card.
pub(crate) const READ_BACK_INTO: usize = 4;
/// A copy into a texture that read the copy on the card where it is.
pub(crate) const SOURCE_IN_PLACE: usize = 5;
/// A copy into a texture that read the copy on the card through a buffer of the list's.
pub(crate) const SOURCE_THROUGH: usize = 6;

/// One read of memory the GPU owns recorded on the card, counted as `what` ([`OWNED`]).
pub(crate) fn count(what: usize) {
    OWNED[what].fetch_add(1, Ordering::Relaxed);
}

/// How many were counted as `what` so far (no line takes them in a test).
#[cfg(test)]
pub(crate) fn counted(what: usize) -> u64 {
    OWNED[what].load(Ordering::Relaxed)
}

/// For the taken buffers' frame line (`crate::wcheap::line`): the counts of [`OWNED`] since the last line, per frame.
pub(crate) fn owned_words(frames: f64) -> String {
    let n: [f64; KINDS] = std::array::from_fn(|i| OWNED[i].swap(0, Ordering::Relaxed) as f64 / frames);
    words(n)
}

fn words(n: [f64; KINDS]) -> String {
    format!(
        "constant views of it: tables' {:.1} bound where they are, {:.1} copied on the card for not lying on 256 bytes, \
         {:.1} for the view's room; root views not on 256 bytes {:.1} copied on the card; read backs into it {:.1} made \
         on the card; copies from it into textures {:.1} read in place, {:.1} through a buffer of the list's",
        n[TABLE_AT], n[TABLE_OFF_256], n[TABLE_ROOM], n[ROOT_CARD], n[READ_BACK_INTO], n[SOURCE_IN_PLACE], n[SOURCE_THROUGH]
    )
}

/// A list's buffer of constants on the card, filled by copies on the card: the buffer, the bytes used, and whether it
/// is in the constants' states (it decays to the common state when a submission has run).
#[derive(Default)]
pub(crate) struct CardConstants(Option<(ID3D12Resource, u64, bool)>);

impl CardConstants {
    /// Every submission of the list has run: the buffer is free, and in the common state again.
    pub(crate) fn reset(&mut self) {
        if let Some(c) = self.0.as_mut() {
            (c.1, c.2) = (0, false);
        }
    }

    /// Records into `list` a copy of `len` bytes at `offset` of `source` into the buffer (made by `make`, of [`SIZE`]
    /// and [`TAIL`] bytes, the first time), behind `wait`: the buffer and the byte in it (on 256 bytes) they are at.
    /// `None`, with nothing recorded, for no bytes, no buffer, or no room left in its [`SIZE`] bytes.
    ///
    /// # Safety
    /// `list` is open; `source` is a live buffer that holds `[offset, offset + len)`, in the common state.
    pub(crate) unsafe fn copy(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        make: impl FnOnce(u64) -> Option<ID3D12Resource>,
        wait: impl FnOnce(&ID3D12GraphicsCommandList),
        source: &ID3D12Resource,
        offset: u64,
        len: u64,
    ) -> Option<(ID3D12Resource, u64)> {
        if len == 0 {
            return None;
        }
        let room = len.next_multiple_of(256);
        if self.0.is_none() {
            self.0 = Some((make(SIZE + TAIL)?, 0, false));
        }
        let (buffer, used, readable) = self.0.as_mut()?;
        let buffer: &ID3D12Resource = buffer;
        if *used + room > SIZE {
            return None;
        }
        let at = *used;
        *used += room;
        // Read as a constant buffer (a root view) and through a raw view (a table's constants' twin): every read state
        // a shader's buffer takes.
        let constants = D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER
            | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
            | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        // SAFETY: the caller's; the buffer is live and holds `[at, at + room)` (checked above).
        unsafe {
            if *readable {
                list.ResourceBarrier(&[transition(buffer, constants, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            wait(list);
            list.CopyBufferRegion(buffer, at, source, offset, len);
            // Leonida: the source was promoted to a copy's source, which holds to the end of the call; back to common,
            // so that a later use in the list may promote it again (as `HostList::copy_on_card` does).
            list.ResourceBarrier(&[
                transition(buffer, D3D12_RESOURCE_STATE_COPY_DEST, constants),
                transition(source, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON),
            ]);
        }
        *readable = true;
        Some((buffer.clone(), at))
    }
}

impl HostList {
    /// `len` bytes of host copy `shadow` from title address `address`, copied on the card where the list stands into
    /// its constants buffer: the GPU address of the bytes there (on 256 bytes, for a constant buffer view), or `None`
    /// (no buffer, no room). Title writes reach the copy first, through its refresh, which the caller asks for. After
    /// the reference port's host.rs::HostList::card_constants.
    pub(crate) fn card_constants(&self, shadow: &Shadow, address: u64, len: u64) -> Option<u64> {
        let (buffer, at) = self.card_constants_at(shadow, address, len)?;
        // SAFETY: a live buffer.
        Some(unsafe { buffer.GetGPUVirtualAddress() } + at)
    }

    /// [`HostList::card_constants`], as the buffer and the byte in it (on 256 bytes) the copy is at: what a table's
    /// constant view and its raw twin are made from (`crate::draw`). After the reference port's
    /// host.rs::HostList::card_constants_at.
    pub(crate) fn card_constants_at(&self, shadow: &Shadow, address: u64, len: u64) -> Option<(ID3D12Resource, u64)> {
        let host = host()?;
        let offset = shadow.offset_in(address)?;
        if len == 0 || shadow.left(address) < len {
            return None;
        }
        let make = |size| {
            let buffer = host.uav_buffer(size)?;
            name(&buffer, || "list constants on the card".into());
            Some(buffer)
        };
        // What was written there before (a shader's write, a copy on the card), first.
        // SAFETY: an open list.
        let wait = |list: &ID3D12GraphicsCommandList| unsafe { super::place::wait_for_all(host, list) };
        let mut constants = self.card_constants.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: an open list (a draw of it is being bound); the copy's buffer is live (the caller's refresh keeps it
        // for the list) and holds the range (checked above), in the common state between the layer's uses.
        unsafe { constants.copy(&self.list, make, wait, &shadow.buffer, offset, len) }
    }

    /// The list's constants buffer on the card, if one was made: its host GPU address and the bytes copies took.
    #[cfg(test)]
    pub(crate) fn card_constants_in_use(&self) -> Option<(u64, u64)> {
        let constants = self.card_constants.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a live buffer.
        constants.0.as_ref().map(|(buffer, used, _)| (unsafe { buffer.GetGPUVirtualAddress() }, *used))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copy_queue::tests::{read_back, warp_buffer};

    /// Records `record` into a direct list of the software adapter, runs it and waits until it has run.
    fn run(device: &ID3D12Device, record: impl FnOnce(&ID3D12GraphicsCommandList)) {
        // SAFETY: plain creation, a list recorded by the caller, and a wait for it.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("a direct queue");
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).expect("a list");
            record(&list);
            list.Close().expect("the list closes");
            queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("signalled");
            let began = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(began.elapsed().as_secs() < 60, "the list ran");
                std::thread::yield_now();
            }
        }
    }

    /// The byte at `at` of the source the test copies from.
    fn pattern(at: usize) -> u8 {
        (at % 251) as u8 ^ 0x5a
    }

    /// A buffer on the card of `len` bytes holding [`pattern`], left in the common state by the list that filled it.
    fn source(device: &ID3D12Device, len: u64) -> ID3D12Resource {
        let upload = warp_buffer(device, D3D12_HEAP_TYPE_UPLOAD, len, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: the upload buffer's mapping, `len` bytes.
        unsafe {
            let mut data = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut data)).expect("an upload buffer maps");
            let bytes = std::slice::from_raw_parts_mut(data.cast::<u8>(), len as usize);
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = pattern(i);
            }
            upload.Unmap(0, None);
        }
        let card = warp_buffer(device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_STATE_COMMON);
        // SAFETY: an open list; live buffers of `len` bytes.
        run(device, |list| unsafe { list.CopyBufferRegion(&card, 0, &upload, 0, len) });
        card
    }

    /// Constants copied on the card land on 256 bytes of the list's one buffer, one after the other, each with its own
    /// bytes from where the source holds them (off 256 bytes there), behind the caller's wait; the buffer takes them
    /// up to its last byte of [`SIZE`] and no further; with no room left, or for no bytes, nothing is copied, nothing
    /// is waited for and no other buffer is made (the reference port's one buffer a list); after a reset the buffer is
    /// used again from its start. The buffer is made [`TAIL`] bytes longer than [`SIZE`], so that a root view of the
    /// last copy, which has no size, reads inside it.
    /// Red before: no such copy existed (constant views of memory the GPU owns were filled from title memory); then,
    /// the buffer was made of [`SIZE`] bytes only.
    #[test]
    fn constants_copied_on_the_card_land_on_256_bytes_of_the_lists_one_buffer() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        const BIG: u64 = 1 << 16;
        let from = source(&device, 2 * BIG);
        let made = std::cell::Cell::new(0);
        let asked = std::cell::Cell::new(0);
        let make = |size| {
            made.set(made.get() + 1);
            asked.set(size);
            Some(warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_COMMON))
        };
        let waits = std::cell::Cell::new(0);
        let wait = |_: &ID3D12GraphicsCommandList| waits.set(waits.get() + 1);
        let mut c = CardConstants::default();
        let mut copied = Vec::new();
        let mut full = None;
        run(&device, |list| {
            // SAFETY (all): an open list; the source holds every range asked for, in the common state.
            unsafe {
                copied.push((c.copy(list, make, wait, &from, 0x110, 0x40).expect("a first copy"), 0x110, 0x40));
                copied.push((c.copy(list, make, wait, &from, 0x1234, 0x123).expect("a second copy"), 0x1234, 0x123));
                // Copies of 64 KiB until the buffer has no room for another (1 MiB - 768 bytes hold 15 of them).
                while let Some(at) = c.copy(list, make, wait, &from, 0x10, BIG) {
                    copied.push((at, 0x10, BIG));
                }
                full = Some(waits.get());
                assert!(c.copy(list, make, wait, &from, 0, 0).is_none(), "no bytes");
                assert!(c.copy(list, make, wait, &from, 0, SIZE + 1).is_none(), "more than the buffer holds");
                // What is left (64 KiB - 768 bytes) still takes a smaller copy, on 256 bytes.
                let last = c.copy(list, make, wait, &from, 0x7f0, 0x100).expect("room for 256 bytes");
                copied.push((last, 0x7f0, 0x100));
                // Then the buffer takes copies up to its last byte exactly, and nothing past it.
                let rest = SIZE - (768 + 15 * BIG + 0x100);
                let exact = c.copy(list, make, wait, &from, 0x20, rest).expect("room for the rest, to the last byte");
                copied.push((exact, 0x20, rest));
                assert!(c.copy(list, make, wait, &from, 0, 1).is_none(), "full");
            }
        });
        assert_eq!(made.get(), 1, "one buffer a list");
        assert_eq!(asked.get(), SIZE + TAIL, "made with room past its last copy");
        assert_eq!(full, Some(2 + 15), "nothing waited for when nothing is copied");
        assert_eq!(waits.get(), copied.len(), "a wait before each copy");
        let places: Vec<u64> = copied.iter().map(|((_, at), _, _)| *at).collect();
        // (0x123 bytes take 512.)
        assert_eq!(places[..4], [0, 256, 768, 768 + BIG]);
        assert_eq!(copied.len(), 2 + 15 + 2);
        assert_eq!(places[places.len() - 2..], [768 + 15 * BIG, 768 + 15 * BIG + 0x100]);
        assert!(places.iter().all(|at| at.is_multiple_of(256)));
        assert!(copied.iter().all(|((buffer, _), _, _)| buffer.as_raw() == copied[0].0.0.as_raw()));
        for ((buffer, at), offset, len) in &copied {
            let back = read_back(&device, buffer, at + len);
            let want: Vec<u8> = (0..*len as usize).map(|i| pattern(*offset as usize + i)).collect();
            assert!(back[*at as usize..] == want[..], "{len:#x} bytes from {offset:#x} at {at:#x}");
        }
        // After a reset: the same buffer, from its start, and nothing made.
        c.reset();
        let mut again = None;
        // SAFETY: an open list; the source holds the range, in the common state.
        run(&device, |list| again = unsafe { c.copy(list, make, |_| (), &from, 0x300, 0x20) });
        let (buffer, at) = again.expect("a copy after the reset");
        assert_eq!((buffer.as_raw(), at), (copied[0].0.0.as_raw(), 0));
        assert_eq!(made.get(), 1);
        let back = read_back(&device, &buffer, 0x20);
        assert!(back == (0..0x20).map(|i| pattern(0x300 + i)).collect::<Vec<u8>>());
    }

    /// The frame line's words give each count per frame in its place: the constant views, the read backs into
    /// memory the GPU owns and the copies from it into textures.
    /// Red before: the read backs and the texture copies made were not counted.
    #[test]
    fn the_words_give_each_count_in_its_place() {
        let text = words([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(
            text,
            "constant views of it: tables' 1.0 bound where they are, 2.0 copied on the card for not lying on 256 bytes, \
             3.0 for the view's room; root views not on 256 bytes 4.0 copied on the card; read backs into it 5.0 made \
             on the card; copies from it into textures 6.0 read in place, 7.0 through a buffer of the list's"
        );
    }
}
