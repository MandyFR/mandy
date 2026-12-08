//! What the texture block puts ahead of a submission's lists (`LEONIDA_EVENT_MEMORY`): the mip handles' copies
//! (`crate::mips`) and the texture events' uploads (`crate::texevents`); and, later in the submission, the copies of
//! every class to the copy queue ([`Host::small_and_heap_send`]). A list moves a texture of the layer's own for its
//! uses and back to its resting state before it closes ([`HostList::own_use`], [`HostList::own_back`]).
//!
//! The same path as the model's: the pieces' bytes go to the copy queue (`crate::copy_queue`, behind the tile mappings,
//! the host queue going behind them by the submission's own wait) in one send with the buffer objects', the taken
//! buffers' and the fed heap's copies, and each of the others is a submission of its own, sent at once on the host
//! queue (the model's graphics queue) ahead of the submission's lists, not a list among them. Nothing here runs
//! without the switch.

use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::{CopyClass, CopyRef, Host, HostList, legal_for, retire, transition};

/// A list that records, and the submission that last carried it.
struct Recorder {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent_in: u64,
}

// SAFETY: D3D12 objects are free-threaded; the recorders are used under their lock only.
unsafe impl Send for Recorder {}

static RECORDERS: Mutex<Vec<Recorder>> = Mutex::new(Vec::new());

/// Records one list for submission `number` with `record` (open list in, closed after) and gives it back to be
/// sent first.
fn record(
    device: &ID3D12Device,
    number: u64,
    what: &'static str,
    record: impl FnOnce(&ID3D12GraphicsCommandList),
) -> Option<ID3D12CommandList> {
    let finished = super::finished_submission();
    let mut recorders = RECORDERS.lock().unwrap_or_else(|e| e.into_inner());
    let made = (|| -> windows::core::Result<ID3D12CommandList> {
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
                let list: ID3D12GraphicsCommandList =
                    unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)? };
                recorders.push(Recorder { allocator, list, sent_in: 0 });
                recorders.len() - 1
            }
        };
        let list = recorders[at].list.clone();
        super::name(&list, || what.to_string());
        crate::cardzones::layer(&list, true, what);
        record(&list);
        crate::cardzones::layer_close(&list);
        // SAFETY: the list is open and recorded.
        if let Err(e) = unsafe { list.Close() } {
            // The list is not sent: its marks must not land with another flight.
            crate::cardzones::layer_forget(&list);
            return Err(e);
        }
        recorders[at].sent_in = number;
        list.cast()
    })();
    match made {
        Ok(list) => Some(list),
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("event memory: a list of the texture block could not be recorded ({e}) (said once)"));
            None
        }
    }
}

impl Host {
    /// Ahead of submission `number`'s lists, under the submission lock, before the lists' states are prepared: what
    /// the texture block queued, sent in this order, each on its own: the mip handles' copies, the texture events'
    /// uploads. None is among the submission's lists. (The pieces' bytes go with the other copies of the copy queue,
    /// [`Host::small_and_heap_send`].)
    pub(crate) fn event_sends(&self, number: u64) {
        self.send_now(self.mips_send(number));
        self.texture_send(number);
    }

    /// `list`, if any, as a submission of its own on the host queue, ahead of the submission's lists (the model's send
    /// on its graphics queue: its own `ExecuteCommandLists` call, made while the rest of the submission is still
    /// being prepared).
    fn send_now(&self, list: Option<ID3D12CommandList>) {
        let Some(list) = list else { return };
        // Behind the submissions before, as the model's sends are (one thread sends them in queue order): with the
        // submission sender (`Host::send_late`) the last ones may not be on the queue yet, and this send would go ahead
        // of them. Without it nothing is waiting by then; only a send waits, not the submission's preparation.
        super::wait_sent();
        // SAFETY: a closed list of the host queue's type, kept until the submission has finished (its recorder).
        unsafe { self.queue.ExecuteCommandLists(&[Some(list)]) };
        self.card_sent();
    }

    /// Ahead of submission `number`'s lists, under the submission lock (the model's `small_and_heap_send`): the
    /// pieces' bytes (`crate::pieces`), the buffer objects' and taken buffers' bytes (`crate::objfeed`) and the fed
    /// graphics heap's copies (`crate::heapfeed`) go to the copy queue in one send ([`crate::copy_queue::send`], the
    /// model's `copy_send_refs`), in that order, with no COM clone per copy; every host submission from this one on
    /// goes behind them (`crate::copy_queue::behind`). A piece's memory is a chunk of a reserved buffer, mapped on the
    /// host queue (`crate::sparse`): the mappings of every chunk taken so far go out first, and the copy queue goes
    /// behind them. What the copies read and write is kept until this submission has finished.
    ///
    /// A readback object's bytes (`crate::copyback`) stay on the host queue: a UAV barrier and their copies in a list
    /// sent at once on its own, ahead of the submission's lists (the model's, on its graphics queue).
    pub(crate) fn small_and_heap_send(&self, number: u64) {
        let _zone = leonida_tracy::zone!("small_and_heap_send");
        let pieces = crate::pieces::take();
        let owned_all = if crate::objfeed::queued() { crate::objfeed::take_for_send(number) } else { Vec::new() };
        let (owned, up): (Vec<_>, Vec<_>) = owned_all.into_iter().partition(|send| send.graphics);
        let heap = if crate::heapfeed::queued() { crate::heapfeed::take_for_send(number) } else { None };
        let total = pieces.len() + up.len() + heap.as_ref().map_or(0, |(q, _)| q.len());
        if total > 0 {
            if !pieces.is_empty() {
                crate::sparse::send(self);
                crate::copy_queue::behind_tiles(&self.device);
            }
            copies_send(&self.device, number, &pieces, &up, heap.as_ref().map(|(q, b)| (q.as_slice(), b)));
            if !pieces.is_empty() {
                crate::pieces::sent(&pieces);
            }
            // Until this submission has finished (it is counted started), whose queue runs behind the copies: the
            // copies they go into, and the upload buffers of their own (an arena's piece is kept by its arena until
            // then).
            let mut retired_up: Vec<ID3D12Resource> = Vec::new();
            let mut retired_cards: Vec<ID3D12Resource> = Vec::with_capacity(up.len());
            for send in up {
                if send.arena.is_none() {
                    retired_up.push(send.buffer);
                }
                retired_cards.push(send.dst);
            }
            if let Some((queued, _buffer)) = heap {
                for q in queued {
                    if q.arena.is_none() {
                        retired_up.push(q.buffer);
                    }
                }
            }
            if !pieces.is_empty() || !retired_up.is_empty() || !retired_cards.is_empty() {
                retire((pieces, retired_up, retired_cards));
            }
        }
        if owned.is_empty() {
            return;
        }
        match crate::objfeed::record(&self.device, &owned, number) {
            Ok(list) => self.send_now(Some(list)),
            Err(e) => super::fail(format_args!("readback objects' bytes could not be sent up ({e})")),
        }
        // Until this submission has finished, as the copy queue's (the model holds the copies, `keep_small`): the
        // copies they go into, and the upload buffers of their own.
        let mut retired_up: Vec<ID3D12Resource> = Vec::new();
        let mut held: Vec<ID3D12Resource> = Vec::with_capacity(owned.len());
        for send in owned {
            if send.arena.is_none() {
                retired_up.push(send.buffer);
            }
            held.push(send.dst);
        }
        retire((retired_up, held));
    }

    /// The mip handles' queued uploads and card copies (`crate::mips`): one list makes them in the order they were
    /// queued, each texture moved to the copy state it needs (destination, or source for a card copy) from the state
    /// the last op left it in (one never drained is in the copy-destination state, one drained in its resting state,
    /// `crate::texevents::Hosted::rest`), and every texture of the list to its resting state at its end. A texture
    /// that became a handle's is recorded as copied ahead of this submission, becomes the handle's entry if it
    /// waited behind it (`crate::texevents::handle_shows`), and the slots showing the handle are made again
    /// (`crate::texevents::hold` keeps each on its old texture until the new one's copies run before every list that
    /// can read it).
    fn mips_send(&self, number: u64) -> Option<ID3D12CommandList> {
        use crate::mips::Op;
        use crate::texevents::Hosted;
        // The kept textures' look at the card's memory, once a submission.
        crate::mips::submission();
        let ops = crate::mips::take();
        if ops.is_empty() {
            return None;
        }
        struct Seen {
            hosted: std::sync::Arc<Hosted>,
            texture: ID3D12Resource,
            state: D3D12_RESOURCE_STATES,
        }
        // (A texture the host had no memory for has no copy and no state.)
        fn find(seen: &mut Vec<Seen>, hosted: &std::sync::Arc<Hosted>) -> Option<usize> {
            if let Some(i) = seen.iter().position(|s| std::sync::Arc::ptr_eq(&s.hosted, hosted)) {
                return Some(i);
            }
            let texture = hosted.texture(crate::texevents::Maker::Drain)?.clone();
            let state = if hosted.ready() { hosted.rest() } else { D3D12_RESOURCE_STATE_COPY_DEST };
            seen.push(Seen { hosted: hosted.clone(), texture, state });
            Some(seen.len() - 1)
        }
        fn move_to(seen: &mut [Seen], i: usize, state: D3D12_RESOURCE_STATES, barriers: &mut Vec<D3D12_RESOURCE_BARRIER>) {
            if seen[i].state != state {
                barriers.push(transition(&seen[i].texture, seen[i].state, state));
                seen[i].state = state;
            }
        }
        let mut seen: Vec<Seen> = Vec::new();
        let mut shows = Vec::new();
        let mut buffers = Vec::new();
        let list = record(&self.device, number, "layer: mip handles' copies", |list| {
            let mut barriers = Vec::new();
            // SAFETY: an open list; live textures and upload buffers (retired below, held until then), footprints and
            // subresources inside them.
            unsafe {
                for op in &ops {
                    match op {
                        Op::Upload { into, buffer, copies } => {
                            buffers.push(buffer.clone());
                            let Some(i) = find(&mut seen, into) else { continue };
                            move_to(&mut seen, i, D3D12_RESOURCE_STATE_COPY_DEST, &mut barriers);
                            if !barriers.is_empty() {
                                list.ResourceBarrier(&std::mem::take(&mut barriers));
                            }
                            for &(subresource, footprint) in copies {
                                let to = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[i].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: subresource },
                                };
                                let from = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(buffer),
                                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                                };
                                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                            }
                        }
                        Op::Copy { from, into, subresources } => {
                            let (Some(f), Some(i)) = (find(&mut seen, from), find(&mut seen, into)) else {
                                continue;
                            };
                            move_to(&mut seen, f, D3D12_RESOURCE_STATE_COPY_SOURCE, &mut barriers);
                            move_to(&mut seen, i, D3D12_RESOURCE_STATE_COPY_DEST, &mut barriers);
                            if !barriers.is_empty() {
                                list.ResourceBarrier(&std::mem::take(&mut barriers));
                            }
                            for &(source, destination) in subresources {
                                let to = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[i].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: destination },
                                };
                                let from = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[f].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: source },
                                };
                                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                            }
                        }
                        Op::Shows { handle, hosted } => {
                            let _ = find(&mut seen, hosted);
                            shows.push((*handle, hosted.clone()));
                        }
                    }
                }
                for i in 0..seen.len() {
                    let rest = seen[i].hosted.rest();
                    move_to(&mut seen, i, rest, &mut barriers);
                }
                if !barriers.is_empty() {
                    list.ResourceBarrier(&barriers);
                }
            }
        });
        for s in &seen {
            s.hosted.drained();
        }
        for (handle, hosted) in &shows {
            hosted.set_sent(number);
            // One exchanged with no drain's copies behind it waited behind the handle's entry: it is the entry from
            // here on, before the handle's slots are made again below.
            crate::texevents::handle_sent(*handle, hosted);
            // A loaded handle's upload is on the queue ahead of anything sent from here on
            // (`crate::mips::level_image`).
            crate::mips::sent(*handle);
        }
        // Until this submission has finished (it is counted started).
        retire((buffers, seen.into_iter().map(|s| s.texture).collect::<Vec<_>>()));
        drop(ops);
        for (handle, _) in shows {
            let slots = crate::texevents::slots_showing(handle);
            crate::mips::remade(slots.len() as u64);
            for slot in slots {
                crate::descriptor::remake(slot, crate::descriptor::host::By::Drain);
            }
        }
        list
    }

    /// What waits in `crate::texevents`: the slots showing textures whose memory was released keep them for the lists
    /// that may still read them (`crate::texevents::linger`), and are made null last here, once those have finished;
    /// one list moves the textures filled again to the copy state, copies every upload, and moves every texture of
    /// the drain to the shader-read state, where they stay; then the slots the events wrote are made, but those held
    /// on what they showed (`crate::texevents::hold`); then the held slots whose texture's copy now runs before
    /// every list that may read them, or whose texture left the registry.
    fn texture_send(&self, number: u64) {
        if let Some(drained) = crate::texevents::take() {
            self.send_now(self.texture_drain(number, drained));
        }
        let due = crate::texevents::due();
        if !due.is_empty() {
            let began = std::time::Instant::now();
            for handle in due {
                crate::descriptor::mirror_now(handle);
                crate::texevents::tried(handle);
            }
            crate::texevents::flips_took(began.elapsed().as_micros() as u64);
        }
        // Last, so that a slot held on a released texture is flipped first: the slots whose released texture no list
        // reads any more.
        for (handle, hosted) in crate::texevents::lingered(super::finished()) {
            // (A slot shows only a texture that was made.)
            if let Some(texture) = hosted.made()
                && crate::descriptor::unmake_shown(handle, texture)
            {
                crate::slotfree::nulled(
                    handle,
                    false,
                    || "a released texture of the registry".to_string(),
                    || "by the end of a linger".to_string(),
                );
                crate::texevents::nulled();
            }
        }
    }

    /// Ahead of submission `number`'s lists: the uploads of `crate::texevents` into title texture objects' host copies
    /// (the video planes). One list takes each texture from the state the lists submitted so far left it in to the
    /// copy destination state, copies every upload in event order, and takes it back.
    pub(crate) fn object_send(&self, number: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        let _zone = leonida_tracy::zone!("object_send");
        let uploads = crate::texevents::take_objects();
        if uploads.is_empty() {
            return;
        }
        // Each texture is taken once to the copy state and once out of it.
        let mut seen = std::collections::BTreeSet::new();
        let mut to_copy = Vec::new();
        let mut back = Vec::new();
        for u in &uploads {
            if !seen.insert(std::sync::Arc::as_ptr(&u.host) as usize) {
                continue;
            }
            let state = D3D12_RESOURCE_STATES(u.host.state.load(Relaxed) as i32);
            if state != D3D12_RESOURCE_STATE_COPY_DEST {
                to_copy.push(transition(&u.host.texture, state, D3D12_RESOURCE_STATE_COPY_DEST));
                back.push(transition(&u.host.texture, D3D12_RESOURCE_STATE_COPY_DEST, state));
            }
        }
        let list = record(&self.device, number, "layer: uploads into texture objects", |list| {
            // SAFETY: an open list; live textures and upload buffers (retired below, held until then), footprints
            // inside them.
            unsafe {
                if !to_copy.is_empty() {
                    list.ResourceBarrier(&to_copy);
                }
                for u in &uploads {
                    for &(subresource, footprint) in &u.copies {
                        let to = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&u.host.texture),
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: subresource },
                        };
                        let from = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&u.buffer),
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                        };
                        list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                    }
                }
                if !back.is_empty() {
                    list.ResourceBarrier(&back);
                }
            }
        });
        self.send_now(list);
        // Until this submission has finished (it is counted started).
        for u in uploads {
            retire(u.buffer);
            retire(u.host);
        }
    }

    /// [`Host::texture_send`]'s drain of what the events queued.
    fn texture_drain(&self, number: u64, drained: crate::texevents::Drained) -> Option<ID3D12CommandList> {
        // Slots showing a texture whose memory was released keep it for the lists that may still read them
        // (`crate::texevents::linger`).
        for (handle, hosted) in drained.unbind {
            crate::texevents::linger(handle, hosted, number);
        }
        let mut sent = None;
        if !drained.uploads.is_empty() {
            let read = crate::texevents::shader_read();
            // Each texture moves once to the copy state and once out of it, however many uploads of it the drain has.
            let mut seen = std::collections::BTreeSet::new();
            // (Each with its texture, made here if neither the texture thread nor a slot needed it yet; one the host
            // had no memory for has no copy and no state.)
            let textures: Vec<(&crate::texevents::Hosted, &ID3D12Resource)> = drained
                .uploads
                .iter()
                .map(|u| &*u.hosted)
                .filter(|h| seen.insert(std::ptr::from_ref(*h) as usize))
                .filter_map(|h| Some((h, h.texture(crate::texevents::Maker::Drain)?)))
                .collect();
            let to_copy: Vec<D3D12_RESOURCE_BARRIER> =
                textures.iter().filter(|(h, _)| h.ready()).map(|(_, texture)| transition(texture, read, D3D12_RESOURCE_STATE_COPY_DEST)).collect();
            let to_read: Vec<D3D12_RESOURCE_BARRIER> =
                textures.iter().map(|(_, texture)| transition(texture, D3D12_RESOURCE_STATE_COPY_DEST, read)).collect();
            sent = record(&self.device, number, "layer: texture uploads", |list| {
                // SAFETY: an open list; live textures and upload buffers (retired below, held by the drain until
                // then), footprints inside them.
                unsafe {
                    if !to_copy.is_empty() {
                        list.ResourceBarrier(&to_copy);
                    }
                    for upload in &drained.uploads {
                        let Some((buffer, copies)) = upload.copies() else { continue };
                        let Some(texture) = upload.hosted.made() else { continue };
                        for (subresource, footprint) in copies {
                            let to = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(texture),
                                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: subresource },
                            };
                            let from = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(buffer),
                                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
                            };
                            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                        }
                    }
                    if !to_read.is_empty() {
                        list.ResourceBarrier(&to_read);
                    }
                }
            });
            for (h, _) in &textures {
                h.set_sent(number);
            }
        }
        // Until this submission has finished (it is counted started).
        for upload in drained.uploads {
            if let Some(buffer) = upload.buffer() {
                retire(buffer);
            }
        }
        for handle in drained.mirrors {
            crate::descriptor::mirror_now(handle);
        }
        sent
    }
}

/// The buffer objects the lists of a submission used under an open write lock (`used`, list by list in the order of
/// submission), those still in the class: `send` for each. Each object goes up once a submission however many of its
/// lists used it: every upload lands ahead of all of them and reads the same title memory (the model's
/// `sent_objects`).
pub(super) fn open_uses_once(
    used: impl IntoIterator<Item = Vec<std::sync::Arc<crate::event_bufobj::Object>>>,
    mut send: impl FnMut(&std::sync::Arc<crate::event_bufobj::Object>),
) {
    let mut sent_objects = std::collections::HashSet::new();
    for used in used {
        for object in used.iter().filter(|o| o.in_class()) {
            if !sent_objects.insert(std::sync::Arc::as_ptr(object)) {
                continue;
            }
            send(object);
        }
    }
}

/// The copies of `small_and_heap_send`, in one send on the copy queue (the model's `copy_send_refs` call): the
/// pieces', the buffer objects' and taken buffers' (`up`), then the fed heap's into its card buffer (`heap`), with no
/// COM clone per copy; each says whether its upload buffer is an arena, for the fed heap's rows (ours,
/// `LEONIDA_HEAP_SCATTER`: `crate::copy_queue`). Its own function, so that a test reaches it (the model's is inline).
fn copies_send(
    device: &ID3D12Device,
    number: u64,
    pieces: &[super::CopyUp],
    up: &[crate::objfeed::Queued],
    heap: Option<(&[crate::heapfeed::Queued], &ID3D12Resource)>,
) -> bool {
    let total = pieces.len() + up.len() + heap.map_or(0, |(q, _)| q.len());
    let mut copies: Vec<CopyRef<'_>> = Vec::with_capacity(total);
    for c in pieces {
        copies.push(CopyRef {
            class: c.class,
            to: &c.to,
            from: &c.from,
            arena: false,
            offset: c.offset,
            at: c.at,
            len: c.len,
        });
    }
    for send in up {
        copies.push(CopyRef {
            class: send.class,
            to: &send.dst,
            from: &send.buffer,
            arena: send.arena.is_some(),
            offset: send.offset,
            at: 0,
            len: send.len,
        });
    }
    if let Some((queued, buffer)) = heap {
        for q in queued {
            copies.push(CopyRef {
                class: CopyClass::Heap,
                to: buffer,
                from: &q.buffer,
                arena: q.arena.is_some(),
                offset: q.offset,
                at: q.at,
                len: q.len,
            });
        }
    }
    crate::copy_queue::send(device, number, &copies)
}

/// The model's `own_use`, its choice: a texture of the layer's own resting in `rest`, about to be used in a way that
/// needs legal state `wanted`, at `at` in `away` (the list's textures out of their resting state, each with the state
/// it is in) or not there: the states it moves from and to, if it moves, and `away` as it is after the move (`copy`
/// makes the entry of one that leaves its resting state).
fn own_move<T>(away: &mut Vec<(T, u32)>, at: Option<usize>, copy: impl FnOnce() -> T, rest: u32, wanted: u32) -> Option<(u32, u32)> {
    let to = if wanted & !rest == 0 { rest } else { wanted };
    let from = at.map_or(rest, |at| away[at].1);
    match at {
        _ if from == to => return None,
        Some(at) if to == rest => drop(away.swap_remove(at)),
        Some(at) => away[at].1 = to,
        None => away.push((copy(), to)),
    }
    Some((from, to))
}

impl HostList {
    /// A texture of the layer's own (`crate::resource::HostTexture::rest`) is about to be used in this list in a way
    /// that needs legacy state `wanted`: moved there from the state the list has it in, its resting state where that
    /// holds the use. [`HostList::own_back`] brings it back before the list closes, so every list finds it resting.
    /// The list keeps the texture's resource until it is reset (ours: the list's states, which kept it, do not hold
    /// it), and a move changes the list's epoch (ours, see below).
    pub(super) fn own_use(&self, copy: &std::sync::Arc<crate::resource::HostTexture>, wanted: u32) {
        use std::sync::atomic::Ordering;
        let Some(rest) = copy.rest() else { return };
        self.keep_once(&copy.texture);
        let wanted = legal_for(copy.flags(), wanted);
        let (from, to) = {
            let mut away = self.away.lock().unwrap_or_else(|e| e.into_inner());
            let at = away.iter().position(|(c, _)| std::sync::Arc::ptr_eq(c, copy));
            let Some(moved) = own_move(&mut away, at, || copy.clone(), rest, wanted) else { return };
            if at.is_none() {
                self.has_away.store(true, Ordering::Relaxed);
            }
            moved
        };
        // Ours: the caches of entries found readable (`crate::draw`) trust the list's epoch, as the list's states'
        // moves changed it.
        self.changed_something();
        let barrier = transition(&copy.texture, D3D12_RESOURCE_STATES(from as i32), D3D12_RESOURCE_STATES(to as i32));
        // SAFETY: an open list and a live texture.
        unsafe { self.list.ResourceBarrier(&[barrier]) };
    }

    /// Before the close: every texture of the layer's own the list has out of its resting state goes back to it
    /// ([`HostList::own_use`]).
    pub(super) fn own_back(&self) {
        use std::sync::atomic::Ordering;
        if !self.has_away.swap(false, Ordering::Relaxed) {
            return;
        }
        let away = std::mem::take(&mut *self.away.lock().unwrap_or_else(|e| e.into_inner()));
        let barriers: Vec<D3D12_RESOURCE_BARRIER> = away
            .iter()
            .filter_map(|(copy, state)| {
                let rest = copy.rest()?;
                Some(transition(&copy.texture, D3D12_RESOURCE_STATES(*state as i32), D3D12_RESOURCE_STATES(rest as i32)))
            })
            .collect();
        if !barriers.is_empty() {
            // SAFETY: an open list and live textures (`away`).
            unsafe { self.list.ResourceBarrier(&barriers) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A 4x4 texture on the host's device, in legacy state `state`.
    fn own_texture(host: &Host, state: u32) -> ID3D12Resource {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain descriptions that outlive the call.
        unsafe {
            host.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                        Width: 4,
                        Height: 4,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATES(state as i32),
                    None,
                    &mut made,
                )
                .expect("a texture");
        }
        made.expect("a texture")
    }

    /// The model's `own_use`: a use its resting state holds moves nothing; another moves the texture there from where
    /// the list has it (its resting state at first) and notes it away; a use its resting state holds again takes it
    /// back and the note goes.
    #[test]
    fn a_texture_of_the_layers_own_moves_from_where_the_list_has_it() {
        const SHADER_READ: u32 = 0x40 | 0x80;
        const PIXEL_READ: u32 = 0x80;
        const TARGET: u32 = 0x4;
        const COPY_SOURCE: u32 = 0x800;
        let rest = SHADER_READ;
        let mut away: Vec<(u8, u32)> = Vec::new();
        let step = |away: &mut Vec<(u8, u32)>, wanted| {
            let at = away.iter().position(|(c, _)| *c == 7);
            own_move(away, at, || 7, rest, wanted)
        };
        assert_eq!(step(&mut away, PIXEL_READ), None);
        assert!(away.is_empty());
        assert_eq!(step(&mut away, TARGET), Some((rest, TARGET)));
        assert_eq!(away, [(7, TARGET)]);
        assert_eq!(step(&mut away, TARGET), None);
        assert_eq!(step(&mut away, COPY_SOURCE), Some((TARGET, COPY_SOURCE)));
        assert_eq!(away, [(7, COPY_SOURCE)]);
        assert_eq!(step(&mut away, PIXEL_READ), Some((COPY_SOURCE, rest)));
        assert!(away.is_empty());
    }

    /// The model's `small_and_heap_send`: the pieces', the buffer objects' and taken buffers' and the fed heap's copies
    /// go to the copy queue in one send, one list, counted by class.
    #[test]
    fn the_copies_of_every_class_go_in_one_send() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let buffer = |heap, state| crate::copy_queue::tests::warp_buffer(&device, heap, 4096, state);
        let upload = buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = || buffer(D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
        let (piece, object, taken, fed) = (card(), card(), card(), card());
        let pieces =
            [crate::host::CopyUp { class: CopyClass::Pieces, to: piece, from: upload.clone(), offset: 0, at: 0, len: 256 }];
        let queued = |dst: &ID3D12Resource, offset, len, class| crate::objfeed::Queued {
            buffer: upload.clone(),
            offset,
            arena: Some(0),
            dst: dst.clone(),
            len,
            graphics: false,
            class,
        };
        let up = [queued(&object, 256, 512, CopyClass::Object), queued(&taken, 768, 128, CopyClass::Taken)];
        let heap = [crate::heapfeed::Queued { buffer: upload.clone(), offset: 1024, arena: Some(0), at: 2048, len: 64, pieces: 1 }];
        let (sends, lists) = crate::copy_queue::tests::sends_and_lists();
        let classes = crate::copy_queue::tests::classes();
        assert!(copies_send(&device, u64::MAX, &pieces, &up, Some((&heap, &fed))));
        let (sends_now, lists_now) = crate::copy_queue::tests::sends_and_lists();
        assert_eq!(sends_now - sends, 1, "one ExecuteCommandLists");
        assert_eq!(lists_now - lists, 1, "one list");
        let now = crate::copy_queue::tests::classes();
        let by_class: Vec<u64> = now.iter().zip(classes).map(|(n, b)| n - b).collect();
        assert_eq!(by_class, [1, 64, 1, 512, 1, 128, 1, 256]);
        crate::copy_queue::tests::run_all();
    }

    /// The fed heap's copies of two adjacent announcements, cut exactly by its feed (`crate::heapfeed`), queued as one
    /// copy there and sent as a submission sends them: one copy, from an offset of the upload buffer that is not on
    /// 16, and the card buffer holds the title's bytes there and nothing else. Announced the other way round they are
    /// two copies queued and sent (only pieces cut in the order of their places join), with the same bytes.
    #[test]
    fn adjacent_fed_heap_copies_go_as_one_copy_from_an_offset_not_on_16() {
        use crate::copy_queue::tests::{classes, read_back, run_all, warp_buffer};
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title: Vec<u8> = (0..256).map(|i| (i % 255 + 1) as u8).collect();
        let start = title.as_ptr() as usize;
        // A piece of 5 bytes first, which an earlier submission took: the adjacent pieces begin 5 bytes in.
        for (ranges, offsets, copies) in [
            ([(10, 15), (100, 121), (121, 132)], &[5][..], 1),
            ([(10, 15), (121, 132), (100, 121)], &[5, 16][..], 2),
        ] {
            let arena = crate::staging::tests::warp_arena(&device).0;
            let mut queued = crate::heapfeed::queued_for_test(start, &ranges, arena);
            queued.remove(0);
            assert_eq!(queued.iter().map(|q| q.offset).collect::<Vec<_>>(), offsets, "places in the upload buffer");
            let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
            let before = classes();
            assert!(copies_send(&device, u64::MAX, &[], &[], Some((&queued, &card))));
            let now = classes();
            assert_eq!((now[0] - before[0], now[1] - before[1]), (copies, 32), "the heap's copies and bytes");
            run_all();
            let back = read_back(&device, &card, 256);
            assert_eq!(back[100..132], title[100..132], "the title's bytes");
            assert!(back[..100].iter().chain(&back[132..]).all(|&b| b == 0), "nothing else written");
        }
    }

    /// A run of eight announcements of adjacent ranges of the fed heap (odd lengths, cut exactly one after the other
    /// from one arena) is one copy handed to the copy queue and one copy sent, with the run's bytes in the card buffer
    /// and nothing else. The copy queue joined the copies it sends already (`crate::copy_queue::joined`); the feed now
    /// joins them where they are queued (`crate::heapfeed`), so the send is handed one copy instead of eight.
    #[test]
    fn a_run_of_adjacent_fed_heap_announcements_is_one_copy_queued_and_sent() {
        use crate::copy_queue::tests::{classes, copies_queued, read_back, run_all, warp_buffer};
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title: Vec<u8> = (0..512).map(|i| (i % 251 + 1) as u8).collect();
        let start = title.as_ptr() as usize;
        let (mut ranges, mut end) = (Vec::new(), 37);
        for len in [3, 17, 59, 1, 16, 33, 7, 50] {
            ranges.push((end, end + len));
            end += len;
        }
        let arena = crate::staging::tests::warp_arena(&device).0;
        let queued = crate::heapfeed::queued_for_test(start, &ranges, arena);
        let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 512, D3D12_RESOURCE_STATE_COMMON);
        let (handed, before) = (copies_queued(), classes());
        assert!(copies_send(&device, u64::MAX, &[], &[], Some((&queued, &card))));
        let now = classes();
        assert_eq!(copies_queued() - handed, 1, "copies handed to the copy queue");
        assert_eq!((now[0] - before[0], now[1] - before[1]), (1, (end - 37) as u64), "the heap's copies and bytes sent");
        run_all();
        let back = read_back(&device, &card, 512);
        assert_eq!(back[37..end], title[37..end], "the title's bytes");
        assert!(back[..37].iter().chain(&back[end..]).all(|&b| b == 0), "nothing else written");
    }

    /// With `LEONIDA_HEAP_SCATTER` on, the fed heap's copies of announcements of odd places and lengths, cut exactly by
    /// its feed, go up as rows of one dispatch on the compute queue (`crate::copy_queue`), not as copies: the card
    /// buffer holds the title's bytes in the announced ranges, including the bytes of words two ranges share, and
    /// nothing else (the byte between two ranges included).
    #[test]
    fn with_the_scatter_the_fed_heaps_copies_land_as_rows_and_nothing_else() {
        use crate::copy_queue::tests::{
            classes, read_back, run_all, scattered, scattered_since, warp_uav_buffer,
        };
        const NAME: &str = "host::texsend::tests::with_the_scatter_the_fed_heaps_copies_land_as_rows_and_nothing_else";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_HEAP_SCATTER", "1")]);
        }
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let title: Vec<u8> = (0..512).map(|i| (i % 251 + 1) as u8).collect();
        let start = title.as_ptr() as usize;
        let ranges = [
            (3, 10),
            (11, 14),
            (15, 100),
            (101, 333),
            (334, 335),
            (337, 500),
        ];
        let arena = crate::staging::tests::warp_arena(&device).0;
        let queued = crate::heapfeed::queued_for_test(start, &ranges, arena);
        let card = warp_uav_buffer(&device, 512);
        let (before, classes_before) = (scattered(), classes());
        assert!(copies_send(
            &device,
            u64::MAX,
            &[],
            &[],
            Some((&queued, &card))
        ));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.copies, d.rows, d.dispatches, d.refused),
            (1, 6, 6, 1, 0),
            "one send of six rows"
        );
        assert_eq!(
            (d.kept_own, d.kept_other, d.kept_pass),
            (0, 0, 0),
            "none kept as copies"
        );
        assert_eq!(
            classes()[0] - classes_before[0],
            0,
            "no copy of the fed heap recorded"
        );
        run_all();
        let back = read_back(&device, &card, 512);
        let mut expected = vec![0u8; 512];
        for (from, to) in ranges {
            expected[from..to].copy_from_slice(&title[from..to]);
        }
        assert_eq!(
            back, expected,
            "the title's bytes in the ranges, nothing else"
        );
    }

    /// What the feed's join costs where a range is announced again before the submission: the feed joins before the
    /// copy queue leaves out the copies later ones cover. A and B adjacent, then A again: the joined copy AB (20 bytes),
    /// which the later A does not cover whole, and A, which meets it and so begins a second run: 2 copies handed, none
    /// left out, 2 runs, 2 copies of 30 bytes sent (without the join: 3 handed, the first A left out, 1 run, 2 copies of
    /// 20 bytes). A, B, C adjacent, then B again: 2 copies of 40 bytes in 2 runs (without: 4 handed, B left out, 1 run,
    /// 3 copies of 30 bytes). The card holds the same bytes either way. (The model's feed and copy queue do the same.)
    #[test]
    fn a_joined_copy_that_a_later_announcement_covers_in_part_is_sent_whole_in_a_run_before_it() {
        use crate::copy_queue::tests::{classes, copies_queued, left_out, read_back, run_all, runs_of, warp_buffer};
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let start = title.as_ptr() as usize;
        for (ranges, end, expected) in [
            (&[(100, 110), (110, 120), (100, 110)][..], 120, (2, 0, 2, 2, 30)),
            (&[(100, 110), (110, 120), (120, 130), (110, 120)][..], 130, (2, 0, 2, 2, 40)),
        ] {
            let arena = crate::staging::tests::warp_arena(&device).0;
            let queued = crate::heapfeed::queued_for_test(start, ranges, arena);
            let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
            let refs: Vec<CopyRef<'_>> = queued
                .iter()
                .map(|q| CopyRef {
                    class: CopyClass::Heap,
                    to: &card,
                    from: &q.buffer,
                    arena: q.arena.is_some(),
                    offset: q.offset,
                    at: q.at,
                    len: q.len,
                })
                .collect();
            let (handed, left, before) = (copies_queued(), left_out(), classes());
            assert!(copies_send(&device, u64::MAX, &[], &[], Some((&queued, &card))));
            let now = classes();
            let counts = (copies_queued() - handed, left_out() - left, runs_of(&refs), now[0] - before[0], now[1] - before[1]);
            assert_eq!(counts, expected, "copies handed, left out, runs, the heap's copies and bytes sent, of {ranges:?}");
            run_all();
            let back = read_back(&device, &card, 256);
            assert_eq!(back[100..end], title[100..end], "the title's bytes");
            assert!(back[..100].iter().chain(&back[end..]).all(|&b| b == 0), "nothing else written");
        }
    }

    /// With `LEONIDA_EVENT_MEMORY` on, a texture of the layer's own that the list moves (`HostList::settle`, as for a
    /// twin's or a copy's side) is moved by `own_use` in the list itself: noted away, out of the list's states (no
    /// prelude moves it), and taken back by `own_back`.
    #[test]
    fn with_the_switch_a_texture_of_the_layers_own_is_moved_in_the_list() {
        const NAME: &str = "host::texsend::tests::with_the_switch_a_texture_of_the_layers_own_is_moved_in_the_list";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_EVENT_MEMORY", "1")]);
        }
        const SHADER_READ: u32 = 0x40 | 0x80;
        const COPY_SOURCE: u32 = 0x800;
        assert!(crate::event_memory::on());
        let Some(host) = crate::host::host() else { return };
        let copy = Arc::new(crate::resource::HostTexture::at_handle(own_texture(host, SHADER_READ), SHADER_READ));
        let list = host.new_list().expect("a list");
        list.settle(&copy, COPY_SOURCE);
        assert!(list.has_away.load(std::sync::atomic::Ordering::Relaxed), "noted away");
        assert!(list.states.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "not in the list's states");
        list.own_back();
        assert!(list.away.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "taken back");
        list.close();
    }

    /// The model's place of `small_and_heap_send` in a submission: after the preparation that can still queue copies
    /// of the fed heap or of buffer objects (the deferred steps' CPU copies of title memory, `heapfeed::layer_wrote`;
    /// the snapshots; the settle's copies back, `put_changed`) and after the wait for the submissions before (with the
    /// sender), just before the tile mappings' send. Placed earlier, what that preparation queues would go up one
    /// submission late. Read off the source of `Host::submit_for` (no test makes a host submission with the switch).
    #[test]
    fn the_copies_go_after_the_preparation_that_queues_them() {
        let source = include_str!("../host.rs");
        let body = &source[source.find("fn submit_for<'a>").expect("submit_for")..];
        let body = &body[..body.find("
    }
").expect("its end")];
        let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("{what} in submit_for"));
        let send = at("self.small_and_heap_send(this_submission)");
        for before in [
            "list.run_deferred(",
            "crate::shadow::take_snapshots()",
            "self.settle(&mut submitted, WHY_MOST)",
            "texsend::open_uses_once(",
        ] {
            assert!(at(before) < send, "{before} comes before the copies are sent");
        }
        assert!(send < at("crate::sparse::send(self)"), "the copies go just before the tile mappings' send");
    }

    /// A list that moves a texture of the layer's own out of its resting state (or back) changes its epoch, as the
    /// list's states did for any texture: the caches of entries found readable (`crate::draw`, `entry_ready`,
    /// `Listed::ready`) trust the epoch, and an entry cached while the texture rested must be looked at again. A use
    /// its resting state holds moves nothing and keeps the epoch.
    #[test]
    fn a_move_of_a_texture_of_the_layers_own_changes_the_lists_epoch() {
        const SHADER_READ: u32 = 0x40 | 0x80;
        const PIXEL_READ: u32 = 0x80;
        const COPY_SOURCE: u32 = 0x800;
        let Some(host) = crate::host::host() else { return };
        let copy = Arc::new(crate::resource::HostTexture::at_handle(own_texture(host, SHADER_READ), SHADER_READ));
        let list = host.new_list().expect("a list");
        let before = list.epoch();
        list.own_use(&copy, PIXEL_READ);
        assert_eq!(list.epoch(), before, "a use its resting state holds moves nothing");
        list.own_use(&copy, COPY_SOURCE);
        let moved = list.epoch();
        assert_ne!(moved, before, "moved out of its resting state");
        list.own_use(&copy, PIXEL_READ);
        assert_ne!(list.epoch(), moved, "moved back");
        list.own_back();
        list.close();
    }

    /// The model's `sent_objects`: an object k lists of one submission used under an open write lock goes up once,
    /// as every upload lands ahead of all of them and reads the same title memory; another object goes up once too.
    #[test]
    fn an_object_k_lists_used_is_sent_once_a_submission() {
        let heap = crate::event_bufobj::Heap::WcHeap;
        let a = crate::event_bufobj::Object::new(0x7100_0000_0000, 0x1000, 0x8, 0x4, heap, false);
        let b = crate::event_bufobj::Object::new(0x7100_0000_4000, 0x1000, 0x8, 0x4, heap, false);
        let k = 3;
        let mut used: Vec<Vec<Arc<crate::event_bufobj::Object>>> = (0..k).map(|_| vec![a.clone()]).collect();
        used[1].push(b.clone());
        let mut sent: Vec<usize> = Vec::new();
        open_uses_once(used, |object| sent.push(object.start));
        assert_eq!(sent, [a.start, b.start]);
    }
}
