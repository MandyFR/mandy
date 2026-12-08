//! The card side of the buffer objects of `crate::event_bufobj` (`LEONIDA_EVENT_MEMORY`): each object, at its first use,
//! gets a buffer of its own in the card's memory over a default heap, which stands for its title range
//! ([`place_for`], `crate::port::place_for`); the object's bytes go up from title memory then, and again whole at
//! each close of a write lock on it ([`written`]), through upload memory (`crate::staging`) and a copy queued for
//! the next host submission. Ahead of every submission the copies queued so far go to the copy queue with the other
//! classes' copies in one send ([`take_for_send`], `Host::small_and_heap_send`). Nothing is refreshed, snapshotted, compared or written back:
//! title memory stays the truth of the object, and the card's side is never written by shaders (an object whose
//! list declares shader writes leaves the class, [`let_go`]).
//!
//! The lock protects what the feed holds; upload memory is made with no lock held (every submission takes the
//! lock, [`take_for_send`]) and the range it was made for is worked out again under the lock before it is cut.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::event_bufobj::{Closed, Object};
use crate::staging::{Made, Piece, Staging, Want};

/// An object's card side: a default heap and one buffer over all of it.
struct Card {
    heap: ID3D12Heap,
    buffer: ID3D12Resource,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Card {}
// SAFETY: as above.
unsafe impl Sync for Card {}

/// A copy queued: `len` bytes from `offset` of upload buffer `buffer` (cut from arena `arena`) to the start of
/// `dst`, which is the card side of an object or a taken buffer's copy.
pub(crate) struct Queued {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) arena: Option<usize>,
    pub(crate) dst: ID3D12Resource,
    pub(crate) len: u64,
    /// A readback object's bytes (`crate::copyback`): sent in a list on the host's queue, not on the copy queue
    /// (see [`take_for_send`]).
    pub(crate) graphics: bool,
    /// What the copy carries, for the copy queue's counts: a buffer object's bytes or a taken buffer's.
    pub(crate) class: crate::host::CopyClass,
}

/// What the feed holds, under one lock.
struct Feed {
    /// The objects that have a card side, by start.
    cards: BTreeMap<usize, (Arc<Object>, Arc<Card>)>,
    queued: Vec<Queued>,
    staging: Staging,
}

impl Feed {
    /// Nothing held yet. Its pieces are rounded up to 16 bytes, as the model's (`Staging::new`).
    const fn new() -> Feed {
        Feed {
            cards: BTreeMap::new(),
            queued: Vec::new(),
            staging: Staging::new("upload memory of buffer objects", uploads_made),
        }
    }
}

static FEED: Mutex<Feed> = Mutex::new(Feed::new());

/// Whether copies are queued (asked at every submission).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// Upload buffers made for the feed since the start: arenas, buffers of their own; and their bytes.
static MADE: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

fn uploads_made(arena: bool, bytes: u64) {
    let i = usize::from(!arena);
    MADE[i].fetch_add(1, Ordering::Relaxed);
    MADE[2 + i].fetch_add(bytes, Ordering::Relaxed);
}

fn feed() -> std::sync::MutexGuard<'static, Feed> {
    FEED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Copies `len` bytes of title memory at `src` into `dst` (upload memory of ours); a range the kernel cannot read
/// either is zeros.
fn take(src: usize, dst: *mut u8, len: usize) {
    // SAFETY: `dst` is mapped upload memory of `len` bytes, written only by this thread under the feed's lock.
    let into = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    if !crate::host::read_into(src as *const u8, into) {
        into.fill(0);
    }
}

impl Feed {
    /// The whole of `object`'s title bytes into upload memory, and their copy into `card` queued, in this one
    /// section of the lock. `made`: upload memory made for this object's [`Want`], taken first. `Err`: it needs
    /// upload memory not yet made, and nothing was taken or queued.
    fn queue(&mut self, object: &Object, card: &Card, made: &mut Option<Made>) -> Result<(), Want> {
        self.queue_range(object.start, object.len, &card.buffer, crate::host::CopyClass::Object, made)
    }

    /// `len` bytes of title memory at `start` into upload memory, and their copy into `dst` queued, of `class`.
    fn queue_range(
        &mut self,
        start: usize,
        len: usize,
        dst: &ID3D12Resource,
        class: crate::host::CopyClass,
        made: &mut Option<Made>,
    ) -> Result<(), Want> {
        let Piece { buffer, offset, data, arena } = self.staging.cut_from(len as u64, made)?;
        take(start, data, len);
        self.queued.push(Queued { buffer, offset, arena, dst: dst.clone(), len: len as u64, graphics: false, class });
        QUEUED.store(true, Ordering::Release);
        Ok(())
    }

    /// As [`Feed::queue_range`] for a readback object (`crate::copyback`): the bytes are read into memory of ours
    /// first (upload memory is write-combined), told to the object as what the layer left on the card, and queued
    /// for the host's own queue.
    fn queue_readback(
        &mut self,
        rb: &crate::copyback::readbacks::Readback,
        dst: &ID3D12Resource,
        made: &mut Option<Made>,
    ) -> Result<(), Want> {
        let (start, len) = (rb.start, rb.len);
        let Piece { buffer, offset, data, arena } = self.staging.cut_from(len as u64, made)?;
        let mut beside = vec![0u8; len];
        if !crate::host::read_into(start as *const u8, &mut beside) {
            beside.fill(0);
        }
        // SAFETY: `data` is mapped upload memory of `len` bytes, written only by this thread under the feed's lock.
        unsafe { std::slice::from_raw_parts_mut(data, len) }.copy_from_slice(&beside);
        crate::copyback::readbacks::sent_up(rb, &beside);
        let class = crate::host::CopyClass::Taken;
        self.queued.push(Queued { buffer, offset, arena, dst: dst.clone(), len: len as u64, graphics: true, class });
        QUEUED.store(true, Ordering::Release);
        Ok(())
    }
}

/// Makes `object`'s card side: a default heap of its bytes (64 KiB aligned) and a buffer over all of it, made as the
/// model makes the GPU's copies of title memory (`Host::owned_title_buffer`).
fn make_card(host: &crate::host::Host, object: &Object) -> Result<Card, String> {
    let bytes = (object.len as u64).next_multiple_of(64 << 10);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    unsafe { host.device.CreateHeap(&desc, &mut heap) }.map_err(|e| format!("no default heap of {bytes} bytes: {e}"))?;
    let heap = heap.ok_or("no heap")?;
    let buffer = host.owned_title_buffer(bytes, Some((&heap, 0))).ok_or("no buffer")?;
    let start = object.start;
    crate::host::name(&buffer, || format!("buffer object {start:#x}+{:#x}", object.len));
    Ok(Card { heap, buffer })
}

/// Title memory `[start, start + len)` placed in the card side of the buffer object of the class that holds all of
/// it, made (and filled whole from title memory) at the first ask; `None` leaves the caller to do what it did
/// before (`crate::port::place_for`).
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<crate::inplace::Placed> {
    if !crate::event_memory::on() || !crate::event_bufobj::any() {
        return None;
    }
    let object = crate::event_bufobj::class_holding(start as usize, len as usize)?;
    let host = crate::host::host()?;
    let card = card_of(host, &object)?;
    let bias = start - object.start as u64;
    // SAFETY: a live buffer.
    let gpu = unsafe { card.buffer.GetGPUVirtualAddress() } + bias;
    crate::inplace::counted(window, len);
    Some(crate::inplace::Placed { buffer: card.buffer.clone(), heap: card.heap.clone(), gpu, bias, card_side: true })
}

/// The card side of `object`, made if it has none: its whole range goes up with the feed's lock held, so an
/// unlock is either before it, and inside it, or after it, and queued.
fn card_of(host: &crate::host::Host, object: &Arc<Object>) -> Option<Arc<Card>> {
    let mut made: Option<Made> = None;
    let mut new: Option<Arc<Card>> = None;
    loop {
        let mut feed = feed();
        if let Some((o, card)) = feed.cards.get(&object.start)
            && Arc::ptr_eq(o, object)
        {
            return Some(card.clone());
        }
        // Gone or left the class while upload memory was made: no card side.
        if !object.in_class() {
            return None;
        }
        if new.is_none() {
            // Made under the lock: the host's call is a plain creation and does not wait on a submission.
            match make_card(host, object) {
                Ok(card) => new = Some(Arc::new(card)),
                Err(why) => {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| tracing::warn!("buffer objects: no card side ({why}); mirrored as before (said once)"));
                    return None;
                }
            }
        }
        let card = new.clone()?;
        match feed.queue(object, &card, &mut made) {
            Ok(()) => {
                feed.cards.insert(object.start, (object.clone(), card.clone()));
                drop(feed);
                drop(made);
                crate::event_bufobj::first_use(object.len);
                return Some(card);
            }
            Err(want) => {
                drop(feed);
                drop(made.take());
                match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        crate::event_bufobj::no_upload();
                        return None;
                    }
                }
            }
        }
    }
}

/// A write lock on `object` closed: its whole bytes go up to its card side, and how many. Before its first use
/// (no card side) nothing does.
pub(crate) fn written(object: &Arc<Object>) -> (Closed, usize) {
    let mut made: Option<Made> = None;
    loop {
        let mut feed = feed();
        let Some((o, card)) = feed.cards.get(&object.start).map(|(o, c)| (o.clone(), c.clone())) else {
            return (Closed::BeforeUse, 0);
        };
        if !Arc::ptr_eq(&o, object) {
            return (Closed::BeforeUse, 0);
        }
        match feed.queue(object, &card, &mut made) {
            Ok(()) => return (Closed::Sent, object.len),
            Err(want) => {
                drop(feed);
                drop(made.take());
                match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        crate::event_bufobj::no_upload();
                        return (Closed::BeforeUse, 0);
                    }
                }
            }
        }
    }
}

/// Taken buffers' bytes queued since the start, and those that found no upload memory.
static OWNED_UPS: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// The bytes of title memory under the copy `shadow` of a taken buffer (`crate::wcheap`), now, into upload memory
/// whose copy to the card side is queued for the next host submission, as an object's: its initial data, and the
/// whole buffer at the close of each write lock on it. Read and queued in one section of the feed's lock, so a later
/// upload holds later bytes. Whether they were queued.
pub(crate) fn owned_up(shadow: &crate::shadow::Shadow) -> bool {
    let (start, len, dst) = (shadow.start_at() as usize, shadow.len_of() as usize, shadow.card_buffer());
    let mut made: Option<Made> = None;
    loop {
        let mut feed = feed();
        let queued = match shadow.readback() {
            Some(rb) => feed.queue_readback(rb, dst, &mut made),
            None => feed.queue_range(start, len, dst, crate::host::CopyClass::Taken, &mut made),
        };
        match queued {
            Ok(()) => {
                drop(feed);
                drop(made);
                OWNED_UPS[0].fetch_add(1, Ordering::Relaxed);
                OWNED_UPS[1].fetch_add(len as u64, Ordering::Relaxed);
                return true;
            }
            Err(want) => {
                drop(feed);
                drop(made.take());
                match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        if OWNED_UPS[2].fetch_add(1, Ordering::Relaxed) == 0 {
                            tracing::warn!(
                                start = format_args!("{start:#x}"),
                                len,
                                "taken buffer: its bytes could not go up to its copy, no upload buffer (said once)"
                            );
                        }
                        return false;
                    }
                }
            }
        }
    }
}

/// Taken buffers' uploads since the start: count, bytes, and those with no upload memory.
pub(crate) fn owned_ups() -> [u64; 3] {
    [OWNED_UPS[0].load(Ordering::Relaxed), OWNED_UPS[1].load(Ordering::Relaxed), OWNED_UPS[2].load(Ordering::Relaxed)]
}

/// `object` is gone or left the class: its card side is let go, and the copies placed over it
/// (`crate::shadow::in_place_let_go`) go with it, so the next ask makes the copy of before.
pub(crate) fn let_go(object: &Arc<Object>) {
    let had = {
        let mut feed = feed();
        match feed.cards.get(&object.start) {
            Some((o, _)) if Arc::ptr_eq(o, object) => feed.cards.remove(&object.start),
            _ => None,
        }
    };
    if let Some((_, card)) = had {
        // Queued copies hold their destination; the host keeps the card side until the submissions that use it
        // have finished.
        crate::host::retire(card);
        crate::shadow::in_place_let_go(object.start as u64, object.len as u64);
    }
}

/// Whether copies wait for a submission ([`take_for_send`]).
pub(crate) fn queued() -> bool {
    QUEUED.load(Ordering::Acquire)
}

/// A list that records the copies, and the submission that last carried it.
struct Recorder {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent_in: u64,
}

// SAFETY: D3D12 objects are free-threaded; the recorders are used under their lock only.
unsafe impl Send for Recorder {}

static RECORDERS: Mutex<Vec<Recorder>> = Mutex::new(Vec::new());

/// Ahead of host submission `number`'s lists: every copy queued so far, in the order queued, the staging pieces
/// taken by `number` (the model's `shadow::owned_sends`), for `Host::small_and_heap_send`, which sends them with the
/// other classes' copies on the copy queue in one send, and a readback object's (`graphics`) in a list of the host's
/// queue ([`record`]): a CPU write into one is ordered on the host's queue behind the work that may still be writing
/// it, which no rule of the title's orders against the layer's copies back. Nothing when nothing is queued (always,
/// with the switch off).
pub(crate) fn take_for_send(number: u64) -> Vec<Queued> {
    let mut feed = feed();
    QUEUED.store(false, Ordering::Release);
    let queued = std::mem::take(&mut feed.queued);
    for q in &queued {
        feed.staging.taken(q.arena, number);
    }
    queued
}

/// The readback objects' copies of submission `number` (`queued`, those flagged `graphics`) recorded in one list of
/// the host queue's type, closed: a UAV barrier, then the copies (the model's; the list goes in an
/// `ExecuteCommandLists` of its own, so the card sides are promoted to COPY_DEST by their copies and decay to common
/// at its end, with no transition).
pub(crate) fn record(device: &ID3D12Device, queued: &[Queued], number: u64) -> windows::core::Result<ID3D12CommandList> {
    let finished = crate::host::finished_submission();
    let mut recorders = RECORDERS.lock().unwrap_or_else(|e| e.into_inner());
    let at = match recorders.iter().position(|r| r.sent_in <= finished) {
        Some(at) => {
            let r = &recorders[at];
            // SAFETY: the card is done with what the allocator held.
            unsafe {
                r.allocator.Reset()?;
                r.list.Reset(&r.allocator, None)?;
            }
            at
        }
        None => {
            // SAFETY: plain creation; the list is open.
            let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)? };
            // SAFETY: as above.
            let list: ID3D12GraphicsCommandList = unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)? };
            crate::host::name(&list, || "buffer objects' copies".to_string());
            recorders.push(Recorder { allocator, list, sent_in: 0 });
            recorders.len() - 1
        }
    };
    let list = recorders[at].list.clone();
    crate::cardzones::layer(&list, true, "layer: readback objects' bytes up");
    // SAFETY: the list is open; both buffers of each copy live (kept until `number` has finished); a card side is
    // promoted to COPY_DEST by its first copy (a buffer in COMMON).
    unsafe {
        list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
        for q in queued {
            list.CopyBufferRegion(&q.dst, 0, &q.buffer, q.offset, q.len);
        }
        crate::cardzones::layer_close(&list);
        if let Err(e) = list.Close() {
            // The list is not sent: its marks must not land with another flight.
            crate::cardzones::layer_forget(&list);
            return Err(e);
        }
    }
    recorders[at].sent_in = number;
    list.cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_placed_or_sent_without_the_switch() {
        assert!(place_for(0x1000, 16, false).is_none());
        assert!(!queued());
    }

    /// The buffer objects' pieces stay on 16 bytes (only the fed heap's are cut exactly, `crate::heapfeed`).
    #[test]
    fn the_feeds_pieces_are_rounded_to_16() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let mut feed = Feed::new();
        let Ok(first) = feed.staging.cut_with(20, crate::staging::tests::warp_arena(&device).0) else { panic!("cut") };
        let Ok(next) = feed.staging.cut(20) else { panic!("cut from the current arena") };
        assert_eq!((first.offset, next.offset), (0, 32));
    }

    /// With the switch on, title memory in a buffer object of the class is placed in the object's card side: a copy the
    /// layer fills ahead of the submissions (`card_side`), whose indirect records are batched as a host copy's are
    /// (`crate::draw`), not title memory the card reads in place. Alone in a child: the switch is read once, and the
    /// class is the process's.
    #[test]
    fn a_buffer_objects_placement_is_card_side() {
        const NAME: &str = "objfeed::tests::a_buffer_objects_placement_is_card_side";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_EVENT_MEMORY", "1")]);
        }
        assert!(crate::event_memory::on());
        let Some(_host) = crate::host::host() else { return };
        let bytes: &'static mut [u8] = Box::leak(vec![0u8; 0x1000].into_boxed_slice());
        let start = bytes.as_ptr() as usize;
        let object = Object::new(start, bytes.len(), 0x8, 0x4, crate::event_bufobj::Heap::WcHeap, false);
        assert!(crate::event_bufobj::created(&object).is_empty());
        let placed = place_for(start as u64 + 0x40, 0x100, false).expect("placed in the object's card side");
        assert_eq!(placed.bias, 0x40);
        assert!(placed.card_side, "a buffer object's card side, filled by the layer");
    }

    #[test]
    fn an_object_without_a_card_side_has_nothing_to_send_up() {
        let o = Object::new(0x5000_0000_0000, 0x100, 0x8, 0x4, crate::event_bufobj::Heap::WcHeap, false);
        assert_eq!(written(&o), (Closed::BeforeUse, 0));
        // Letting go what has no card side does nothing.
        let_go(&o);
    }
}
