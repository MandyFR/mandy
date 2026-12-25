//! The title's host lists recorded on threads of ours
//! (`LEONIDA_DEFERRED_RECORD=1`, off by default).
//!
//! One thread of the title's records a render phase from its first list to
//! its last. Of its time, the layer's own part (tables, constants, views)
//! depends on title memory as it is at the call; the calls into Direct3D and
//! the driver do not: what they are given is known once the layer is done.
//! With the switch on those calls are not made where they are. The recorder
//! of the host list ([`crate::barriers::Recorder`]) writes each as a
//! [`Command`] into a buffer of the list's, and a thread of ours makes them,
//! [`chunk`] commands at a time, in the same order, while the title records
//! on. No phase of the title's is cut, and no list: the host list gets the
//! same calls with the same arguments. From another port (docs/credits.md).
//!
//! # Which lists, and what leaves the buffer
//!
//! Only lists of the title's ([`Stream`] is made in
//! `HostList::mark_title`); the layer's own are recorded where they are.
//! Everything that reaches a title list goes through the recorder, whose
//! `Deref` gives the D3D12 list itself: code the recorder has no method for
//! (a cast to another interface, a raw pointer) makes the commands noted so
//! far at once and records directly until the list is opened again
//! ([`Stream::native`]). Nothing is out of order by forgetting a place; it
//! is only no faster, and the line of counts names the place. Ray-tracing
//! builds and upscalers say they need the list itself ([`Stream::pause`]),
//! and the rest of the list is direct behind them too: a phase that mixes
//! builds and draws would else wait at every build for what it has just
//! noted, and take longer than with nothing noted. With
//! `LEONIDA_DEFERRED_RESUME=1` noting begins again behind each
//! ([`Stream::section`]), for measurements.
//!
//! What the layer puts off or moves by itself is decided before a command is
//! noted, so its order is the same either way: the barriers the recorder
//! owes (`LEONIDA_DEEP_BARRIERS`, `LEONIDA_COPY_BATCH_BARRIERS`,
//! `LEONIDA_DISPATCH_SCOPES`, `LEONIDA_RT_PARALLEL_BLAS`) are noted where
//! they were recorded; the parts of a split dispatch (`LEONIDA_SMART_SPLIT`)
//! and their clamp are commands like others; the timestamps of
//! `LEONIDA_CARD_TIMES` and the markers are noted at their place in the list
//! and not made on the side. Work that is not on a list (the fed heap's and
//! the mips' copies, the view pass, the stages of a submission) is untouched:
//! it runs where it did, and a list reaches the queue only once its last
//! command is made and it is closed ([`Stream::join`]).
//!
//! # What a command holds
//!
//! Values, and references to COM objects of its own; arrays are copied into
//! the buffer. Never a pointer into title memory or a stack. Views of render
//! targets are descriptors a call reads when it is made, so the textures and
//! the descriptions are noted and the thread that makes the call makes the
//! views, in its own descriptors ([`TargetSet`]). The buffers made are kept,
//! with their references, until the list is opened again or given back, which
//! is after the card has run it; the references are let go there, on the
//! thread that does it, never on a thread of ours. So whoever lets go of an
//! object a noted call names, the title or the layer, waits for nothing: the
//! buffer's reference keeps it.
//!
//! # Threads, and why nothing waits for ever
//!
//! A [`Stream`] has two locks: `front`, of the thread that records the list,
//! and `back`, of what waits to be made and who makes it. `front` is taken
//! first, and a thread of ours never takes it. At most one thread makes a
//! list's commands at a time ([`Owner`]), and `back` is not held while it
//! does.
//!
//! - A thread that waits for a list ([`Stream::idle`]) first looks whether a
//!   thread has begun on it. If none has, it makes the commands itself
//!   (`LEONIDA_DEFERRED_HELPS`, on by default): it depends on no free thread.
//!   If one has, that thread is in calls to D3D12, or waits for `back`.
//! - A thread of ours making commands takes no lock of the layer's but short
//!   ones nobody waits under: `back`, its queue's, the state of one command
//!   allocator (`crate::allocators`). It never waits for a list, a fence, a
//!   submission or a thread of the title's. So it ends, and wakes the waiters.
//! - If it panics, the stream is marked, what was left is not made, and the
//!   waiters are woken; the thread that joins the list ends the run with a
//!   message ([`Broken::Panicked`]). The thread itself goes on.
//! - Without helping, the queue of the pool is served by threads that only do
//!   the above, so every list in it is reached.
//! - When the process ends, Windows ends our threads wherever they are, maybe
//!   holding `back`. Nothing the layer runs at that point waits for a list.
//!
//! # The life of a list
//!
//! - Reset: only after the last submission finished. `HostList::clear` waits
//!   for what is left to be made and lets the buffers go ([`Stream::clear`]),
//!   then the list is reset and noting begins ([`Stream::begin`]).
//! - Close: noted as the last thing ([`Stream::close`]). The allocator may
//!   take another list only once the real `Close` was made: the thread that
//!   makes it drops the allocator's [`Closer`](crate::allocators::Closer)
//!   behind it. A `Close` that fails is told by the join, which ends the run
//!   with the message it had before. A lost device is one of its reasons, as
//!   on the thread of the title's: no call in between fails for it.
//! - Let go without a close, or closed and never sent: the recorder's drop
//!   and the clear both wait for the thread at work first.
//! - Joined: a submission joins each list it sends, the longest wait first
//!   where it can help, before anything is given to the queue.

use std::collections::{HashMap, VecDeque};
use std::panic::Location;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, mpsc};
use std::time::Instant;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use crate::barriers::{Global, Texture};

// ---- the switches ----

/// Whether the title's host lists are recorded on threads of ours.
pub(crate) fn on() -> bool {
    crate::perf_flags::deferred_record()
}

/// Commands noted before they are handed over (`LEONIDA_DEFERRED_CHUNK`, 16
/// to 4096).
fn chunk() -> usize {
    static CHUNK: OnceLock<usize> = OnceLock::new();
    *CHUNK.get_or_init(|| chunk_of(std::env::var("LEONIDA_DEFERRED_CHUNK").ok().as_deref()))
}

fn chunk_of(asked: Option<&str>) -> usize {
    asked.and_then(|v| v.trim().parse::<usize>().ok()).map_or(256, |n| n.clamp(16, 4096))
}

/// How many threads: `LEONIDA_DEFERRED_WORKERS` (1 to 16), or a third of the
/// processors, from 2 to 6.
fn workers_of(asked: Option<&str>, processors: usize) -> usize {
    asked.and_then(|v| v.trim().parse::<usize>().ok()).map_or((processors / 3).clamp(2, 6), |n| n.clamp(1, 16))
}

/// Whether a thread that waits for a list nobody has begun on makes its
/// commands itself (`LEONIDA_DEFERRED_HELPS`).
pub(crate) fn helps() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::perf_flags::default_on("LEONIDA_DEFERRED_HELPS").0)
}

/// Whether a list is noted again behind a build or an upscaler
/// (`LEONIDA_DEFERRED_RESUME`).
fn resumes() -> bool {
    crate::perf_flags::deferred_resume()
}

// ---- the commands ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pipe {
    Graphics,
    Compute,
}

/// The root arguments that are one address or handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arg {
    Srv,
    Cbv,
    Uav,
    Table,
}

/// Items in a [`Chunk`]'s data.
#[derive(Clone, Copy)]
pub(crate) struct Items {
    from: u32,
    count: u32,
}

/// One call to make on the host list.
pub(crate) enum Command {
    Heaps([Option<ID3D12DescriptorHeap>; 2], u8),
    Root(Pipe, ID3D12RootSignature),
    Pipeline(ID3D12PipelineState),
    View(Pipe, Arg, u32, u64),
    Constants(Pipe, u32, Items, u32),
    Word(Pipe, u32, u32, u32),
    Dispatch(u32, u32, u32),
    Draw(u32, u32, u32, u32),
    DrawIndexed(u32, u32, u32, i32, u32),
    Mesh(u32, u32, u32),
    Indirect {
        signature: ID3D12CommandSignature,
        most: u32,
        args: ID3D12Resource,
        at: u64,
        count: Option<ID3D12Resource>,
        count_at: u64,
    },
    Topology(i32),
    VertexBuffers(u32, Option<Items>),
    IndexBuffer(Option<D3D12_INDEX_BUFFER_VIEW>),
    Viewports(Items),
    Scissors(Items),
    BlendFactor(Option<[f32; 4]>),
    StencilRef(u32),
    DepthBounds(f32, f32),
    Global(Global),
    Barriers(Box<Enhanced>),
    Legacy(Box<OwnedBarriers>),
    Copy(ID3D12Resource, u64, ID3D12Resource, u64, u64),
    CopyResource(ID3D12Resource, ID3D12Resource),
    CopyTexture(Box<OwnedCopy>),
    Resolve(ID3D12Resource, u32, ID3D12Resource, u32, DXGI_FORMAT),
    Immediate(Items),
    /// The program the list goes on with (`crate::standing`).
    GoesOn((u64, u32)),
    Targets(Box<TargetSet>),
    ClearColour(Box<ClearColour>),
    ClearDepth(Box<ClearDepth>),
    QueryBegin(ID3D12QueryHeap, D3D12_QUERY_TYPE, u32),
    QueryEnd(ID3D12QueryHeap, D3D12_QUERY_TYPE, u32),
    QueryResolve { heap: ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, first: u32, count: u32, to: ID3D12Resource, at: u64 },
    /// Metadata, the bytes, and their number.
    Marker(u32, Items, u32),
    EventBegin(u32, Items, u32),
    EventEnd,
}

/// A `Barrier` call: its barriers, with references to the textures they name.
pub(crate) struct Enhanced {
    globals: Vec<Global>,
    textures: Vec<Texture>,
    _pins: Vec<ID3D12Resource>,
}

impl Enhanced {
    pub(crate) fn new(globals: &[Global], textures: &[Texture]) -> Enhanced {
        let pins = textures
            .iter()
            // SAFETY: each names a live texture, or none.
            .filter_map(|t| unsafe { ID3D12Resource::from_raw_borrowed(&t.resource) }.cloned())
            .collect();
        Enhanced { globals: globals.to_vec(), textures: textures.to_vec(), _pins: pins }
    }
}

/// A `ResourceBarrier` call: the barriers' bytes, which borrow their
/// resources, and references to those.
pub(crate) struct OwnedBarriers {
    barriers: Vec<D3D12_RESOURCE_BARRIER>,
    _pins: Vec<ID3D12Resource>,
}

impl OwnedBarriers {
    pub(crate) fn new(barriers: &[D3D12_RESOURCE_BARRIER]) -> OwnedBarriers {
        let mut pins = Vec::with_capacity(barriers.len());
        let mut copies = Vec::with_capacity(barriers.len());
        for barrier in barriers {
            // SAFETY: the union's member is the type's; the copied bytes hold
            // pointers they never release (`ManuallyDrop`), to resources
            // `pins` refers to for as long.
            unsafe {
                match barrier.Type {
                    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION => pins.extend((*barrier.Anonymous.Transition.pResource).clone()),
                    D3D12_RESOURCE_BARRIER_TYPE_ALIASING => {
                        let aliasing = &barrier.Anonymous.Aliasing;
                        pins.extend((*aliasing.pResourceBefore).clone());
                        pins.extend((*aliasing.pResourceAfter).clone());
                    }
                    _ => pins.extend((*barrier.Anonymous.UAV.pResource).clone()),
                }
                copies.push(std::ptr::read(barrier));
            }
        }
        OwnedBarriers { barriers: copies, _pins: pins }
    }
}

/// A `CopyTextureRegion` call, with references to its two resources.
pub(crate) struct OwnedCopy {
    to: D3D12_TEXTURE_COPY_LOCATION,
    from: D3D12_TEXTURE_COPY_LOCATION,
    at: [u32; 3],
    area: Option<D3D12_BOX>,
    _pins: [Option<ID3D12Resource>; 2],
}

impl OwnedCopy {
    /// # Safety
    /// The locations and the box are readable, and name live resources.
    pub(crate) unsafe fn new(
        to: *const D3D12_TEXTURE_COPY_LOCATION,
        at: [u32; 3],
        from: *const D3D12_TEXTURE_COPY_LOCATION,
        area: Option<*const D3D12_BOX>,
    ) -> OwnedCopy {
        // SAFETY: the caller's; the copied bytes never release the resources.
        unsafe {
            let (to, from) = (std::ptr::read(to), std::ptr::read(from));
            let pins = [(*to.pResource).clone(), (*from.pResource).clone()];
            OwnedCopy { to, from, at, area: area.map(|b| *b), _pins: pins }
        }
    }
}

/// An `OMSetRenderTargets` call by what its views are of: whoever makes the
/// call makes them, in the descriptors of its own thread (`Host::rtv`).
#[derive(Default)]
pub(crate) struct TargetSet {
    pub(crate) colours: Vec<(Option<ID3D12Resource>, Option<D3D12_RENDER_TARGET_VIEW_DESC>)>,
    pub(crate) depth: Option<(ID3D12Resource, Option<D3D12_DEPTH_STENCIL_VIEW_DESC>)>,
}

impl TargetSet {
    pub(crate) fn record(&self, l: &ID3D12GraphicsCommandList) {
        let Some(host) = crate::host::host() else { return };
        let mut rtvs = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); D3D12_SIMULTANEOUS_RENDER_TARGET_COUNT as usize];
        let count = self.colours.len().min(rtvs.len());
        for (slot, (texture, desc)) in self.colours.iter().take(count).enumerate() {
            rtvs[slot] = host.rtv(slot as u32, texture.as_ref(), desc.as_ref());
        }
        let dsv = self.depth.as_ref().map(|(texture, desc)| host.dsv(texture, desc.as_ref()));
        // SAFETY: an open list; the views were just made.
        unsafe {
            l.OMSetRenderTargets(
                count as u32,
                (count > 0).then_some(rtvs.as_ptr()),
                false,
                dsv.as_ref().map(std::ptr::from_ref),
            )
        };
    }
}

/// A `ClearRenderTargetView` call, as [`TargetSet`].
pub(crate) struct ClearColour {
    pub(crate) texture: ID3D12Resource,
    pub(crate) desc: Option<D3D12_RENDER_TARGET_VIEW_DESC>,
    pub(crate) colour: [f32; 4],
    pub(crate) rects: Option<Vec<RECT>>,
}

impl ClearColour {
    fn record(&self, l: &ID3D12GraphicsCommandList) {
        let Some(host) = crate::host::host() else { return };
        let view = host.rtv(0, Some(&self.texture), self.desc.as_ref());
        // SAFETY: an open list, a view just made of a live texture.
        unsafe { l.ClearRenderTargetView(view, &self.colour, self.rects.as_deref()) };
    }
}

/// A `ClearDepthStencilView` call, as [`TargetSet`].
pub(crate) struct ClearDepth {
    pub(crate) texture: ID3D12Resource,
    pub(crate) desc: Option<D3D12_DEPTH_STENCIL_VIEW_DESC>,
    pub(crate) flags: D3D12_CLEAR_FLAGS,
    pub(crate) depth: f32,
    pub(crate) stencil: u8,
    pub(crate) rects: Option<Vec<RECT>>,
}

impl ClearDepth {
    fn record(&self, l: &ID3D12GraphicsCommandList) {
        let Some(host) = crate::host::host() else { return };
        let view = host.dsv(&self.texture, self.desc.as_ref());
        // SAFETY: an open list, a view just made of a live texture.
        unsafe { l.ClearDepthStencilView(view, self.flags, self.depth, self.stencil, self.rects.as_deref()) };
    }
}

/// Commands in order, and the arrays they were given.
#[derive(Default)]
pub(crate) struct Chunk {
    commands: Vec<Command>,
    data: Vec<u64>,
}

impl Chunk {
    /// Copies `items` in.
    pub(crate) fn stash<T: Copy>(&mut self, items: &[T]) -> Items {
        const { assert!(align_of::<T>() <= 8) };
        // SAFETY: plain readable items.
        unsafe { self.stash_raw(items.as_ptr().cast(), size_of_val(items), items.len() as u32) }
    }

    /// Copies `bytes` bytes at `from` in, as `count` items.
    ///
    /// # Safety
    /// They are readable, and `count` items of the type they are read back as
    /// ([`Chunk::items`]).
    pub(crate) unsafe fn stash_raw(&mut self, from: *const u8, bytes: usize, count: u32) -> Items {
        let at = self.data.len();
        self.data.resize(at + bytes.div_ceil(8), 0);
        // SAFETY: the caller's; into as many fresh bytes of the vector.
        unsafe { std::ptr::copy_nonoverlapping(from, self.data.as_mut_ptr().add(at).cast::<u8>(), bytes) };
        Items { from: at as u32, count }
    }

    /// The items of `span`, which [`Chunk::stash`] gave for `T`s.
    fn items<T: Copy>(&self, span: Items) -> &[T] {
        // SAFETY: that many `T`s were copied there, 8-aligned.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr().add(span.from as usize).cast::<T>(), span.count as usize) }
    }

    fn issue(&self, list: &ID3D12GraphicsCommandList7) {
        for command in &self.commands {
            self.issue_one(command, list);
        }
    }

    fn issue_one(&self, command: &Command, l: &ID3D12GraphicsCommandList7) {
        // SAFETY: an open list, used by this thread alone (`Owner`); every
        // object is referred to by the command, every array the chunk's.
        unsafe {
            match command {
                Command::Heaps(heaps, n) => l.SetDescriptorHeaps(&heaps[..usize::from(*n)]),
                Command::Root(Pipe::Compute, root) => l.SetComputeRootSignature(root),
                Command::Root(Pipe::Graphics, root) => l.SetGraphicsRootSignature(root),
                Command::Pipeline(pipeline) => l.SetPipelineState(pipeline),
                Command::View(pipe, kind, p, v) => view(l, *pipe, *kind, *p, *v),
                Command::Constants(pipe, p, span, at) => {
                    let words = self.items::<u32>(*span);
                    let (count, from) = (words.len() as u32, words.as_ptr().cast());
                    match pipe {
                        Pipe::Compute => l.SetComputeRoot32BitConstants(*p, count, from, *at),
                        Pipe::Graphics => l.SetGraphicsRoot32BitConstants(*p, count, from, *at),
                    }
                }
                Command::Word(Pipe::Compute, p, value, at) => l.SetComputeRoot32BitConstant(*p, *value, *at),
                Command::Word(Pipe::Graphics, p, value, at) => l.SetGraphicsRoot32BitConstant(*p, *value, *at),
                Command::Dispatch(x, y, z) => l.Dispatch(*x, *y, *z),
                Command::Draw(count, instances, first, first_instance) => {
                    l.DrawInstanced(*count, *instances, *first, *first_instance)
                }
                Command::DrawIndexed(count, instances, first, base, first_instance) => {
                    l.DrawIndexedInstanced(*count, *instances, *first, *base, *first_instance)
                }
                Command::Mesh(x, y, z) => l.DispatchMesh(*x, *y, *z),
                Command::Indirect { signature, most, args, at, count, count_at } => {
                    l.ExecuteIndirect(signature, *most, args, *at, count.as_ref(), *count_at)
                }
                Command::Topology(topology) => l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(*topology)),
                Command::VertexBuffers(first, span) => {
                    l.IASetVertexBuffers(*first, span.map(|span| self.items::<D3D12_VERTEX_BUFFER_VIEW>(span)))
                }
                Command::IndexBuffer(view) => l.IASetIndexBuffer(view.as_ref().map(std::ptr::from_ref)),
                Command::Viewports(span) => l.RSSetViewports(self.items::<D3D12_VIEWPORT>(*span)),
                Command::Scissors(span) => l.RSSetScissorRects(self.items::<RECT>(*span)),
                Command::BlendFactor(factor) => l.OMSetBlendFactor(factor.as_ref()),
                Command::StencilRef(reference) => l.OMSetStencilRef(*reference),
                Command::DepthBounds(min, max) => l.OMSetDepthBounds(*min, *max),
                Command::Global(global) => crate::barriers::record(l, &[*global], &[]),
                Command::Barriers(b) => crate::barriers::record(l, &b.globals, &b.textures),
                Command::Legacy(b) => l.ResourceBarrier(&b.barriers),
                Command::Copy(to, at, from, offset, len) => l.CopyBufferRegion(to, *at, from, *offset, *len),
                Command::CopyResource(to, from) => l.CopyResource(to, from),
                Command::CopyTexture(c) => {
                    let [x, y, z] = c.at;
                    l.CopyTextureRegion(&c.to, x, y, z, &c.from, c.area.as_ref().map(std::ptr::from_ref))
                }
                Command::Resolve(to, to_sub, from, from_sub, format) => {
                    l.ResolveSubresource(to, *to_sub, from, *from_sub, *format)
                }
                Command::Immediate(span) => {
                    let writes = self.items::<D3D12_WRITEBUFFERIMMEDIATE_PARAMETER>(*span);
                    l.WriteBufferImmediate(writes.len() as u32, writes.as_ptr(), None)
                }
                Command::GoesOn(mark) => crate::standing::goes_on(l, *mark),
                Command::Targets(set) => set.record(l),
                Command::ClearColour(clear) => clear.record(l),
                Command::ClearDepth(clear) => clear.record(l),
                Command::QueryBegin(heap, kind, index) => l.BeginQuery(heap, *kind, *index),
                Command::QueryEnd(heap, kind, index) => l.EndQuery(heap, *kind, *index),
                Command::QueryResolve { heap, kind, first, count, to, at } => {
                    l.ResolveQueryData(heap, *kind, *first, *count, to, *at)
                }
                Command::Marker(metadata, span, size) => {
                    l.SetMarker(*metadata, Some(self.items::<u8>(*span).as_ptr().cast()), *size)
                }
                Command::EventBegin(metadata, span, size) => {
                    l.BeginEvent(*metadata, Some(self.items::<u8>(*span).as_ptr().cast()), *size)
                }
                Command::EventEnd => l.EndEvent(),
            }
        }
    }

    fn clear(&mut self) {
        self.commands.clear();
        self.data.clear();
    }
}

/// Sets one root argument.
///
/// # Safety
/// An open list with the parameter's root signature set.
pub(crate) unsafe fn view(l: &ID3D12GraphicsCommandList, pipe: Pipe, kind: Arg, p: u32, v: u64) {
    // SAFETY: the caller's.
    unsafe {
        match (pipe, kind) {
            (Pipe::Compute, Arg::Srv) => l.SetComputeRootShaderResourceView(p, v),
            (Pipe::Compute, Arg::Cbv) => l.SetComputeRootConstantBufferView(p, v),
            (Pipe::Compute, Arg::Uav) => l.SetComputeRootUnorderedAccessView(p, v),
            (Pipe::Compute, Arg::Table) => l.SetComputeRootDescriptorTable(p, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: v }),
            (Pipe::Graphics, Arg::Srv) => l.SetGraphicsRootShaderResourceView(p, v),
            (Pipe::Graphics, Arg::Cbv) => l.SetGraphicsRootConstantBufferView(p, v),
            (Pipe::Graphics, Arg::Uav) => l.SetGraphicsRootUnorderedAccessView(p, v),
            (Pipe::Graphics, Arg::Table) => l.SetGraphicsRootDescriptorTable(p, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: v }),
        }
    }
}

// ---- the stream of a list ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Mode {
    /// Calls are made where they are.
    #[default]
    Direct,
    /// Calls are noted.
    Noting,
    /// The close is noted, and not joined yet.
    Closing,
}

/// The recording thread's side.
#[derive(Default)]
struct Front {
    mode: Mode,
    open: Chunk,
    /// Commands noted since the list was opened.
    noted: u64,
    /// [`Section`]s open: calls are made directly while there is one.
    sections: u32,
}

/// Why a list cannot be sent.
#[derive(Debug)]
pub(crate) enum Broken {
    /// Its `Close` failed: a command in it was invalid, or the device is lost.
    Close(windows::core::Error),
    /// Making its commands panicked.
    Panicked,
}

#[derive(Default)]
enum Close {
    #[default]
    None,
    Asked,
    Done(windows::core::Result<()>),
}

/// Who makes what waits: `busy` from the moment it is handed over until all
/// of it is made, `at_work` once a thread has taken it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Owner {
    busy: bool,
    at_work: bool,
}

impl Owner {
    /// Something was handed over: whether a thread is to be asked for it.
    fn handed(&mut self) -> bool {
        !std::mem::replace(&mut self.busy, true)
    }

    /// Whether the caller is the one to make what waits.
    fn taken(&mut self) -> bool {
        let take = self.busy && !self.at_work;
        self.at_work |= take;
        take
    }
}

/// The side of whoever makes the commands.
#[derive(Default)]
struct Back {
    queued: VecDeque<Chunk>,
    owner: Owner,
    /// The thread of ours at work, for [`raise`].
    worker: Option<usize>,
    close: Close,
    /// Lets the allocator take another list, dropped behind the close.
    closer: Option<crate::allocators::Closer>,
    panicked: bool,
    /// Made, kept for the references in them until the list is opened again.
    made: Vec<Chunk>,
    spare: Vec<Chunk>,
}

/// Emptied chunks a list keeps.
const SPARE: usize = 4;

/// What a host list of the title's notes, and the list it is made on.
pub(crate) struct Stream {
    list: ID3D12GraphicsCommandList7,
    front: Mutex<Front>,
    back: Mutex<Back>,
    moved: Condvar,
    /// Panics at the next chunk made.
    #[cfg(test)]
    panics: AtomicBool,
}

// SAFETY: D3D12 objects may be used from any thread; the list, which may not
// be by two at once, is used by the thread `Owner` names, or by the recording
// thread once there is none (the module's notes). The raw pointers in the
// commands are to objects the commands refer to.
unsafe impl Send for Stream {}
// SAFETY: as above.
unsafe impl Sync for Stream {}

impl Stream {
    pub(crate) fn new(list: ID3D12GraphicsCommandList7) -> Arc<Stream> {
        Arc::new(Stream {
            list,
            front: Mutex::default(),
            back: Mutex::default(),
            moved: Condvar::new(),
            #[cfg(test)]
            panics: AtomicBool::new(false),
        })
    }

    fn front(&self) -> MutexGuard<'_, Front> {
        self.front.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn back(&self) -> MutexGuard<'_, Back> {
        self.back.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until nothing is left to make, making it here if no thread has
    /// begun on it.
    fn idle<'a>(&'a self, mut back: MutexGuard<'a, Back>) -> MutexGuard<'a, Back> {
        while back.owner.busy {
            if helps() && back.owner.taken() {
                count(HELPED, 1);
                self.make(back);
                back = self.back();
                continue;
            }
            if let Some(worker) = back.worker {
                raise(worker);
            }
            back = self.moved.wait(back).unwrap_or_else(|e| e.into_inner());
        }
        back
    }

    /// The list was opened: its calls are noted from here.
    pub(crate) fn begin(&self) {
        let mut front = self.front();
        debug_assert!(front.mode == Mode::Direct, "a list opened with its last recording not cleared");
        (front.mode, front.noted, front.sections) = (Mode::Noting, 0, 0);
        front.open.clear();
        count(OPENED, 1);
    }

    /// Notes what `make` gives. False, with nothing done, where calls are
    /// made directly: the caller makes it.
    #[inline]
    pub(crate) fn note(self: &Arc<Stream>, make: impl FnOnce(&mut Chunk) -> Command) -> bool {
        let mut front = self.front();
        if front.mode != Mode::Noting || front.sections > 0 {
            return false;
        }
        // One in so many is timed, for all of them.
        let started = (front.noted.is_multiple_of(TIMED_EVERY) && crate::phasestats::on()).then(Instant::now);
        let command = make(&mut front.open);
        front.open.commands.push(command);
        front.noted += 1;
        if let Some(started) = started {
            count(NOTE_NS, started.elapsed().as_nanos() as u64 * TIMED_EVERY);
        }
        if front.open.commands.len() >= chunk() {
            self.hand(&mut front, None);
        }
        true
    }

    /// Hands the open chunk over, with the close if `closing` is some.
    fn hand(self: &Arc<Stream>, front: &mut Front, closing: Option<Option<crate::allocators::Closer>>) {
        let start = {
            let mut back = self.back();
            let next = back.spare.pop().unwrap_or_default();
            let chunk = std::mem::replace(&mut front.open, next);
            if chunk.commands.is_empty() {
                back.spare.push(chunk);
            } else {
                count(NOTED, chunk.commands.len() as u64);
                back.queued.push_back(chunk);
            }
            if let Some(closer) = closing {
                (back.close, back.closer) = (Close::Asked, closer);
            }
            back.owner.handed()
        };
        if start {
            let stream = Arc::clone(self);
            pool().run(Box::new(move || stream.work()));
        }
    }

    /// On a thread of ours: makes what waits, unless a waiter did.
    fn work(&self) {
        let mut back = self.back();
        if back.owner.taken() {
            back.worker = worker();
            self.make(back);
            calm();
        }
    }

    /// Makes everything that waits, by the caller ([`Owner::taken`]).
    fn make<'a>(&'a self, mut back: MutexGuard<'a, Back>) {
        let ours = worker().is_some();
        loop {
            if let Some(chunk) = back.queued.pop_front() {
                if !back.panicked {
                    drop(back);
                    let done = self.issue(&chunk, ours);
                    back = self.back();
                    back.panicked |= !done;
                }
                back.made.push(chunk);
                continue;
            }
            if matches!(back.close, Close::Asked) {
                let closer = back.closer.take();
                let close = !back.panicked;
                drop(back);
                if close {
                    crate::standing::ends(&self.list);
                }
                // SAFETY: our open list, which this thread alone uses.
                let result = if close { unsafe { self.list.Close() } } else { Ok(()) };
                drop(closer);
                back = self.back();
                back.close = Close::Done(result);
                continue;
            }
            (back.owner, back.worker) = (Owner::default(), None);
            drop(back);
            self.moved.notify_all();
            return;
        }
    }

    /// Makes the commands of `chunk`; false if that panicked.
    fn issue(&self, chunk: &Chunk, ours: bool) -> bool {
        let started = crate::phasestats::on().then(Instant::now);
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            assert!(!self.panics.swap(false, Ordering::Relaxed), "asked by a test");
            chunk.issue(&self.list);
        }));
        count(if ours { MADE } else { MADE_HERE }, chunk.commands.len() as u64);
        if let Some(started) = started {
            count(if ours { MAKE_NS } else { MAKE_HERE_NS }, started.elapsed().as_nanos() as u64);
        }
        made.is_ok()
    }

    /// Makes all that is noted by now, and returns once it is made.
    fn flush(&self, front: &mut Front) {
        let started = crate::phasestats::on().then(Instant::now);
        let mut back = self.idle(self.back());
        let panicked = back.panicked;
        let next = back.spare.pop().unwrap_or_default();
        drop(back);
        let chunk = std::mem::replace(&mut front.open, next);
        if chunk.commands.is_empty() {
            self.back().spare.push(chunk);
        } else {
            count(NOTED, chunk.commands.len() as u64);
            let done = !panicked && self.issue(&chunk, false);
            let mut back = self.back();
            back.panicked |= !done;
            back.made.push(chunk);
        }
        if let Some(started) = started {
            count(FLUSH_NS, started.elapsed().as_nanos() as u64);
        }
    }

    /// The list is about to be used itself: what is noted is made, and the
    /// list stays direct until it is opened again. Nothing inside a section;
    /// for a closed list, its close is made.
    pub(crate) fn native(&self, site: &'static Location<'static>) {
        let mut front = self.front();
        match front.mode {
            Mode::Noting if front.sections == 0 => {
                self.flush(&mut front);
                front.mode = Mode::Direct;
                count(DIRECT, 1);
                note_site(&DIRECT_AT, site);
            }
            Mode::Closing => drop(self.idle(self.back())),
            _ => {}
        }
    }

    /// The list itself is needed (a build, an upscaler): what is noted is
    /// made, once for the list, whose rest is direct; with
    /// `LEONIDA_DEFERRED_RESUME`, until what it returns is dropped.
    pub(crate) fn pause(self: &Arc<Stream>, site: &'static Location<'static>) -> Option<Section> {
        if resumes() {
            return self.section(site);
        }
        self.native(site);
        None
    }

    /// Until the returned guard is dropped the list is used directly; calls
    /// are noted again behind it if they were before.
    pub(crate) fn section(self: &Arc<Stream>, site: &'static Location<'static>) -> Option<Section> {
        let mut front = self.front();
        if front.mode != Mode::Noting {
            return None;
        }
        if front.sections == 0 {
            self.flush(&mut front);
            count(SECTIONS, 1);
            note_site(&SECTION_AT, site);
        }
        front.sections += 1;
        Some(Section(Arc::clone(self)))
    }

    /// Whether calls are noted now.
    pub(crate) fn noting(&self) -> bool {
        let front = self.front();
        front.mode == Mode::Noting && front.sections == 0
    }

    /// Whether a close now would be noted: not for a list with nothing noted,
    /// which is closed where it is.
    pub(crate) fn closes_later(&self) -> bool {
        let front = self.front();
        front.mode == Mode::Noting && front.sections == 0 && front.noted > 0
    }

    /// Notes the close ([`Stream::closes_later`]). `closer` is dropped once
    /// it is made.
    pub(crate) fn close(self: &Arc<Stream>, closer: Option<crate::allocators::Closer>) {
        let mut front = self.front();
        self.hand(&mut front, Some(closer));
        front.mode = Mode::Closing;
        count(CLOSED, 1);
    }

    /// Commands handed over that no thread has begun on.
    pub(crate) fn waiting(&self) -> usize {
        let back = self.back();
        if back.owner.busy && !back.owner.at_work {
            back.queued.iter().map(|c| c.commands.len()).sum::<usize>().max(1)
        } else {
            0
        }
    }

    /// Makes what waits here, if no thread has begun on it.
    pub(crate) fn help(&self) {
        let mut back = self.back();
        if back.owner.taken() {
            count(HELPED, 1);
            self.make(back);
        }
    }

    /// Returns once everything noted is made, the close included: the list
    /// may be sent.
    pub(crate) fn join(&self) -> Result<(), Broken> {
        let mut front = self.front();
        if front.mode == Mode::Noting && front.sections == 0 {
            self.flush(&mut front);
        }
        front.mode = Mode::Direct;
        let mut back = self.idle(self.back());
        if back.panicked {
            return Err(Broken::Panicked);
        }
        match std::mem::take(&mut back.close) {
            Close::Done(Err(e)) => Err(Broken::Close(e)),
            _ => Ok(()),
        }
    }

    /// The list's last recording is done with: waits for what is left of it,
    /// and lets go of what its commands referred to.
    pub(crate) fn clear(&self) -> Result<(), Broken> {
        let joined = self.join();
        let mut made = {
            let mut back = self.back();
            back.panicked = false;
            std::mem::take(&mut back.made)
        };
        // (The references go here, with no lock held.)
        made.iter_mut().for_each(Chunk::clear);
        let mut back = self.back();
        let room = SPARE.saturating_sub(back.spare.len());
        made.truncate(room);
        back.spare.append(&mut made);
        joined
    }

    /// The list is let go, closed or not: waits for the thread at work, if
    /// there is one, and lets go here of what the commands referred to (that
    /// thread may keep the stream itself a moment longer).
    pub(crate) fn let_go(&self) {
        let mut front = self.front();
        front.mode = Mode::Direct;
        let open = std::mem::take(&mut front.open);
        let made = {
            let mut back = self.idle(self.back());
            std::mem::take(&mut back.made)
        };
        drop((open, made));
    }

    #[cfg(test)]
    pub(crate) fn panic_next(&self) {
        self.panics.store(true, Ordering::Relaxed);
    }
}

/// While it lives its list is used directly ([`Stream::section`]).
pub(crate) struct Section(Arc<Stream>);

impl Drop for Section {
    fn drop(&mut self) {
        let mut front = self.0.front();
        front.sections = front.sections.saturating_sub(1);
    }
}

/// The places of `waiting`, the longest first, those with nothing left out.
pub(crate) fn longest_first(waiting: &[usize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..waiting.len()).filter(|&at| waiting[at] > 0).collect();
    order.sort_by_key(|&at| (std::cmp::Reverse(waiting[at]), at));
    order
}

// ---- the threads ----

type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    queue: Option<mpsc::Sender<Job>>,
}

impl Pool {
    fn new(count: usize) -> Pool {
        let (queue, jobs) = mpsc::channel::<Job>();
        let jobs = Arc::new(Mutex::new(jobs));
        let mut started = 0;
        for index in 0..count {
            let jobs = Arc::clone(&jobs);
            let thread = std::thread::Builder::new().name(format!("leonida-record-{index}"));
            // (A panic in a list's commands is that list's (`issue`); one past it is the run's.)
            let spawned = thread.spawn(crate::ending::waited_for(move || {
                WORKER.set(Some(index));
                register(index);
                loop {
                    let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(job) = next else { break };
                    job();
                }
            }));
            started += usize::from(spawned.is_ok());
        }
        Pool { queue: (started > 0).then_some(queue) }
    }

    /// On one of the threads; here, if there is none.
    fn run(&self, job: Job) {
        match &self.queue {
            Some(queue) => {
                if let Err(mpsc::SendError(job)) = queue.send(job) {
                    job();
                }
            }
            None => job(),
        }
    }
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let processors = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
        let workers = workers_of(std::env::var("LEONIDA_DEFERRED_WORKERS").ok().as_deref(), processors);
        tracing::info!(
            workers,
            processors,
            chunk = chunk(),
            helps = helps(),
            resumes = resumes(),
            "host lists recorded on threads of ours (LEONIDA_DEFERRED_RECORD)"
        );
        Pool::new(workers)
    })
}

thread_local! {
    /// This thread's place among ours.
    static WORKER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn worker() -> Option<usize> {
    WORKER.get()
}

/// A thread of ours, to be raised above normal while a thread of the title's
/// waits for what it makes: it could else lose its processor to the title's
/// other threads, and the thread that waits with it.
struct Raise {
    handle: AtomicUsize,
    base: AtomicI32,
    raised: AtomicBool,
}

static RAISES: [Raise; 16] =
    [const { Raise { handle: AtomicUsize::new(0), base: AtomicI32::new(0), raised: AtomicBool::new(false) } }; 16];

fn register(index: usize) {
    use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetThreadPriority};
    let Some(slot) = RAISES.get(index) else { return };
    let mut handle: HANDLE = std::ptr::null_mut();
    // SAFETY: a handle of our own to this thread, kept as long as the process.
    unsafe {
        let process = GetCurrentProcess();
        if DuplicateHandle(process, GetCurrentThread(), process, &mut handle, 0, 0, DUPLICATE_SAME_ACCESS) == 0 {
            return;
        }
        slot.base.store(GetThreadPriority(GetCurrentThread()), Ordering::Relaxed);
    }
    slot.handle.store(handle as usize, Ordering::Release);
}

fn raise(worker: usize) {
    use windows_sys::Win32::System::Threading::{SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    let Some(slot) = RAISES.get(worker) else { return };
    let handle = slot.handle.load(Ordering::Acquire);
    if handle != 0
        && slot.base.load(Ordering::Relaxed) < THREAD_PRIORITY_ABOVE_NORMAL
        && !slot.raised.swap(true, Ordering::Relaxed)
    {
        // SAFETY: the handle of a thread of ours.
        unsafe { SetThreadPriority(handle as _, THREAD_PRIORITY_ABOVE_NORMAL) };
        count(RAISED, 1);
    }
}

/// This thread of ours has made what it took.
fn calm() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    let Some(slot) = worker().and_then(|at| RAISES.get(at)) else { return };
    if slot.raised.swap(false, Ordering::Relaxed) {
        // SAFETY: this thread.
        unsafe { SetThreadPriority(GetCurrentThread(), slot.base.load(Ordering::Relaxed)) };
    }
}

// ---- the counts ----

/// One note in this many is timed ([`Stream::note`]).
const TIMED_EVERY: u64 = 64;

const OPENED: usize = 0;
const CLOSED: usize = 1;
const NOTED: usize = 2;
const MADE: usize = 3;
const MADE_HERE: usize = 4;
const HELPED: usize = 5;
const DIRECT: usize = 6;
const SECTIONS: usize = 7;
const RAISED: usize = 8;
const NOTE_NS: usize = 9;
const MAKE_NS: usize = 10;
const MAKE_HERE_NS: usize = 11;
const FLUSH_NS: usize = 12;
const JOIN_NS: usize = 13;
const COUNTED: usize = 14;
static COUNTS: [AtomicU64; COUNTED] = [const { AtomicU64::new(0) }; COUNTED];

fn count(what: usize, n: u64) {
    COUNTS[what].fetch_add(n, Ordering::Relaxed);
}

/// A submission waited for its lists since `started`.
pub(crate) fn joined(started: Instant) {
    count(JOIN_NS, started.elapsed().as_nanos() as u64);
}

type Sites = Mutex<Option<HashMap<(&'static str, u32), u64>>>;
/// Where lists became direct, and where sections were, since the last line.
static DIRECT_AT: Sites = Mutex::new(None);
static SECTION_AT: Sites = Mutex::new(None);

fn note_site(sites: &Sites, site: &'static Location<'static>) {
    let mut sites = sites.lock().unwrap_or_else(|e| e.into_inner());
    *sites.get_or_insert_with(HashMap::new).entry((site.file(), site.line())).or_insert(0) += 1;
}

/// The places noted since the last call, the six met most.
fn take_sites(sites: &Sites, frames: f64) -> String {
    let taken = sites.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let mut taken: Vec<_> = taken.into_iter().collect();
    taken.sort_by_key(|&(site, n)| (std::cmp::Reverse(n), site));
    let said: Vec<String> = taken
        .iter()
        .take(6)
        .map(|((file, line), n)| {
            let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
            format!("{file}:{line} {:.1}", *n as f64 / frames)
        })
        .collect();
    if said.is_empty() { "nowhere".to_owned() } else { said.join(", ") }
}

/// With `LEONIDA_PHASE_STATS`, behind its lines: what was noted and made
/// since the last, per frame.
pub(crate) fn report(frames: u64) {
    if !on() {
        return;
    }
    let frames = frames.max(1) as f64;
    let taken = COUNTS.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    let n = |what: usize| taken[what];
    let ms = |what: usize| taken[what] / 1e6;
    let made = n(MADE) + n(MADE_HERE);
    tracing::info!(
        "recording on threads of ours (LEONIDA_DEFERRED_RECORD), per frame over {frames:.0} frames: {:.0} commands noted in \
         {:.3} ms (one in {TIMED_EVERY} timed), of {:.1} lists opened, {:.1} of them closed this way; {:.1} % made on our \
         threads, in {:.3} ms; {:.0} made by a thread that needed the list, in {:.3} ms, {:.1} times before ours had begun; \
         waits: submissions {:.3} ms, recording threads {:.3} ms, {:.1} with our thread raised; lists that became direct \
         {:.1} (at {}); direct for a while {:.1} (at {})",
        n(NOTED),
        ms(NOTE_NS),
        n(OPENED),
        n(CLOSED),
        if made > 0.0 { 100.0 * n(MADE) / made } else { 0.0 },
        ms(MAKE_NS),
        n(MADE_HERE),
        ms(MAKE_HERE_NS),
        n(HELPED),
        ms(JOIN_NS),
        ms(FLUSH_NS),
        n(RAISED),
        n(DIRECT),
        take_sites(&DIRECT_AT, frames),
        n(SECTIONS),
        take_sites(&SECTION_AT, frames),
    );
}

#[cfg(test)]
mod tests;
