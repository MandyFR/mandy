//! A list of these tests' own writes down what it is told: what comes by way of [`super::Noting`] is what it would have been told without.
use std::fmt::Write as _;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::*;

/// One at a time: there is one carrier, and one list that is open.
static ALONE: Mutex<()> = Mutex::new(());

#[implement(ID3D12GraphicsCommandList7)]
struct Told {
    all: &'static Mutex<Vec<String>>,
    /// It does not close.
    broken: bool,
    /// What each call takes.
    slow: Duration,
}

impl Told_Impl {
    fn is(&self, what: String) {
        if !self.slow.is_zero() {
            std::thread::sleep(self.slow);
        }
        self.all.lock().unwrap().push(what);
    }
}

/// `count` items by their bytes.
fn bytes<T>(at: *const T, count: u32) -> String {
    if at.is_null() {
        return "none".into();
    }
    // SAFETY: what the list was given.
    let all = unsafe { std::slice::from_raw_parts(at.cast::<u32>(), count as usize * size_of::<T>() / 4) };
    all.iter().fold(String::new(), |mut text, word| {
        let _ = write!(text, "{word:x} ");
        text
    })
}

/// Where a copy goes or comes from, by its fields. (The four bytes behind its kind and the last four are nobody's, and of a part of a texture all that would say
/// how rows lie in a buffer.)
fn place(at: *const D3D12_TEXTURE_COPY_LOCATION) -> String {
    // SAFETY: what the list was given: its kind says which of the two stands there.
    unsafe {
        let of = (*at).pResource.as_ref().map_or(std::ptr::null_mut(), |r| r.as_raw());
        match (*at).Type {
            D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT => format!("{of:?} {:?}", (*at).Anonymous.PlacedFootprint),
            _ => format!("{of:?} part {}", (*at).Anonymous.SubresourceIndex),
        }
    }
}

/// The words of a texture's barrier.
const TEXTURES: usize = std::mem::offset_of!(D3D12_TEXTURE_BARRIER, Flags) / 4 + 1;

macro_rules! no {
    ($($name:ident($($arg:ident: $t:ty),*) $(-> $r:ty)?;)*) => {$(fn $name(&self, $($arg: $t),*) $(-> $r)? { unreachable!("{:?}", ($(std::any::type_name_of_val(&$arg),)*)) })*};
}
type Res<'a> = Ref<'a, ID3D12Resource>;

impl ID3D12Object_Impl for Told_Impl {
    no! {
        GetPrivateData(g: *const GUID, s: *mut u32, d: *mut c_void) -> Result<()>;
        SetPrivateData(g: *const GUID, s: u32, d: *const c_void) -> Result<()>;
        SetPrivateDataInterface(g: *const GUID, d: Ref<IUnknown>) -> Result<()>;
        SetName(n: &PCWSTR) -> Result<()>;
    }
}
impl ID3D12DeviceChild_Impl for Told_Impl {
    no! { GetDevice(id: *const GUID, d: *mut *mut c_void) -> Result<()>; }
}
impl ID3D12CommandList_Impl for Told_Impl {
    fn GetType(&self) -> D3D12_COMMAND_LIST_TYPE {
        D3D12_COMMAND_LIST_TYPE_DIRECT
    }
}
impl ID3D12GraphicsCommandList_Impl for Told_Impl {
    fn Close(&self) -> Result<()> {
        self.is("close".into());
        if self.broken { Err(E_INVALIDARG.into()) } else { Ok(()) }
    }
    fn DrawInstanced(&self, a: u32, b: u32, c: u32, d: u32) {
        self.is(format!("draw {a} {b} {c} {d}"));
    }
    fn DrawIndexedInstanced(&self, a: u32, b: u32, c: u32, d: i32, e: u32) {
        self.is(format!("indexed {a} {b} {c} {d} {e}"));
    }
    fn Dispatch(&self, x: u32, y: u32, z: u32) {
        self.is(format!("dispatch {x} {y} {z}"));
    }
    fn CopyBufferRegion(&self, a: Res, b: u64, c: Res, d: u64, e: u64) {
        self.is(format!("copy {:?} {b} {:?} {d} {e}", raw(&a), raw(&c)));
    }
    fn CopyTextureRegion(&self, to: *const D3D12_TEXTURE_COPY_LOCATION, x: u32, y: u32, z: u32, from: *const D3D12_TEXTURE_COPY_LOCATION, part: *const D3D12_BOX) {
        self.is(format!("copy {} to {x} {y} {z} from {} cut {}", place(to), place(from), bytes(part, 1)));
    }
    fn CopyResource(&self, a: Res, b: Res) {
        self.is(format!("copy {:?} {:?}", raw(&a), raw(&b)));
    }
    fn IASetPrimitiveTopology(&self, t: D3D_PRIMITIVE_TOPOLOGY) {
        self.is(format!("topology {t:?}"));
    }
    fn RSSetViewports(&self, n: u32, all: *const D3D12_VIEWPORT) {
        self.is(format!("viewports {n}: {}", bytes(all, n)));
    }
    fn RSSetScissorRects(&self, n: u32, all: *const RECT) {
        self.is(format!("scissors {n}: {}", bytes(all, n)));
    }
    fn OMSetBlendFactor(&self, f: *const f32) {
        self.is(format!("factor {}", bytes(f, 4)));
    }
    fn OMSetStencilRef(&self, v: u32) {
        self.is(format!("stencil {v}"));
    }
    fn SetPipelineState(&self, s: Ref<ID3D12PipelineState>) {
        self.is(format!("state {:?}", raw(&s)));
    }
    fn SetDescriptorHeaps(&self, n: u32, all: *const Option<ID3D12DescriptorHeap>) {
        self.is(format!("heaps {}", bytes(all, n)));
    }
    fn SetComputeRootSignature(&self, s: Ref<ID3D12RootSignature>) {
        self.is(format!("compute root {:?}", raw(&s)));
    }
    fn SetGraphicsRootSignature(&self, s: Ref<ID3D12RootSignature>) {
        self.is(format!("graphics root {:?}", raw(&s)));
    }
    fn SetComputeRootDescriptorTable(&self, n: u32, t: &D3D12_GPU_DESCRIPTOR_HANDLE) {
        self.is(format!("compute table {n} {:x}", t.ptr));
    }
    fn SetGraphicsRootDescriptorTable(&self, n: u32, t: &D3D12_GPU_DESCRIPTOR_HANDLE) {
        self.is(format!("graphics table {n} {:x}", t.ptr));
    }
    fn SetComputeRoot32BitConstant(&self, n: u32, w: u32, at: u32) {
        self.is(format!("compute word {n} {w} {at}"));
    }
    fn SetGraphicsRoot32BitConstant(&self, n: u32, w: u32, at: u32) {
        self.is(format!("graphics word {n} {w} {at}"));
    }
    fn SetComputeRoot32BitConstants(&self, n: u32, count: u32, words: *const c_void, at: u32) {
        self.is(format!("compute words {n} {}at {at}", bytes(words.cast::<u32>(), count)));
    }
    fn SetGraphicsRoot32BitConstants(&self, n: u32, count: u32, words: *const c_void, at: u32) {
        self.is(format!("graphics words {n} {}at {at}", bytes(words.cast::<u32>(), count)));
    }
    fn SetComputeRootConstantBufferView(&self, n: u32, at: u64) {
        self.is(format!("compute constants {n} {at:x}"));
    }
    fn SetGraphicsRootConstantBufferView(&self, n: u32, at: u64) {
        self.is(format!("graphics constants {n} {at:x}"));
    }
    fn SetComputeRootShaderResourceView(&self, n: u32, at: u64) {
        self.is(format!("compute bytes {n} {at:x}"));
    }
    fn SetGraphicsRootShaderResourceView(&self, n: u32, at: u64) {
        self.is(format!("graphics bytes {n} {at:x}"));
    }
    fn SetComputeRootUnorderedAccessView(&self, n: u32, at: u64) {
        self.is(format!("compute writes {n} {at:x}"));
    }
    fn SetGraphicsRootUnorderedAccessView(&self, n: u32, at: u64) {
        self.is(format!("graphics writes {n} {at:x}"));
    }
    fn IASetIndexBuffer(&self, v: *const D3D12_INDEX_BUFFER_VIEW) {
        self.is(format!("indices {}", bytes(v, 1)));
    }
    fn IASetVertexBuffers(&self, first: u32, n: u32, all: *const D3D12_VERTEX_BUFFER_VIEW) {
        self.is(format!("vertices {first} {n}: {}", bytes(all, n)));
    }
    fn OMSetRenderTargets(&self, n: u32, all: *const D3D12_CPU_DESCRIPTOR_HANDLE, row: BOOL, depth: *const D3D12_CPU_DESCRIPTOR_HANDLE) {
        self.is(format!("targets {n}: {}{row:?} {}", bytes(all, if row.as_bool() { 1 } else { n }), bytes(depth, 1)));
    }
    fn ClearDepthStencilView(&self, v: &D3D12_CPU_DESCRIPTOR_HANDLE, flags: D3D12_CLEAR_FLAGS, depth: f32, stencil: u8, n: u32, parts: *const RECT) {
        self.is(format!("clear depth {:x} {flags:?} {depth} {stencil} {n}: {}", v.ptr, bytes(parts, n)));
    }
    fn ClearRenderTargetView(&self, v: &D3D12_CPU_DESCRIPTOR_HANDLE, colour: *const f32, n: u32, parts: *const RECT) {
        self.is(format!("clear {:x} {}{n}: {}", v.ptr, bytes(colour, 4), bytes(parts, n)));
    }
    fn BeginQuery(&self, h: Ref<ID3D12QueryHeap>, k: D3D12_QUERY_TYPE, n: u32) {
        self.is(format!("query {:?} {k:?} {n}", raw(&h)));
    }
    fn EndQuery(&self, h: Ref<ID3D12QueryHeap>, k: D3D12_QUERY_TYPE, n: u32) {
        self.is(format!("query ends {:?} {k:?} {n}", raw(&h)));
    }
    fn ResolveQueryData(&self, h: Ref<ID3D12QueryHeap>, k: D3D12_QUERY_TYPE, a: u32, b: u32, to: Res, at: u64) {
        self.is(format!("queries {:?} {k:?} {a} {b} {:?} {at}", raw(&h), raw(&to)));
    }
    fn ResourceBarrier(&self, n: u32, all: *const D3D12_RESOURCE_BARRIER) {
        // SAFETY: what the list was given. (A change of state has seven words; the last four bytes are nobody's.)
        let each = (0..n as usize).map(|k| bytes(unsafe { all.add(k) }.cast::<[u32; 7]>(), 1));
        self.is(format!("older barriers {n}: {}", each.collect::<String>()));
    }
    fn SetMarker(&self, m: u32, d: *const c_void, n: u32) {
        self.is(format!("marker {m} {}", bytes(d.cast::<u8>(), n)));
    }
    fn ExecuteIndirect(&self, s: Ref<ID3D12CommandSignature>, most: u32, a: Res, at: u64, c: Res, c_at: u64) {
        self.is(format!("indirect {:?} {most} {:?} {at} {:?} {c_at}", raw(&s), raw(&a), raw(&c)));
    }
    no! {
        Reset(a: Ref<ID3D12CommandAllocator>, s: Ref<ID3D12PipelineState>) -> Result<()>;
        ClearState(s: Ref<ID3D12PipelineState>);
        CopyTiles(r: Res, a: *const D3D12_TILED_RESOURCE_COORDINATE, s: *const D3D12_TILE_REGION_SIZE, b: Res, o: u64, f: D3D12_TILE_COPY_FLAGS);
        ResolveSubresource(a: Res, b: u32, c: Res, d: u32, f: DXGI_FORMAT);
        ExecuteBundle(l: Ref<ID3D12GraphicsCommandList>);
        SOSetTargets(f: u32, n: u32, a: *const D3D12_STREAM_OUTPUT_BUFFER_VIEW);
        ClearUnorderedAccessViewUint(g: &D3D12_GPU_DESCRIPTOR_HANDLE, c: &D3D12_CPU_DESCRIPTOR_HANDLE, r: Res, v: *const u32, n: u32, p: *const RECT);
        ClearUnorderedAccessViewFloat(g: &D3D12_GPU_DESCRIPTOR_HANDLE, c: &D3D12_CPU_DESCRIPTOR_HANDLE, r: Res, v: *const f32, n: u32, p: *const RECT);
        DiscardResource(r: Res, p: *const D3D12_DISCARD_REGION);
        SetPredication(b: Res, a: u64, o: D3D12_PREDICATION_OP);
        BeginEvent(m: u32, d: *const c_void, n: u32);
        EndEvent();
    }
}
impl ID3D12GraphicsCommandList1_Impl for Told_Impl {
    fn OMSetDepthBounds(&self, a: f32, b: f32) {
        self.is(format!("bounds {a} {b}"));
    }
    no! {
        AtomicCopyBufferUINT(a: Res, b: u64, c: Res, d: u64, n: u32, o: *const Option<ID3D12Resource>, p: *const D3D12_SUBRESOURCE_RANGE_UINT64);
        AtomicCopyBufferUINT64(a: Res, b: u64, c: Res, d: u64, n: u32, o: *const Option<ID3D12Resource>, p: *const D3D12_SUBRESOURCE_RANGE_UINT64);
        SetSamplePositions(a: u32, b: u32, p: *const D3D12_SAMPLE_POSITION);
        ResolveSubresourceRegion(a: Res, b: u32, x: u32, y: u32, c: Res, d: u32, p: *const RECT, f: DXGI_FORMAT, m: D3D12_RESOLVE_MODE);
        SetViewInstanceMask(m: u32);
    }
}
impl ID3D12GraphicsCommandList2_Impl for Told_Impl {
    fn WriteBufferImmediate(&self, n: u32, all: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER, modes: *const D3D12_WRITEBUFFERIMMEDIATE_MODE) {
        // SAFETY: what the list was given: so many of each. (A mark has four bytes behind it that are nobody's.)
        let all = unsafe { std::slice::from_raw_parts(all, n as usize).iter().zip(std::slice::from_raw_parts(modes, n as usize)) };
        self.is(all.fold("marks".into(), |text, (w, mode)| format!("{text} {:x}={:x} as {}", w.Dest, w.Value, mode.0)));
    }
}
impl ID3D12GraphicsCommandList3_Impl for Told_Impl {
    no! { SetProtectedResourceSession(s: Ref<ID3D12ProtectedResourceSession>); }
}
impl ID3D12GraphicsCommandList4_Impl for Told_Impl {
    fn CopyRaytracingAccelerationStructure(&self, to: u64, from: u64, how: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE) {
        self.is(format!("structure {to:x} {from:x} {how:?}"));
    }
    fn BuildRaytracingAccelerationStructure(&self, d: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC, n: u32, sizes: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC) {
        // SAFETY: what the list was given: geometries one behind the other, of the kind each says it is.
        let text = unsafe {
            let of = &(*d).Inputs;
            let all = if of.Type == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL { std::slice::from_raw_parts(of.Anonymous.pGeometryDescs, of.NumDescs as usize) } else { &[] };
            all.iter().fold(format!("build {}", if of.Flags.0 & D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE.0 != 0 { "again" } else { "anew" }), |text, g| {
                if g.Type == D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
                    let t = g.Anonymous.Triangles;
                    format!("{text}, {} numbers at {:x} of {} corners at {:x}", t.IndexCount, t.IndexBuffer, t.VertexCount, t.VertexBuffer.StartAddress)
                } else {
                    let b = g.Anonymous.AABBs;
                    format!("{text}, {} boxes at {:x}", b.AABBCount, b.AABBs.StartAddress)
                }
            })
        };
        self.is(text);
        // SAFETY: as above.
        let d = unsafe { &*d };
        self.is(format!("its places: {:x} {:x} {:x} {:x}", d.DestAccelerationStructureData, d.SourceAccelerationStructureData, d.ScratchAccelerationStructureData, d.Inputs.Flags.0));
        // SAFETY: as above: so many of them.
        (0..n as usize).for_each(|k| self.is(format!("its size goes to {:x}", unsafe { (*sizes.add(k)).DestBuffer })));
    }
    no! {
        BeginRenderPass(n: u32, t: *const D3D12_RENDER_PASS_RENDER_TARGET_DESC, d: *const D3D12_RENDER_PASS_DEPTH_STENCIL_DESC, f: D3D12_RENDER_PASS_FLAGS);
        EndRenderPass();
        InitializeMetaCommand(c: Ref<ID3D12MetaCommand>, d: *const c_void, n: usize);
        ExecuteMetaCommand(c: Ref<ID3D12MetaCommand>, d: *const c_void, n: usize);
        EmitRaytracingAccelerationStructurePostbuildInfo(d: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC, n: u32, a: *const u64);
        SetPipelineState1(s: Ref<ID3D12StateObject>);
        DispatchRays(d: *const D3D12_DISPATCH_RAYS_DESC);
    }
}
impl ID3D12GraphicsCommandList5_Impl for Told_Impl {
    no! {
        RSSetShadingRate(r: D3D12_SHADING_RATE, c: *const D3D12_SHADING_RATE_COMBINER);
        RSSetShadingRateImage(i: Res);
    }
}
impl ID3D12GraphicsCommandList6_Impl for Told_Impl {
    fn DispatchMesh(&self, x: u32, y: u32, z: u32) {
        self.is(format!("mesh {x} {y} {z}"));
    }
}
impl ID3D12GraphicsCommandList7_Impl for Told_Impl {
    fn Barrier(&self, n: u32, groups: *const D3D12_BARRIER_GROUP) {
        // SAFETY: what the list was given.
        let all = unsafe { std::slice::from_raw_parts(groups, n as usize) };
        let text = all.iter().fold(String::new(), |text, g| {
            // SAFETY: the pointer of the group's kind.
            let its = unsafe {
                match g.Type {
                    D3D12_BARRIER_TYPE_GLOBAL => bytes(g.Anonymous.pGlobalBarriers, g.NumBarriers),
                    // (Its last four bytes are nobody's.)
                    D3D12_BARRIER_TYPE_TEXTURE => (0..g.NumBarriers as usize).map(|k| bytes(g.Anonymous.pTextureBarriers.add(k).cast::<[u32; TEXTURES]>(), 1)).collect(),
                    _ => bytes(g.Anonymous.pBufferBarriers, g.NumBarriers),
                }
            };
            format!("{text}{:?} {}: {its}", g.Type, g.NumBarriers)
        });
        self.is(format!("barriers {text}"));
    }
}

/// A list that writes down what it is told, and what it was told.
pub(in crate::render) fn told(broken: bool, slow: Duration) -> (&'static Mutex<Vec<String>>, ID3D12GraphicsCommandList7) {
    let all: &'static Mutex<Vec<String>> = Box::leak(Box::default());
    (all, Told { all, broken, slow }.into())
}

/// An object that is nothing but an address. (Nobody looks at it.)
fn at<T: Interface>(address: usize) -> ManuallyDrop<T> {
    // SAFETY: neither used nor let go of.
    ManuallyDrop::new(unsafe { T::from_raw(address as *mut c_void) })
}

/// Everything a recorder calls, with numbers of the `n`th time; what is given by address is gone afterwards.
fn records(l: &ID3D12GraphicsCommandList7, n: u32) {
    let far = u64::from(n) << 33 | 0x40;
    let object = |k: usize| 0x1000 * (n as usize + 1) + 0x10 * k;
    let buffer = |k| at::<ID3D12Resource>(object(k));
    // SAFETY: a list of these tests, which only writes down what it is told.
    unsafe {
        let heaps = ManuallyDrop::new([Some(ManuallyDrop::into_inner(at::<ID3D12DescriptorHeap>(object(1)))), Some(ManuallyDrop::into_inner(at(object(2))))]);
        l.SetDescriptorHeaps(&*heaps);
        l.SetPipelineState(&*at::<ID3D12PipelineState>(object(3)));
        l.SetGraphicsRootSignature(&*at::<ID3D12RootSignature>(object(4)));
        l.SetComputeRootSignature(&*at::<ID3D12RootSignature>(object(5)));
        l.SetPipelineState(None::<&ID3D12PipelineState>);
        let mut words: Vec<u32> = (0..n % 64 + 1).map(|k| k ^ n).collect();
        l.SetGraphicsRoot32BitConstants(1, words.len() as u32, words.as_ptr().cast(), 0);
        l.SetComputeRoot32BitConstants(2, words.len() as u32, words.as_ptr().cast(), 3);
        words.fill(u32::MAX);
        l.SetGraphicsRoot32BitConstant(3, n, 1);
        l.SetComputeRoot32BitConstant(4, n, 2);
        for k in 0..3 {
            let at = far + u64::from(k);
            l.SetGraphicsRootConstantBufferView(k, at);
            l.SetComputeRootConstantBufferView(k, at);
            l.SetGraphicsRootShaderResourceView(k, at);
            l.SetComputeRootShaderResourceView(k, at);
            l.SetGraphicsRootUnorderedAccessView(k, at);
            l.SetComputeRootUnorderedAccessView(k, at);
            l.SetGraphicsRootDescriptorTable(k, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: at });
            l.SetComputeRootDescriptorTable(k, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: at });
        }
        let port = |k: u32| D3D12_VIEWPORT { TopLeftX: k as f32, Width: n as f32, MaxDepth: 1.0, ..Default::default() };
        l.RSSetViewports(&[port(1), port(2)]);
        let part = |k: i32| RECT { left: k, top: n as i32, right: 7, bottom: 9 };
        l.RSSetScissorRects(&[part(1), part(2), part(3)]);
        l.OMSetBlendFactor(Some(&[0.5, 1.0, n as f32, 0.0]));
        l.OMSetBlendFactor(None);
        l.OMSetStencilRef(n);
        l.OMSetDepthBounds(0.25, n as f32);
        l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        l.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW { BufferLocation: far, SizeInBytes: n, Format: DXGI_FORMAT_R16_UINT }));
        l.IASetIndexBuffer(None);
        let vertices = |k: u32| D3D12_VERTEX_BUFFER_VIEW { BufferLocation: far + 1, SizeInBytes: n, StrideInBytes: k };
        l.IASetVertexBuffers(2, Some(&[vertices(4), vertices(8)]));
        l.IASetVertexBuffers(0, None);
        let handle = |k: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: object(k) };
        let targets = [handle(6), handle(7), handle(8)];
        l.OMSetRenderTargets(3, Some(targets.as_ptr()), false, Some(&handle(9)));
        l.OMSetRenderTargets(2, Some(targets.as_ptr()), true, None);
        l.OMSetRenderTargets(0, None, false, Some(&handle(9)));
        l.ClearDepthStencilView(handle(9), D3D12_CLEAR_FLAG_DEPTH, 0.5, 3, Some(&[part(4)]));
        l.ClearDepthStencilView(handle(9), D3D12_CLEAR_FLAG_STENCIL, 0.0, 4, None);
        l.ClearRenderTargetView(handle(6), &[1.0, 2.0, 3.0, n as f32], None);
        l.ClearRenderTargetView(handle(6), &[0.0; 4], Some(&[part(5), part(6)]));
        let everywhere = [D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_ALL, SyncAfter: D3D12_BARRIER_SYNC_DRAW, ..Default::default() }];
        let textures: Vec<ManuallyDrop<D3D12_TEXTURE_BARRIER>> =
            (0..n % 5 + 1).map(|k| ManuallyDrop::new(D3D12_TEXTURE_BARRIER { LayoutAfter: D3D12_BARRIER_LAYOUT_COMMON, pResource: std::mem::transmute_copy(&buffer(k as usize)), ..Default::default() })).collect();
        let of_all = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: everywhere.as_ptr() } };
        let of_textures = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: textures.len() as u32, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: textures.as_ptr().cast() } };
        l.Barrier(&[of_all, of_textures]);
        // More groups than a note has room for, and more barriers than a page.
        l.Barrier(&[of_all; 5]);
        if n % 16 == 0 {
            let many = vec![everywhere[0]; 2_000];
            l.Barrier(&[D3D12_BARRIER_GROUP { NumBarriers: 2_000, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: many.as_ptr() }, ..of_all }]);
        }
        drop(textures);
        l.CopyBufferRegion(&*buffer(1), far, &*buffer(2), 5, 6);
        l.CopyResource(&*buffer(3), &*buffer(4));
        let location = |k: usize, kind, what| ManuallyDrop::new(D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&buffer(k)), Type: kind, Anonymous: what });
        let laid = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: far, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R16_UINT, Width: 6, Height: n, Depth: 8, RowPitch: 9 } };
        let texels = location(5, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: n });
        let rows = location(6, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: laid });
        l.CopyTextureRegion(&*texels, 1, 2, n, &*rows, Some(&D3D12_BOX { left: 1, top: 2, front: 3, right: 4, bottom: 5, back: n }));
        l.CopyTextureRegion(&*rows, 1, 2, 3, &*texels, None);
        let queries = at::<ID3D12QueryHeap>(object(10));
        l.BeginQuery(&*queries, D3D12_QUERY_TYPE_OCCLUSION, n);
        l.EndQuery(&*queries, D3D12_QUERY_TYPE_OCCLUSION, n);
        l.ResolveQueryData(&*queries, D3D12_QUERY_TYPE_OCCLUSION, 1, n, &*buffer(7), far);
        // One that is not noted stands where it was made.
        l.SetMarker(0, Some(words.as_ptr().cast()), 4);
        l.CopyRaytracingAccelerationStructure(far, far + 1, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT);
        l.ExecuteIndirect(&*at::<ID3D12CommandSignature>(object(11)), 1, &*buffer(8), far, None::<&ID3D12Resource>, 0);
        l.DrawInstanced(3, n, 1, 0);
        l.DrawIndexedInstanced(n, 2, 3, -4, 5);
        l.Dispatch(n, 1, 2);
        l.DispatchMesh(n, 3, 4);
    }
}

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// As a recorder begins one that is noted.
fn begin(noting: &'static Noting) {
    HERE.set(true);
    assert!(begins());
    assert!(!begins(), "one at a time");
    HERE.set(false);
    assert!(noting.begin());
}

#[test]
fn a_list_is_told_the_same_in_the_same_order() {
    let _alone = alone();
    let (without, plain) = told(false, Duration::ZERO);
    let (with, real) = told(false, Duration::ZERO);
    let (noting, stands) = Noting::of(&real);
    // (The same list again and again, as the renderer uses them.)
    for list in 0..4 {
        begin(noting);
        for n in 0..150 {
            for l in [&plain, &stands] {
                records(l, 1000 * list + n);
            }
        }
        // SAFETY: lists of these tests.
        unsafe {
            assert_eq!(stands.GetType(), D3D12_COMMAND_LIST_TYPE_DIRECT);
            plain.Close().unwrap();
            stands.Close().unwrap();
        }
        noting.done().unwrap();
        let (mut without, mut with) = (without.lock().unwrap(), with.lock().unwrap());
        assert!(without.len() > 150 * 60);
        assert_eq!(without.len(), with.len());
        for (n, (a, b)) in without.iter().zip(with.iter()).enumerate() {
            assert_eq!(a, b, "call {n}");
        }
        without.clear();
        with.clear();
    }
}

#[test]
fn who_needs_the_list_has_all_that_was_noted_in_it() {
    let _alone = alone();
    let (told, real) = told(false, Duration::from_millis(1));
    let (noting, stands) = Noting::of(&real);
    begin(noting);
    // SAFETY: a list of these tests.
    unsafe {
        (0..40).for_each(|n| stands.Dispatch(n, 0, 0));
        assert!(told.lock().unwrap().len() < 40, "it is still at it");
        all_done();
        assert_eq!(told.lock().unwrap().len(), 40);
        (40..60).for_each(|n| stands.Dispatch(n, 0, 0));
        let own = noting.plain();
        assert_eq!(told.lock().unwrap().len(), 60);
        assert_eq!(own.as_raw(), real.as_raw());
        own.Dispatch(60, 0, 0);
    }
    assert!(!OPEN.load(Relaxed), "another may be noted now");
    let wanted: Vec<_> = (0..61).map(|n| format!("dispatch {n} 0 0")).collect();
    assert_eq!(*told.lock().unwrap(), wanted);
}

#[test]
fn a_list_that_does_not_close_is_known_before_it_would_run() {
    let _alone = alone();
    let (_, real) = told(true, Duration::ZERO);
    let (noting, stands) = Noting::of(&real);
    begin(noting);
    // SAFETY: a list of these tests.
    unsafe { stands.Close() }.unwrap();
    assert_eq!(noting.done().unwrap_err().code(), E_INVALIDARG);
}

/// One that is thrown away before it was closed is waited for like the others; and what stood for a list whose recorder went back to it still does.
#[test]
fn a_list_may_end_without_being_closed() {
    let _alone = alone();
    let (told, real) = told(false, Duration::ZERO);
    let (noting, stands) = Noting::of(&real);
    begin(noting);
    // SAFETY: a list of these tests.
    unsafe {
        stands.Dispatch(1, 1, 1);
        noting.done().unwrap();
        assert_eq!(told.lock().unwrap().len(), 1);
        begin(noting);
        stands.Dispatch(2, 2, 2);
        noting.plain();
        stands.Dispatch(3, 3, 3);
        stands.RSSetScissorRects(&[RECT::default()]);
        stands.Close().unwrap();
    }
    assert_eq!(told.lock().unwrap()[1..], ["dispatch 2 2 2", "dispatch 3 3 3", "scissors 1: 0 0 0 0 ", "close"]);
}

/// The carrier sleeps between two frames, and while the noting thread has nothing for it: nobody waits longer than that takes.
#[test]
fn a_carrier_that_sleeps_is_woken() {
    let _alone = alone();
    let (told, real) = told(false, Duration::ZERO);
    let (noting, stands) = Noting::of(&real);
    for n in 0..20 {
        std::thread::sleep(Duration::from_millis(3));
        begin(noting);
        // SAFETY: a list of these tests.
        unsafe {
            stands.Dispatch(n, 1, 1);
            std::thread::sleep(Duration::from_millis(3));
            stands.Dispatch(n, 2, 2);
            stands.Close().unwrap();
        }
        noting.done().unwrap();
        assert_eq!(told.lock().unwrap().len(), 3 * (n as usize + 1));
    }
}

#[test]
fn where_nothing_is_said_the_processor_decides() {
    let _alone = alone();
    assert!(wanted(false, true) && !wanted(false, false));
    if std::env::var_os(SWITCH).is_none() {
        assert_eq!(on(), super::super::tick::has_room_to_note());
        assert!(on() || job(LIGHTING).is_none() && !begins());
    }
}
