//! `LEONIDA_DEFERRED_RECORD` (`crate::deferrec`): a list gets the calls noted
//! for it as it gets those made where they are, to the byte, whoever makes
//! them. On command lists in memory that write down what they are given; no
//! device.

use std::ffi::c_void;
use std::mem::offset_of;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16_UINT};
use windows::core::{HRESULT, Interface};

use super::{COPY_NEXT, ComputePass, RT_AFTER, RT_BEFORE, RT_BETWEEN, Recorder, Stamped};
use crate::barriers::{FULL, Global, LAYOUT_UNDEFINED, Texture};
use crate::deferrec::Broken;

// ---- objects that count their references ----

#[repr(C)]
struct Object {
    vtbl: *const [*const (); 3],
    refs: AtomicU32,
}

unsafe extern "system" fn object_query(_this: *mut c_void, _id: *const c_void, _out: *mut *mut c_void) -> HRESULT {
    HRESULT(0x8000_4002_u32 as i32)
}
unsafe extern "system" fn object_add_ref(this: *mut c_void) -> u32 {
    unsafe { &*this.cast::<Object>() }.refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn object_release(this: *mut c_void) -> u32 {
    let before = unsafe { &*this.cast::<Object>() }.refs.fetch_sub(1, Ordering::AcqRel);
    assert!(before > 1, "an object let go more often than taken");
    before - 1
}

struct Table<const N: usize>([*const (); N]);
unsafe impl<const N: usize> Sync for Table<N> {}

static OBJECT: Table<3> =
    Table([object_query as *const (), object_add_ref as *const (), object_release as *const ()]);

/// Objects of every kind a command may name, kept to the end of the test:
/// their addresses tell them apart, their counts who still holds them.
struct Objects(Vec<Box<Object>>);

impl Objects {
    fn new() -> Objects {
        Objects((0..24).map(|_| Box::new(Object { vtbl: &raw const OBJECT.0, refs: AtomicU32::new(1) })).collect())
    }

    fn get<T: Interface + Clone>(&self, n: u64) -> T {
        let raw = (&raw const *self.0[n as usize % self.0.len()]).cast_mut().cast::<c_void>();
        // SAFETY: only the methods of IUnknown are called on it.
        unsafe { T::from_raw_borrowed(&raw) }.unwrap().clone()
    }

    fn held(&self) -> u32 {
        self.0.iter().map(|o| o.refs.load(Ordering::Acquire) - 1).sum()
    }
}

// ---- a command list that writes down its calls ----

#[repr(C)]
pub(crate) struct MockList {
    vtbl: *const [*const (); SLOTS],
    refs: AtomicU32,
    calls: Mutex<Vec<Vec<u8>>>,
    /// In a call: D3D12 allows one thread at a time.
    busy: AtomicBool,
    crossed: AtomicU32,
    closes: AtomicU32,
    /// What `Close` returns.
    answer: AtomicI32,
    /// Microseconds a draw takes.
    slow: AtomicU64,
    /// Told at `Close`.
    at_close: Mutex<Option<Box<dyn Fn() + Send>>>,
}

const SLOTS: usize = size_of::<ID3D12GraphicsCommandList7_Vtbl>() / size_of::<*const ()>();

/// What a call was given, in bytes.
struct Call(Vec<u8>);

impl Call {
    fn named(name: &str) -> Call {
        let mut bytes = name.as_bytes().to_vec();
        bytes.push(0);
        Call(bytes)
    }
    fn n(mut self, v: u64) -> Call {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn f(self, v: f32) -> Call {
        self.n(u64::from(v.to_bits()))
    }
    /// `bytes` bytes at `from`, or a mark for none.
    unsafe fn at(mut self, from: *const c_void, bytes: usize) -> Call {
        if from.is_null() {
            return self.n(u64::MAX);
        }
        // SAFETY: what a call points at is readable while it runs.
        self.0.extend(unsafe { std::slice::from_raw_parts(from.cast::<u8>(), bytes) });
        self.n(bytes as u64)
    }
    unsafe fn on(self, this: *mut c_void) {
        let list = unsafe { &*this.cast::<MockList>() };
        if list.busy.swap(true, Ordering::AcqRel) {
            list.crossed.fetch_add(1, Ordering::Relaxed);
        }
        let slow = list.slow.load(Ordering::Relaxed);
        if slow > 0 {
            std::thread::sleep(std::time::Duration::from_micros(slow));
        }
        list.calls.lock().unwrap().push(self.0);
        list.busy.store(false, Ordering::Release);
    }
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    unsafe { &*this.cast::<MockList>() }.refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // (The box is the test's: kept to read what was written down.)
    unsafe { &*this.cast::<MockList>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1
}
unsafe extern "system" fn close(this: *mut c_void) -> HRESULT {
    let list = unsafe { &*this.cast::<MockList>() };
    if let Some(told) = &*list.at_close.lock().unwrap() {
        told();
    }
    unsafe { Call::named("Close").on(this) };
    list.closes.fetch_add(1, Ordering::Relaxed);
    HRESULT(list.answer.load(Ordering::Relaxed))
}
unsafe extern "system" fn unexpected(_this: *mut c_void) -> usize {
    // (No unwinding through a system call.)
    eprintln!("a call the mock does not know");
    std::process::abort()
}

macro_rules! calls {
    ($($name:ident($($arg:ident: $kind:ty),*) $(=> |$call:ident| $more:expr)?;)*) => {
        $(
            #[allow(non_snake_case)]
            unsafe extern "system" fn $name(this: *mut c_void, $($arg: $kind),*) {
                let call = Call::named(stringify!($name))$(.n($arg as u64))*;
                $(let call = { let $call = call; unsafe { $more } };)?
                unsafe { call.on(this) };
            }
        )*
    };
}

type Ptr = *const c_void;

// (Every integer, handle and object is written down by its value: an object's
// is its address, which is the same for the two lists compared. An array's
// address is not: those calls take it apart, below.)
calls! {
    DrawInstanced(a: u32, b: u32, c: u32, d: u32);
    DrawIndexedInstanced(a: u32, b: u32, c: u32, d: i32, e: u32);
    Dispatch(a: u32, b: u32, c: u32);
    CopyBufferRegion(to: Ptr, at: u64, from: Ptr, offset: u64, len: u64);
    CopyResource(to: Ptr, from: Ptr);
    ResolveSubresource(to: Ptr, a: u32, from: Ptr, b: u32, format: i32);
    IASetPrimitiveTopology(a: i32);
    OMSetStencilRef(a: u32);
    SetPipelineState(a: Ptr);
    SetComputeRootSignature(a: Ptr);
    SetGraphicsRootSignature(a: Ptr);
    SetComputeRootDescriptorTable(a: u32, b: u64);
    SetGraphicsRootDescriptorTable(a: u32, b: u64);
    SetComputeRoot32BitConstant(a: u32, b: u32, c: u32);
    SetGraphicsRoot32BitConstant(a: u32, b: u32, c: u32);
    SetComputeRootConstantBufferView(a: u32, b: u64);
    SetGraphicsRootConstantBufferView(a: u32, b: u64);
    SetComputeRootShaderResourceView(a: u32, b: u64);
    SetGraphicsRootShaderResourceView(a: u32, b: u64);
    SetComputeRootUnorderedAccessView(a: u32, b: u64);
    SetGraphicsRootUnorderedAccessView(a: u32, b: u64);
    BeginQuery(heap: Ptr, kind: i32, index: u32);
    EndQuery(heap: Ptr, kind: i32, index: u32);
    ResolveQueryData(heap: Ptr, kind: i32, first: u32, count: u32, to: Ptr, at: u64);
    ExecuteIndirect(signature: Ptr, most: u32, args: Ptr, at: u64, count: Ptr, count_at: u64);
    EndEvent();
    DispatchMesh(a: u32, b: u32, c: u32);
}

unsafe extern "system" fn set_heaps(this: *mut c_void, n: u32, heaps: Ptr) {
    unsafe { Call::named("SetDescriptorHeaps").at(heaps, n as usize * 8).on(this) }
}
unsafe extern "system" fn compute_constants(this: *mut c_void, p: u32, n: u32, from: Ptr, at: u32) {
    unsafe { Call::named("SetComputeRoot32BitConstants").n(p as u64).n(at as u64).at(from, n as usize * 4).on(this) }
}
unsafe extern "system" fn graphics_constants(this: *mut c_void, p: u32, n: u32, from: Ptr, at: u32) {
    unsafe { Call::named("SetGraphicsRoot32BitConstants").n(p as u64).n(at as u64).at(from, n as usize * 4).on(this) }
}
unsafe extern "system" fn index_buffer(this: *mut c_void, view: Ptr) {
    unsafe { Call::named("IASetIndexBuffer").at(view, size_of::<D3D12_INDEX_BUFFER_VIEW>()).on(this) }
}
unsafe extern "system" fn vertex_buffers(this: *mut c_void, first: u32, n: u32, views: Ptr) {
    let bytes = n as usize * size_of::<D3D12_VERTEX_BUFFER_VIEW>();
    unsafe { Call::named("IASetVertexBuffers").n(first as u64).at(views, bytes).on(this) }
}
unsafe extern "system" fn set_targets(this: *mut c_void, n: u32, targets: Ptr, in_a_row: i32, depth: Ptr) {
    let handles = if in_a_row == 0 { n as usize } else { 1 };
    unsafe { Call::named("OMSetRenderTargets").n(n as u64).n(in_a_row as u64).at(targets, handles * 8).at(depth, 8).on(this) }
}
unsafe extern "system" fn set_viewports(this: *mut c_void, n: u32, from: Ptr) {
    unsafe { Call::named("RSSetViewports").at(from, n as usize * size_of::<D3D12_VIEWPORT>()).on(this) }
}
unsafe extern "system" fn set_scissors(this: *mut c_void, n: u32, from: Ptr) {
    unsafe { Call::named("RSSetScissorRects").at(from, n as usize * size_of::<RECT>()).on(this) }
}
unsafe extern "system" fn blend_factor(this: *mut c_void, from: Ptr) {
    unsafe { Call::named("OMSetBlendFactor").at(from, 16).on(this) }
}
unsafe extern "system" fn marker(this: *mut c_void, metadata: u32, data: Ptr, size: u32) {
    unsafe { Call::named("SetMarker").n(metadata as u64).at(data, size as usize).on(this) }
}
unsafe extern "system" fn begin_event(this: *mut c_void, metadata: u32, data: Ptr, size: u32) {
    unsafe { Call::named("BeginEvent").n(metadata as u64).at(data, size as usize).on(this) }
}
unsafe extern "system" fn depth_bounds(this: *mut c_void, min: f32, max: f32) {
    unsafe { Call::named("OMSetDepthBounds").f(min).f(max).on(this) }
}
unsafe extern "system" fn write_immediate(this: *mut c_void, n: u32, writes: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER, modes: Ptr) {
    let mut call = Call::named("WriteBufferImmediate").n(n as u64).n(modes as u64);
    for write in unsafe { std::slice::from_raw_parts(writes, n as usize) } {
        call = call.n(write.Dest).n(write.Value as u64);
    }
    unsafe { call.on(this) }
}
unsafe extern "system" fn legacy_barrier(this: *mut c_void, n: u32, barriers: *const D3D12_RESOURCE_BARRIER) {
    let mut call = Call::named("ResourceBarrier").n(n as u64);
    for barrier in unsafe { std::slice::from_raw_parts(barriers, n as usize) } {
        call = call.n(barrier.Type.0 as u64).n(barrier.Flags.0 as u64);
        call = match barrier.Type {
            D3D12_RESOURCE_BARRIER_TYPE_TRANSITION => {
                let t = unsafe { &*barrier.Anonymous.Transition };
                let raw = t.pResource.as_ref().map_or(0, |r| r.as_raw() as u64);
                call.n(raw).n(t.Subresource as u64).n(t.StateBefore.0 as u64).n(t.StateAfter.0 as u64)
            }
            _ => {
                let raw = unsafe { (*barrier.Anonymous.UAV.pResource).as_ref() }.map_or(0, |r| r.as_raw() as u64);
                call.n(raw)
            }
        };
    }
    unsafe { call.on(this) }
}
fn location(call: Call, at: *const D3D12_TEXTURE_COPY_LOCATION) -> Call {
    let at = unsafe { &*at };
    let raw = at.pResource.as_ref().map_or(0, |r| r.as_raw() as u64);
    call.n(raw).n(at.Type.0 as u64).n(unsafe { at.Anonymous.SubresourceIndex } as u64)
}
unsafe extern "system" fn copy_texture(
    this: *mut c_void,
    to: *const D3D12_TEXTURE_COPY_LOCATION,
    x: u32,
    y: u32,
    z: u32,
    from: *const D3D12_TEXTURE_COPY_LOCATION,
    area: Ptr,
) {
    let call = location(location(Call::named("CopyTextureRegion"), to), from).n(x as u64).n(y as u64).n(z as u64);
    unsafe { call.at(area, size_of::<D3D12_BOX>()).on(this) }
}
unsafe extern "system" fn barrier(this: *mut c_void, n: u32, groups: *const D3D12_BARRIER_GROUP) {
    let mut call = Call::named("Barrier").n(n as u64);
    for group in unsafe { std::slice::from_raw_parts(groups, n as usize) } {
        call = call.n(group.Type.0 as u64).n(group.NumBarriers as u64);
        let n = group.NumBarriers as usize;
        // SAFETY: the layouts `super::super::record` passes them by.
        unsafe {
            if group.Type == D3D12_BARRIER_TYPE_GLOBAL {
                let globals = group.Anonymous.pGlobalBarriers.cast::<Global>();
                call = call.at(globals.cast(), n * size_of::<Global>());
            } else {
                for t in std::slice::from_raw_parts(group.Anonymous.pTextureBarriers.cast::<Texture>(), n) {
                    call = [t.sync, t.access, t.layout].concat().into_iter().chain(t.sub).chain([t.flags]).fold(call, |c, v| c.n(v as u64));
                    call = call.n(t.resource as u64);
                }
            }
        }
    }
    unsafe { call.on(this) }
}

macro_rules! slots {
    ($($table:ident: $($slot:ident = $call:expr),*;)*) => {{
        let mut t = [unexpected as *const (); SLOTS];
        t[1] = add_ref as *const ();
        t[2] = release as *const ();
        $($( t[offset_of!($table, $slot) / size_of::<*const ()>()] = $call as *const (); )*)*
        t
    }};
}

static LIST: Table<SLOTS> = Table(slots! {
    ID3D12GraphicsCommandList_Vtbl:
        Close = close,
        DrawInstanced = DrawInstanced,
        DrawIndexedInstanced = DrawIndexedInstanced,
        Dispatch = Dispatch,
        CopyBufferRegion = CopyBufferRegion,
        CopyTextureRegion = copy_texture,
        CopyResource = CopyResource,
        ResolveSubresource = ResolveSubresource,
        IASetPrimitiveTopology = IASetPrimitiveTopology,
        RSSetViewports = set_viewports,
        RSSetScissorRects = set_scissors,
        OMSetRenderTargets = set_targets,
        OMSetBlendFactor = blend_factor,
        OMSetStencilRef = OMSetStencilRef,
        SetPipelineState = SetPipelineState,
        ResourceBarrier = legacy_barrier,
        SetDescriptorHeaps = set_heaps,
        SetComputeRootSignature = SetComputeRootSignature,
        SetGraphicsRootSignature = SetGraphicsRootSignature,
        SetComputeRootDescriptorTable = SetComputeRootDescriptorTable,
        SetGraphicsRootDescriptorTable = SetGraphicsRootDescriptorTable,
        SetComputeRoot32BitConstant = SetComputeRoot32BitConstant,
        SetGraphicsRoot32BitConstant = SetGraphicsRoot32BitConstant,
        SetComputeRoot32BitConstants = compute_constants,
        SetGraphicsRoot32BitConstants = graphics_constants,
        SetComputeRootConstantBufferView = SetComputeRootConstantBufferView,
        SetGraphicsRootConstantBufferView = SetGraphicsRootConstantBufferView,
        SetComputeRootShaderResourceView = SetComputeRootShaderResourceView,
        SetGraphicsRootShaderResourceView = SetGraphicsRootShaderResourceView,
        SetComputeRootUnorderedAccessView = SetComputeRootUnorderedAccessView,
        SetGraphicsRootUnorderedAccessView = SetGraphicsRootUnorderedAccessView,
        IASetIndexBuffer = index_buffer,
        IASetVertexBuffers = vertex_buffers,
        BeginQuery = BeginQuery,
        EndQuery = EndQuery,
        ResolveQueryData = ResolveQueryData,
        SetMarker = marker,
        BeginEvent = begin_event,
        EndEvent = EndEvent,
        ExecuteIndirect = ExecuteIndirect;
    ID3D12GraphicsCommandList1_Vtbl: OMSetDepthBounds = depth_bounds;
    ID3D12GraphicsCommandList2_Vtbl: WriteBufferImmediate = write_immediate;
    ID3D12GraphicsCommandList6_Vtbl: DispatchMesh = DispatchMesh;
    ID3D12GraphicsCommandList7_Vtbl: Barrier = barrier;
});

/// A thread of ours may keep its list's last reference a moment longer.
impl Drop for MockList {
    fn drop(&mut self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while self.refs.load(Ordering::Acquire) != 0 {
            assert!(std::time::Instant::now() < until, "the list is still held");
            std::thread::yield_now();
        }
    }
}

impl MockList {
    pub(crate) fn new() -> Box<MockList> {
        Box::new(MockList {
            vtbl: &raw const LIST.0,
            refs: AtomicU32::new(0),
            calls: Mutex::default(),
            busy: AtomicBool::new(false),
            crossed: AtomicU32::new(0),
            closes: AtomicU32::new(0),
            answer: AtomicI32::new(0),
            slow: AtomicU64::new(0),
            at_close: Mutex::default(),
        })
    }

    /// This list, by both interfaces.
    pub(crate) fn lists(&self) -> (ID3D12GraphicsCommandList, ID3D12GraphicsCommandList7) {
        let raw = std::ptr::from_ref(self).cast_mut().cast::<c_void>();
        self.refs.fetch_add(2, Ordering::AcqRel);
        // SAFETY: the table has every method the recorder calls.
        unsafe { (ID3D12GraphicsCommandList::from_raw(raw), ID3D12GraphicsCommandList7::from_raw(raw)) }
    }

    /// A recorder of this list, whose calls are noted if `deferred`.
    fn recorder(&self, deferred: bool) -> Recorder {
        let (list, list7) = self.lists();
        let mut recorder = Recorder::new(list, list7);
        if deferred {
            recorder.defer_always();
            recorder.opened();
        }
        recorder
    }

    pub(crate) fn taken(&self) -> Vec<Vec<u8>> {
        assert_eq!(self.crossed.load(Ordering::Relaxed), 0, "two threads in one list at once");
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

// ---- calls drawn at random ----

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn global(d: &mut Draw) -> Global {
    [COPY_NEXT, RT_AFTER, RT_BETWEEN][d.below(3) as usize]
}

fn texture(o: &Objects, d: &mut Draw) -> Texture {
    let resource: ID3D12Resource = o.get(d.next());
    // (Borrowed: the objects live to the end of the test.)
    Texture { sync: [1, 2], access: [3, 4], layout: [5, 6], resource: resource.as_raw(), sub: [d.below(9) as u32, 0, 0, 0, 0, 0], flags: 0 }
}

fn transition(o: &Objects, d: &mut Draw) -> D3D12_RESOURCE_BARRIER {
    if d.below(4) == 0 {
        return D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    }
    let resource: ID3D12Resource = o.get(d.next());
    crate::host::transition(&resource, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATES(1 << d.below(9)))
}

/// One call, or a few of the layer's, drawn from `d`.
fn call(r: &Recorder, o: &Objects, d: &mut Draw) {
    let n = |d: &mut Draw| d.next() as u32;
    // SAFETY: the mock reads what it is given and nothing else.
    unsafe {
        match d.below(52) {
            0..=3 => r.SetPipelineState(&o.get(d.next())),
            4 => r.SetComputeRootSignature(&o.get(d.next())),
            5 => r.SetGraphicsRootSignature(&o.get(d.next())),
            6 => r.SetDescriptorHeaps(&[Some(o.get(d.next())), Some(o.get(d.next()))][..d.below(3) as usize]),
            7..=9 => {
                let words: Vec<u32> = (0..1 + d.below(40)).map(|_| n(d)).collect();
                let at = n(d);
                if d.below(2) == 0 {
                    r.SetComputeRoot32BitConstants(1, words.len() as u32, words.as_ptr().cast(), at);
                } else {
                    r.SetGraphicsRoot32BitConstants(2, words.len() as u32, words.as_ptr().cast(), at);
                }
            }
            10 => r.SetComputeRoot32BitConstant(n(d), n(d), n(d)),
            11 => r.SetComputeRootDescriptorTable(n(d), D3D12_GPU_DESCRIPTOR_HANDLE { ptr: d.next() }),
            12 => r.SetGraphicsRootDescriptorTable(n(d), D3D12_GPU_DESCRIPTOR_HANDLE { ptr: d.next() }),
            13 => r.SetComputeRootConstantBufferView(n(d), d.next()),
            14 => r.SetGraphicsRootConstantBufferView(n(d), d.next()),
            15 => r.SetComputeRootShaderResourceView(n(d), d.next()),
            16 => r.SetGraphicsRootShaderResourceView(n(d), d.next()),
            17 => r.SetComputeRootUnorderedAccessView(n(d), d.next()),
            18 => r.SetGraphicsRootUnorderedAccessView(n(d), d.next()),
            19 => r.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(d.below(40) as i32)),
            20 => {
                let view = D3D12_INDEX_BUFFER_VIEW { BufferLocation: d.next(), SizeInBytes: n(d), Format: DXGI_FORMAT_R16_UINT };
                r.IASetIndexBuffer((d.below(4) > 0).then_some(&raw const view));
            }
            21 => {
                let views: Vec<D3D12_VERTEX_BUFFER_VIEW> = (0..d.below(5))
                    .map(|_| D3D12_VERTEX_BUFFER_VIEW { BufferLocation: d.next(), SizeInBytes: n(d), StrideInBytes: n(d) })
                    .collect();
                r.IASetVertexBuffers(n(d), (d.below(8) > 0 && !views.is_empty()).then_some(&views));
            }
            22 => r.RSSetViewports(&vec![D3D12_VIEWPORT { Width: d.below(4096) as f32, ..Default::default() }; 1 + d.below(3) as usize]),
            23 => r.RSSetScissorRects(&vec![RECT { right: d.below(4096) as i32, ..Default::default() }; 1 + d.below(3) as usize]),
            24 => r.OMSetBlendFactor((d.below(2) == 0).then_some(&[0.5, d.below(9) as f32, 1.0, 0.0])),
            25 => r.OMSetStencilRef(n(d)),
            26 => r.OMSetDepthBounds(0.25, d.below(5) as f32),
            27..=29 => r.DrawInstanced(n(d), n(d), n(d), n(d)),
            30..=31 => r.DrawIndexedInstanced(n(d), n(d), n(d), n(d) as i32, n(d)),
            32..=33 => r.DispatchMesh(n(d), n(d), n(d)),
            34..=36 => r.Dispatch(n(d), n(d), n(d)),
            37..=39 => {
                let count: Option<ID3D12Resource> = (d.below(2) == 0).then(|| o.get(d.next()));
                r.ExecuteIndirect(&o.get(d.next()), n(d), &o.get(d.next()), d.next(), count.as_ref(), d.next());
            }
            40 => r.CopyBufferRegion(&o.get(d.next()), d.next(), &o.get(d.next()), d.next(), d.next()),
            41 => r.CopyResource(&o.get(d.next()), &o.get(d.next())),
            42 => {
                let (to, from): (ID3D12Resource, ID3D12Resource) = (o.get(d.next()), o.get(d.next()));
                let at = |r: &ID3D12Resource, sub: u32| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(r),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: sub },
                };
                let area = D3D12_BOX { right: n(d), ..Default::default() };
                let (to, from) = (at(&to, n(d)), at(&from, n(d)));
                r.CopyTextureRegion(&to, n(d), n(d), n(d), &from, (d.below(2) == 0).then_some(&raw const area));
            }
            43 => r.ResolveSubresource(&o.get(d.next()), n(d), &o.get(d.next()), n(d), DXGI_FORMAT(d.below(90) as i32)),
            44 => {
                let barriers: Vec<D3D12_RESOURCE_BARRIER> = (0..1 + d.below(4)).map(|_| transition(o, d)).collect();
                r.ResourceBarrier(&barriers);
            }
            45 => {
                let globals: Vec<Global> = (0..d.below(3)).map(|_| global(d)).collect();
                let textures: Vec<Texture> = (0..1 + d.below(3)).map(|_| texture(o, d)).collect();
                r.barrier(&globals, &textures);
            }
            // What the recorder puts off, and what makes it recorded.
            46 => r.owe(&[global(d)], &[texture(o, d)][..d.below(2) as usize]),
            47 => {
                r.next_copy();
                r.CopyBufferRegion(&o.get(d.next()), d.next(), &o.get(d.next()), 0, 64);
                r.owe_copy(COPY_NEXT);
            }
            48 => {
                r.settle_for_dispatch();
                r.Dispatch(1, 2, 3);
            }
            49 => match d.below(6) {
                0 => r.BeginQuery(&o.get(d.next()), D3D12_QUERY_TYPE_OCCLUSION, n(d)),
                1 => r.EndQuery(&o.get(d.next()), D3D12_QUERY_TYPE_OCCLUSION, n(d)),
                2 => r.ResolveQueryData(&o.get(d.next()), D3D12_QUERY_TYPE_OCCLUSION, n(d), n(d), &o.get(d.next()), d.next()),
                3 => r.stamps_out(&o.get(d.next()), n(d), &o.get(d.next()), d.next()),
                _ => r.stamp(&o.get(d.next()), n(d)),
            },
            50 => {
                let text: Vec<u16> = (0..d.below(30)).map(|_| n(d) as u16).chain([0]).collect();
                let (data, size) = (Some(text.as_ptr().cast()), 2 * text.len() as u32);
                match d.below(3) {
                    0 => r.SetMarker(0, data, size),
                    1 => r.BeginEvent(0, data, size),
                    _ => r.EndEvent(),
                }
            }
            _ => {
                let writes: Vec<D3D12_WRITEBUFFERIMMEDIATE_PARAMETER> =
                    (0..1 + d.below(10)).map(|_| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: d.next(), Value: n(d) }).collect();
                r.write_immediate(&writes);
                r.bind_pass(&o.get(d.next()), &o.get(d.next()));
                r.pass_constants(0, &[n(d), n(d)]);
                r.pass_dispatch(1, 1, 1);
            }
        }
    }
}

/// [`Recorder::section`] as with `LEONIDA_DEFERRED_RESUME`.
#[track_caller]
fn section(r: &Recorder) -> Option<crate::deferrec::Section> {
    let site = std::panic::Location::caller();
    r.stream.as_ref().and_then(|s| s.section(site))
}

/// A recording of `calls` calls, with direct use of the list among them where
/// `mixed`.
fn record(r: &Recorder, o: &Objects, seed: u64, calls: u64, mixed: bool) {
    let mut d = Draw(seed);
    for _ in 0..calls {
        if mixed {
            match d.below(400) {
                0 => {
                    let _direct = section(r);
                    // SAFETY: as in `call`.
                    unsafe { r.raw().Dispatch(7, 7, 7) };
                    call(r, o, &mut d);
                    let _inner = section(r);
                    unsafe { r.raw().Dispatch(8, 8, 8) };
                }
                1 if calls > 1000 && d.below(4) == 0 => {
                    // (through `Deref`: the list stays direct)
                    let list: &ID3D12GraphicsCommandList = r;
                    unsafe { list.Dispatch(9, 9, 9) };
                }
                _ => {}
            }
        }
        call(r, o, &mut d);
    }
}

fn closed(r: &Recorder) {
    r.close(|| None).expect("the mock's close");
    r.finished();
}

/// Suites of every length around a chunk's, one after another on one list:
/// the same calls to the byte, in the same order, and nothing held once the
/// list is cleared.
#[test]
fn a_list_gets_the_calls_noted_for_it_as_those_made_directly() {
    let objects = Objects::new();
    let (direct, noted) = (MockList::new(), MockList::new());
    let (a, b) = (direct.recorder(false), noted.recorder(true));
    for (round, calls) in [0, 1, 2, 255, 256, 257, 511, 512, 513, 3000].into_iter().cycle().take(200).enumerate() {
        let seed = 0x9e37_79b9_7f4a_7c15 ^ (round as u64) << 20;
        let mixed = round % 3 > 0;
        for r in [&a, &b] {
            if round > 0 {
                r.forget();
                r.opened();
            }
            record(r, &objects, seed, calls, mixed);
            closed(r);
        }
        let (want, got) = (direct.taken(), noted.taken());
        assert_eq!(want.len(), got.len(), "round {round}, {calls} calls");
        for (at, (want, got)) in want.iter().zip(&got).enumerate() {
            let name = |c: &[u8]| String::from_utf8_lossy(c.split(|&b| b == 0).next().unwrap_or_default()).into_owned();
            assert!(want == got, "round {round}, call {at}: {} {want:x?}, noted {} {got:x?}", name(want), name(got));
        }
    }
    a.forget();
    b.forget();
    assert_eq!(objects.held(), 0, "references kept behind the clear");
}

/// What the list's copies made equal (`super::super::twins`) lasts through state,
/// markers and barriers and through nothing else: any other call D3D12 is given
/// ends it, whichever way it was given.
#[test]
fn a_call_that_may_write_a_texture_ends_what_twins_hold_alike() {
    use crate::barriers::twins::{TwinSync, TwinSyncTracker};
    let pair = TwinSync::for_copy(1, 2, crate::barriers::WHOLE, [1, 1, 1], false).unwrap();
    let mut equal = TwinSyncTracker::default();
    equal.record(pair);
    let objects = Objects::new();
    let mock = MockList::new();
    let r = mock.recorder(false);
    let mut d = Draw(0x51_7cc1_b727_220a_95);
    let (mut kept, mut ended) = (0, 0);
    let begin = |r: &Recorder| {
        r.twins().record(pair);
        r.twins_are(&equal);
        assert!(r.twins_equal() && r.twins().covers(pair));
    };
    for _ in 0..20_000 {
        begin(&r);
        call(&r, &objects, &mut d);
        let names: Vec<String> = mock
            .taken()
            .iter()
            .map(|c| String::from_utf8_lossy(c.split(|&b| b == 0).next().unwrap_or_default()).into_owned())
            .collect();
        let state = |n: &String| {
            ["Set", "IASet", "RSSet", "OMSet", "BeginEvent", "EndEvent", "Barrier"].iter().any(|s| n.starts_with(s))
        };
        // (Queries write no texture; the title's end it all the same, the layer's stamps do not.)
        let query = |n: &String| n.contains("Query");
        if names.iter().any(|n| !state(n) && !query(n)) {
            assert!(!r.twins_equal(), "{names:?}");
            assert!(!r.twins().covers(pair));
            ended += 1;
        } else if names.iter().all(state) {
            assert!(r.twins_equal(), "{names:?}");
            kept += 1;
        }
    }
    assert!(kept > 5_000 && ended > 5_000, "{kept} kept, {ended} ended");
    // The list itself, however it is had.
    begin(&r);
    let _: &ID3D12GraphicsCommandList = &r;
    assert!(!r.twins_equal());
    // What writes no texture, and the write of one texture.
    begin(&r);
    // SAFETY: the mock's.
    r.keeping(|| unsafe { r.CopyBufferRegion(&objects.get(0), 0, &objects.get(1), 0, 64) });
    assert!(r.twins_equal());
    r.texture_written(3);
    assert!(r.twins_equal());
    r.texture_written(1);
    assert!(!r.twins_equal());
    // Nothing is made equal again by being kept.
    // SAFETY: the mock's.
    r.keeping(|| unsafe { r.DrawInstanced(3, 1, 0, 0) });
    assert!(!r.twins_equal());
    // A barrier that leaves a texture with nothing known in it, recorded or put off.
    for (layout, flags) in [([LAYOUT_UNDEFINED, 5], 0), ([5, LAYOUT_UNDEFINED], 0), ([5, 6], 1)] {
        let gone = Texture { layout, flags, ..texture(&objects, &mut d) };
        begin(&r);
        r.barrier(&[], &[gone]);
        assert!(!r.twins_equal(), "{layout:?} {flags}");
        begin(&r);
        r.owe(&[], &[Texture { layout, flags, ..texture(&objects, &mut d) }]);
        assert!(!r.twins_equal(), "{layout:?} {flags}, put off");
    }
    // A new recording knows nothing of the last.
    begin(&r);
    r.forget();
    assert!(!r.twins_equal() && r.twins().is_empty());
}

/// `LEONIDA_TWIN_READ_HOLD` (`super::super::twins`): a pair the title's barriers hold
/// for reads lasts through the title's draws and dispatches, which end the pairs that
/// are not held, and ends with those at every other call that may write a texture.
#[test]
fn a_held_pair_lasts_through_the_titles_draws_and_no_other_write() {
    use crate::barriers::twins::TwinSync;
    let whole = crate::barriers::WHOLE;
    let pair = |depth: usize| TwinSync::for_copy(depth, depth + 1, whole, [1, 1, 1], false).unwrap();
    let (held, other) = (pair(0x10), pair(0x20));
    let names = |depth: usize| {
        let resource = depth as *mut c_void;
        Texture { sync: [1, 2], access: [3, 4], layout: [5, 6], resource, sub: whole, flags: 0 }
    };
    let objects = Objects::new();
    let mock = MockList::new();
    let r = mock.recorder(false);
    // Both pairs equal, the first held or not.
    let begin = |hold: bool| {
        r.forget();
        let mut twins = r.twins();
        twins.record(held);
        twins.record(other);
        r.twins_are(&twins);
        drop(twins);
        if hold {
            r.twins_hold(held);
        }
        assert!(r.twins_equal() && r.twins_held() == hold);
        assert!(r.twins().covers(held) && r.twins().covers(other));
    };
    // A draw or dispatch of the title's, as `crate::draw` records each.
    let titles = |n: u64| {
        let held = r.twins_held();
        let (signature, args): (ID3D12CommandSignature, ID3D12Resource) = (objects.get(0), objects.get(1));
        // SAFETY: the mock's.
        unsafe {
            match n {
                0 => r.DrawInstanced(3, 1, 0, 0),
                1 => r.DrawIndexedInstanced(3, 1, 0, 0, 0),
                2 => r.Dispatch(1, 1, 1),
                3 => r.DispatchMesh(1, 1, 1),
                _ => r.ExecuteIndirect(&signature, 1, &args, 0, None, 0),
            }
        }
        if held {
            r.twins_held_on();
        }
    };
    for n in 0..5 {
        begin(true);
        titles(n);
        titles(4 - n);
        assert!(r.twins_held() && !r.twins_equal(), "{n}");
        assert!(r.twins().covers(held) && !r.twins().covers(other), "{n}");
        // Not held, it ends there as the other does.
        begin(false);
        titles(n);
        assert!(!r.twins_held() && !r.twins_equal() && r.twins().is_empty(), "{n}");
    }
    // Any other call that may write a texture ends it, however it is made.
    let mut d = Draw(0x2545_f491_4f6c_dd1d);
    let (mut kept, mut ended) = (0, 0);
    for _ in 0..20_000 {
        begin(true);
        titles(d.below(5));
        mock.taken();
        call(&r, &objects, &mut d);
        let made: Vec<String> = mock
            .taken()
            .iter()
            .map(|c| String::from_utf8_lossy(c.split(|&b| b == 0).next().unwrap_or_default()).into_owned())
            .collect();
        let state = |n: &String| {
            ["Set", "IASet", "RSSet", "OMSet", "BeginEvent", "EndEvent", "Barrier"].iter().any(|s| n.starts_with(s))
        };
        let query = |n: &String| n.contains("Query");
        if made.iter().any(|n| !state(n) && !query(n)) {
            assert!(!r.twins_held() && r.twins().is_empty(), "{made:?}");
            ended += 1;
        } else if made.iter().all(state) {
            assert!(r.twins_held() && r.twins().covers(held) && !r.twins().covers(other), "{made:?}");
            kept += 1;
        }
    }
    assert!(kept > 5_000 && ended > 5_000, "{kept} kept, {ended} ended");
    begin(true);
    let _: &ID3D12GraphicsCommandList = &r;
    assert!(!r.twins_held() && r.twins().is_empty());
    // A barrier of the title's that names the depth texture lets go of it: equal still, as
    // the other is, until the next draw.
    begin(true);
    r.named(&[names(0x20), names(0x99), names(0x11)]);
    assert!(r.twins_held());
    r.named(&[names(0x99), names(0x10)]);
    assert!(!r.twins_held() && r.twins_equal() && r.twins().covers(held) && r.twins().covers(other));
    titles(0);
    assert!(!r.twins_equal() && r.twins().is_empty());
    // Let go of behind a draw, it alone is equal.
    begin(true);
    titles(1);
    r.named(&[names(0x10)]);
    assert!(!r.twins_held() && r.twins_equal() && r.twins().covers(held) && !r.twins().covers(other));
    titles(1);
    assert!(r.twins().is_empty());
    // A barrier that leaves any texture with nothing known in it ends it.
    for (layout, flags) in [([LAYOUT_UNDEFINED, 5], 0), ([5, LAYOUT_UNDEFINED], 0), ([5, 6], 1)] {
        begin(true);
        r.barrier(&[], &[Texture { layout, flags, ..names(0x99) }]);
        assert!(!r.twins_held() && r.twins().is_empty(), "{layout:?} {flags}");
    }
    // A command of the title's that writes either texture ends that pair, and no other.
    for raw in [0x10, 0x11] {
        begin(true);
        r.texture_written(raw);
        assert!(!r.twins_held() && r.twins_equal() && !r.twins().covers(held) && r.twins().covers(other));
        begin(true);
        titles(2);
        r.texture_written(0x20);
        assert!(r.twins_held() && r.twins().covers(held));
        r.texture_written(raw);
        assert!(!r.twins_held() && !r.twins_equal() && r.twins().is_empty());
    }
    // What writes no texture keeps it. Let go of by hand (a shader of ours follows), it is
    // not held again: not by a barrier nothing looked at, not by the pairs being told.
    begin(true);
    // SAFETY: the mock's.
    r.keeping(|| unsafe { r.CopyBufferRegion(&objects.get(0), 0, &objects.get(1), 0, 64) });
    assert!(r.twins_held() && r.twins_equal());
    r.twins_let_go();
    assert!(!r.twins_held() && r.twins_equal());
    r.named(&[names(0x99)]);
    let twins = r.twins();
    r.twins_are(&twins);
    drop(twins);
    assert!(!r.twins_held() && r.twins().covers(held));
    titles(0);
    assert!(r.twins().is_empty());
    // A pair made equal behind a draw stands beside the held one.
    begin(true);
    titles(0);
    let mut twins = r.twins();
    assert!(!twins.covers(other));
    twins.record(other);
    r.twins_are(&twins);
    drop(twins);
    assert!(r.twins_held() && r.twins_equal() && r.twins().covers(held) && r.twins().covers(other));
    // Nothing is held where the pair is not equal, or is so beyond what the barrier names.
    r.forget();
    r.twins_hold(held);
    assert!(!r.twins_held() && r.twins().is_empty());
    let mut twins = r.twins();
    twins.record(other);
    r.twins_are(&twins);
    drop(twins);
    r.twins_hold(held);
    assert!(!r.twins_held() && r.twins_equal());
    // A new recording knows nothing of the last.
    begin(true);
    titles(0);
    r.forget();
    assert!(!r.twins_held() && !r.twins_equal() && r.twins().is_empty());
}

/// Until the clear the noted calls hold what they name: the card may run the
/// list.
#[test]
fn what_a_call_names_is_held_until_the_list_is_cleared() {
    let objects = Objects::new();
    let mock = MockList::new();
    let r = mock.recorder(true);
    // SAFETY: the mock's.
    unsafe {
        r.SetPipelineState(&objects.get(0));
        r.CopyResource(&objects.get(1), &objects.get(2));
    }
    closed(&r);
    assert_eq!(objects.held(), 3);
    r.forget();
    assert_eq!(objects.held(), 0);
}

/// Lists of several threads at once, more than ours can take: each gets its
/// own calls, one thread at a time.
#[test]
fn lists_recorded_beside_each_other_keep_their_own_order() {
    let objects = Arc::new(Objects::new());
    // SAFETY: the mock objects are plain memory with atomic counts.
    struct Shared<T>(T);
    unsafe impl<T> Send for Shared<T> {}
    unsafe impl<T> Sync for Shared<T> {}
    let objects = Arc::new(Shared(objects));
    std::thread::scope(|scope| {
        for thread in 0..8u64 {
            let objects = Arc::clone(&objects);
            scope.spawn(move || {
                let objects: &Shared<Arc<Objects>> = &objects;
                let mocks: Vec<_> = (0..2).map(|_| (MockList::new(), MockList::new())).collect();
                let lists: Vec<_> = mocks.iter().map(|(a, b)| (a.recorder(false), b.recorder(true))).collect();
                for round in 0..12u64 {
                    // Two lists open at once on this thread, sent together.
                    for (k, (a, b)) in lists.iter().enumerate() {
                        let seed = 1 + thread * 1000 + round * 10 + k as u64;
                        for r in [a, b] {
                            if round > 0 {
                                r.forget();
                                r.opened();
                            }
                            record(r, &objects.0, seed << 32 | 0x1234_5678, 200 + 150 * round, true);
                            r.close(|| None).expect("the mock's close");
                        }
                    }
                    let waiting: Vec<usize> = lists.iter().map(|(_, b)| b.waiting()).collect();
                    for at in crate::deferrec::longest_first(&waiting) {
                        lists[at].1.help();
                    }
                    for ((a, b), (direct, noted)) in lists.iter().zip(&mocks) {
                        a.finished();
                        b.finished();
                        assert!(direct.taken() == noted.taken(), "thread {thread}, round {round}");
                    }
                }
            });
        }
    });
    assert_eq!(objects.0.held(), 0);
}

/// After a direct use the list stays direct to its end, and is noted again
/// once it is opened again; behind a section it is noted at once.
#[test]
fn noting_ends_at_a_direct_use_and_begins_again() {
    let mock = MockList::new();
    let r = mock.recorder(true);
    assert!(r.noting());
    {
        let _direct = section(&r);
        assert!(!r.noting());
        {
            let _inner = section(&r);
        }
        assert!(!r.noting(), "the outer section holds");
        let _ = r.raw();
    }
    assert!(r.noting(), "noted again behind a section");
    let _ = r.raw();
    assert!(!r.noting());
    {
        let _direct = section(&r);
    }
    assert!(!r.noting(), "a section does not begin what was not");
    closed(&r);
    r.forget();
    r.opened();
    assert!(r.noting());
    let none = mock.recorder(false);
    assert!(!none.noting() && none.section().is_none());
    closed(&r);
}

/// A title's wait for everything, put off behind a batch of builds: the wait
/// that names the builds is recorded first, in a call of its own.
#[test]
fn a_wait_for_everything_comes_behind_the_one_that_names_the_builds() {
    let (want, got) = (MockList::new(), MockList::new());
    let (a, b) = (want.recorder(false), got.recorder(false));
    for wait in [RT_BEFORE, RT_AFTER, FULL] {
        a.barrier(&[wait], &[]);
    }
    assert!(!b.rt_batch(&[(0, 10)], false));
    b.rt_before();
    b.rt_batch_done(&[(0, 10)], false);
    b.owe(&[FULL], &[]);
    b.settle();
    assert_eq!(want.taken(), got.taken());
}

/// A list of builds and draws by turns waits for what was noted once, at the
/// first build: its rest is recorded where it is.
#[test]
fn a_list_that_mixes_builds_and_draws_waits_once() {
    let (objects, mock) = (Objects::new(), MockList::new());
    let r = mock.recorder(true);
    // SAFETY: the mock's.
    unsafe { r.Dispatch(1, 1, 1) };
    for build in 0..20 {
        let direct = r.section();
        assert!(direct.is_none() && !r.noting(), "build {build}");
        // SAFETY: the mock's.
        unsafe {
            r.raw().Dispatch(2, build, 0);
            r.SetPipelineState(&objects.get(0));
            r.DrawInstanced(3, build, 0, 0);
        }
        // Made at once: no later build has anything to wait for.
        assert_eq!(mock.calls.lock().unwrap().len(), 1 + 3 * (build as usize + 1));
        assert_eq!(r.waiting(), 0);
        assert_eq!(objects.held(), 0);
    }
    closed(&r);
}

/// Letting go of an object while a list that names it is still being made
/// waits for nothing: the buffer holds it.
#[test]
fn an_object_is_let_go_without_a_wait_while_its_list_is_made() {
    let (objects, mock) = (Objects::new(), MockList::new());
    mock.slow.store(2_000, Ordering::Relaxed);
    let r = mock.recorder(true);
    for n in 0..24 {
        // SAFETY: the mock's.
        unsafe { r.SetPipelineState(&objects.get(n)) };
    }
    r.close(|| None).expect("noted");
    // (The references of this thread went with the loop, at least 48 ms ahead
    // of the last call.)
    let made = mock.calls.lock().unwrap().len();
    assert_eq!(objects.held(), 24);
    r.finished();
    assert!(made < 24, "{made} calls were waited for");
    assert_eq!(objects.held(), 24, "the card may still run the list");
    r.forget();
    assert_eq!(objects.held(), 0);
}

/// A panic while the calls are made ends nobody's wait but tells the one who
/// joins; nothing more is made, and the list can be used again.
#[test]
fn a_panic_on_our_thread_is_told_at_the_join() {
    let objects = Objects::new();
    let mock = MockList::new();
    let r = mock.recorder(true);
    let stream = r.stream.as_ref().unwrap();
    stream.panic_next();
    record(&r, &objects, 5, 2000, false);
    r.close(|| None).expect("noted");
    assert!(matches!(stream.join(), Err(Broken::Panicked)));
    assert_eq!(mock.closes.load(Ordering::Relaxed), 0, "a list cut short is not closed");
    assert!(matches!(stream.clear(), Err(Broken::Panicked)));
    assert_eq!(objects.held(), 0);
    mock.taken();
    r.opened();
    record(&r, &objects, 6, 700, false);
    closed(&r);
    assert_eq!(mock.closes.load(Ordering::Relaxed), 1);
    r.forget();
}

/// The answer of a `Close` made later reaches the one who joins, once.
#[test]
fn a_refused_close_is_told_at_the_join() {
    let mock = MockList::new();
    let r = mock.recorder(true);
    mock.answer.store(0x887A_0005_u32 as i32, Ordering::Relaxed);
    // SAFETY: the mock's.
    unsafe { r.Dispatch(1, 1, 1) };
    assert!(r.close(|| None).expect("noted"));
    let stream = r.stream.as_ref().unwrap();
    match stream.join() {
        Err(Broken::Close(e)) => assert_eq!(e.code().0, 0x887A_0005_u32 as i32),
        other => panic!("{other:?}"),
    }
    assert!(stream.join().is_ok());
    // With nothing noted the close is made where it is, and answers there.
    r.forget();
    r.opened();
    assert!(r.close(|| None).is_err());
}

/// The allocator takes another list only behind the real close.
#[test]
fn the_allocator_is_free_behind_the_close_and_not_before() {
    let mock = MockList::new();
    let r = mock.recorder(true);
    let (lease, free) = crate::allocators::lease_for_tests();
    let seen = Arc::new(AtomicU32::new(9));
    let (at_close, told) = (free.clone(), Arc::clone(&seen));
    *mock.at_close.lock().unwrap() = Some(Box::new(move || told.store(u32::from(at_close()), Ordering::SeqCst)));
    // SAFETY: the mock's.
    unsafe { r.Dispatch(1, 1, 1) };
    assert!(!free(), "recording");
    assert!(r.close(|| lease.closer()).expect("noted"));
    r.finished();
    assert_eq!(seen.load(Ordering::SeqCst), 0, "free while the close was made");
    assert!(free());
    drop(lease);
}

/// Lists let go at any point of their recording: the thread at work is waited
/// for, and nothing touches the list behind it.
#[test]
fn a_list_let_go_while_its_calls_are_made_is_waited_for() {
    let objects = Objects::new();
    for (round, close) in [false, true, false, true].into_iter().enumerate() {
        let mock = MockList::new();
        mock.slow.store(20, Ordering::Relaxed);
        let r = mock.recorder(true);
        record(&r, &objects, 11 + round as u64, 900, false);
        if close {
            r.close(|| None).expect("noted");
        }
        drop(r);
        let calls = mock.taken().len();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(mock.taken().len(), 0, "calls behind the drop, after {calls}");
        assert_eq!(mock.closes.load(Ordering::Relaxed), u32::from(close));
    }
    assert_eq!(objects.held(), 0);
}

mod mesh_tests;
mod first_use_tests;
