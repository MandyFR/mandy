//! The pool of hit-triangle positions (`LEONIDA_HW_RT_POSITIONS=1`, off by
//! default, with `LEONIDA_HW_RT=1` running).
//!
//! A lifted ray query whose program reads the hit triangle's three vertices
//! from the structure (to make its normal: characters' eyes are one) gets a
//! made-up triangle facing the ray without this. With it, each host bottom
//! level also has a copy of its triangles' positions in one pool buffer
//! ([`Range`]), written by a pass of ours ([`TRIANGLES`]) from the inputs its
//! build or refit reads, after it; each host top level an array of one dword
//! an instance, written by the instances' remap beside the instances
//! (`REMAP_HLSL` with `HIT_POSITIONS`): the pool offset of the copy of the
//! bottom level the instance names, or [`NONE`]. A translated program that
//! reads the hit triangle (`leonida_shader::emit::SLOT_HIT_POOL`) is given the
//! pool ([`pool`]) and the array of the top level it traces ([`array`]) as
//! root views, and the pool's size ([`pool_size`]).
//!
//! The pool is made only with the switch on and hardware ray tracing running
//! (`super::manager`), at `LEONIDA_HW_RT_POSITIONS_MB` MiB (128 unset).
//!
//! Ported from TrustNo1/Darner 75577da4 (`crates/darner-gpu/src/hwrt/`, the
//! pool, its ranges, the copies' pass, GPL-3.0); the layout and the pass come
//! from the port its README credits. Adapted to this tree's host side, whose
//! structures are buffers of their own by console address: a copy lives with
//! its host bottom level, and an array with the top level's console address.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::host::HostList;

/// The pool's size, `LEONIDA_HW_RT_POSITIONS_MB` (MiB, 1 to 4095: a pool
/// offset is a dword), [`POOL_MB`] unset or out of range.
pub(super) fn pool_bytes() -> u64 {
    static MB: OnceLock<u64> = OnceLock::new();
    *MB.get_or_init(|| {
        std::env::var("LEONIDA_HW_RT_POSITIONS_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&mb| (1..4096).contains(&mb))
            .unwrap_or(POOL_MB)
            << 20
    })
}

/// [`pool_bytes`] unset. A copy is 36 bytes a triangle: 128 MiB hold 3.7
/// million; the pool is card memory for the process's life, taken whole at
/// the start. Darner's 512 held 16 MiB at most in a city, none refused (RTX
/// 4070 Laptop 8 GB, Series S, autopilot, 2026-12-09): 384 MiB of card memory
/// back on an 8 GB card, with eight times that use still in room.
const POOL_MB: u64 = 128;

/// An instance array's dword for an instance whose bottom level has no copy.
pub(super) const NONE: u32 = u32::MAX;

/// A range of the pool: a bottom level's copy of its triangles' positions, or
/// a top level's instance array. Its bytes go back to the pool when the last
/// holder lets it go: the host structure it belongs to (retired past the
/// submissions in flight), the top levels built while it was alive, and each
/// list that wrote or bound it (until that list is reset).
///
/// A copy: dword 0 the geometries G, dwords 1 to G the first triangle of each
/// geometry, dword G + 1 the triangles; from byte 4 (G + 2) 36 bytes a
/// triangle, its three vertices' float3 in the order of its indices, after
/// the geometry's Transform3x4 (the bottom level's space). An array: one
/// dword an instance, in the top level's instance order.
pub(crate) struct Range {
    pub(super) at: u64,
    pub(super) len: u64,
    /// A copy's triangles; 0 for an array.
    triangles: u64,
    array: bool,
}

impl Drop for Range {
    fn drop(&mut self) {
        if let Some(p) = ranges().as_mut() {
            p.give(self);
        }
    }
}

/// The pool's ranges: free ones by offset, and what is in use (for the
/// report).
struct Pool {
    free: Runs,
    used: u64,
    most: u64,
    copies: u64,
    triangles: u64,
    arrays: u64,
}

impl Pool {
    fn new(size: u64) -> Pool {
        Pool { free: Runs::new(size), used: 0, most: 0, copies: 0, triangles: 0, arrays: 0 }
    }

    /// The first free range of `len` bytes (a multiple of 16).
    fn take(&mut self, len: u64, triangles: u64, array: bool) -> Option<Range> {
        let at = self.free.take(len)?;
        self.used += len;
        self.most = self.most.max(self.used);
        if array {
            self.arrays += 1;
        } else {
            self.copies += 1;
            self.triangles += triangles;
        }
        Some(Range { at, len, triangles, array })
    }

    /// `r`'s bytes free again, joined with the free ranges beside them.
    fn give(&mut self, r: &Range) {
        self.free.give(r.at, r.len);
        self.used -= r.len;
        if r.array {
            self.arrays -= 1;
        } else {
            self.copies -= 1;
            self.triangles -= r.triangles;
        }
    }
}

static POOL: Mutex<Option<Pool>> = Mutex::new(None);

/// The pool's ranges (taken with no other lock of this module held).
fn ranges() -> std::sync::MutexGuard<'static, Option<Pool>> {
    POOL.lock().unwrap_or_else(|e| e.into_inner())
}

/// A range of `len` bytes (on 16), or `None` when the pool has no room (or
/// there is no pool; counted).
fn allocate(len: u64, triangles: u64, array: bool) -> Option<Arc<Range>> {
    let len = len.max(16).next_multiple_of(16);
    let r = ranges().as_mut().and_then(|p| p.take(len, triangles, array)).map(Arc::new);
    if r.is_none() {
        count(if array { X_ARRAYS_REFUSED } else { X_REFUSED }, 1);
    }
    r
}

/// Positions' counts ([`COUNTS`]): copies written, their triangles, copies
/// refused (no room), instance arrays made, arrays refused (no room: the top
/// level's instances get [`NONE`]), arrays made anew at another place for a
/// top level that had a smaller one.
const X_WRITTEN: usize = 0;
const X_TRIANGLES: usize = 1;
const X_REFUSED: usize = 2;
const X_ARRAYS: usize = 3;
const X_ARRAYS_REFUSED: usize = 4;
const X_ARRAYS_MOVED: usize = 5;
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

fn count(i: usize, n: u64) {
    COUNTS[i].fetch_add(n, Ordering::Relaxed);
}

/// The triangles of a geometry as the host builds it (D3D12's primitive
/// indices run below it); 0 for boxes.
pub(super) fn triangles_of(d: &D3D12_RAYTRACING_GEOMETRY_DESC) -> u32 {
    if d.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
        return 0;
    }
    // SAFETY: a triangle description (its type says so).
    let t = unsafe { d.Anonymous.Triangles };
    if t.VertexCount == 0 || t.VertexBuffer.StartAddress == 0 {
        0
    } else if t.IndexFormat == DXGI_FORMAT_UNKNOWN {
        t.VertexCount / 3
    } else {
        t.IndexCount / 3
    }
}

/// The bytes of a copy of `geometries`, with their triangles.
pub(super) fn copy_len(geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC]) -> (u64, u64) {
    let triangles: u64 = geometries.iter().map(|g| u64::from(triangles_of(g))).sum();
    (4 * (geometries.len() as u64 + 2) + 36 * triangles, triangles)
}

/// The copy for a bottom level of `geometries` that had `had`: the same
/// range when it is the size the geometries need (a refit, or a build of the
/// same shape), else a new one (`None`: no room, counted).
pub(super) fn copy_for(had: Option<&Arc<Range>>, geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC]) -> Option<Arc<Range>> {
    let (len, triangles) = copy_len(geometries);
    let len16 = len.max(16).next_multiple_of(16);
    match had {
        Some(r) if r.len == len16 => Some(r.clone()),
        _ => allocate(len, triangles, false),
    }
}

/// The top levels' instance arrays by the console structure's address, from
/// its first build until the title gives that memory back ([`arrays_end`]).
static ARRAYS: Mutex<BTreeMap<u64, Arc<Range>>> = Mutex::new(BTreeMap::new());

fn arrays() -> std::sync::MutexGuard<'static, BTreeMap<u64, Arc<Range>>> {
    ARRAYS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title gives `len` bytes at `at` back: the instance arrays of the top
/// levels named there go (a list or table that holds one keeps it until it
/// is reset or replaced).
pub(super) fn arrays_end(at: u64, len: u64) {
    let ended: Vec<Arc<Range>> = {
        let mut a = arrays();
        let names: Vec<u64> = a.range(at..at.saturating_add(len.max(1))).map(|(&n, _)| n).collect();
        names.into_iter().filter_map(|n| a.remove(&n)).collect()
    };
    drop(ended);
}

/// The instance array of the top level at console address `tlas` built of
/// `count` instances: one for the address, at one place from its first build
/// on, so that a list recorded before a build and run after it (the top level
/// is built again in place every frame) reads the array that build writes. A
/// build of more instances than it holds gets a new one, twice as large, at
/// another place (counted). `None` when the pool has no room (counted): the
/// remap then writes no array and every instance reads as no copy.
pub(super) fn instance_array(tlas: u64, count: u32) -> Option<Arc<Range>> {
    let len = u64::from(count.max(1)) * 4;
    if let Some(r) = arrays().get(&tlas).filter(|r| r.len >= len) {
        return Some(r.clone());
    }
    let made = allocate(len.next_power_of_two().max(256), 0, true)?;
    count_array(arrays().insert(tlas, made.clone()).is_some());
    Some(made)
}

fn count_array(moved: bool) {
    count(X_ARRAYS, 1);
    if moved {
        count(X_ARRAYS_MOVED, 1);
    }
}

/// The card address of the instance array of the top level at console
/// address `tlas`, held on `list` while it runs; for a top level with no
/// array, the pool's start (a top level without instances has no hit, so it
/// is not read; one whose array could not be made reads [`NONE`] nowhere:
/// the program checks every offset against the pool's size). `None` without
/// a pool.
pub(crate) fn array(list: &HostList, tlas: u64) -> Option<u64> {
    let pool = pool()?;
    let found = (tlas != 0).then(|| arrays().get(&tlas).cloned()).flatten();
    Some(match found {
        Some(r) => {
            let at = pool + r.at;
            list.hold(Box::new(r));
            at
        }
        None => pool,
    })
}

// ---- free runs ----

/// Free runs of a range of bytes, taken first fit: offset to length, none
/// touching another.
struct Runs(BTreeMap<u64, u64>);

impl Runs {
    /// `len` bytes, all free.
    fn new(len: u64) -> Runs {
        Runs(BTreeMap::from([(0, len)]))
    }

    /// The first free run of `len` bytes.
    fn take(&mut self, len: u64) -> Option<u64> {
        let (&at, &free) = self.0.iter().find(|e| *e.1 >= len)?;
        self.0.remove(&at);
        if free > len {
            self.0.insert(at + len, free - len);
        }
        Some(at)
    }

    /// `len` bytes at `at` free again, joined with the free runs beside them.
    fn give(&mut self, at: u64, len: u64) {
        let (mut from, mut n) = (at, len);
        if let Some((&before, &l)) = self.0.range(..at).next_back()
            && before + l == at
        {
            self.0.remove(&before);
            from = before;
            n += l;
        }
        if let Some(l) = self.0.remove(&(at + len)) {
            n += l;
        }
        self.0.insert(from, n);
    }
}

// ---- the pool and its pass ----

/// The pool and the pass that writes the copies, made with the manager when
/// the switch is on ([`Positions::new`]).
pub(super) struct Positions {
    /// The pool, in unordered access for good (written by our passes, read
    /// by translated programs through a root UAV).
    _pool: ID3D12Resource,
    gpu: u64,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Positions {}
// SAFETY: as above.
unsafe impl Sync for Positions {}

/// The pool's card address once it is made ([`Positions::new`]).
static POOL_GPU: AtomicU64 = AtomicU64::new(0);

impl Positions {
    /// The pool of [`pool_bytes`] and the copies' pass; `None` (said) where
    /// they cannot be made: hardware ray tracing then runs without them.
    pub(super) fn new(device: &ID3D12Device) -> Option<Positions> {
        let size = pool_bytes();
        let made = (|| -> windows::core::Result<Positions> {
            let code = crate::host::compile(TRIANGLES, s!("main"), s!("cs_5_1"))?;
            // SAFETY: the compiled pass carries its own root signature.
            let (root, pso) = unsafe {
                let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
                let pso: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })?;
                (root, pso)
            };
            let pool = super::create_default_buffer(
                device,
                size,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )?;
            crate::host::name(&pool, || "hardware ray tracing: the positions' pool".into());
            // SAFETY: a live buffer, held for the process's life.
            let gpu = unsafe { pool.GetGPUVirtualAddress() };
            Ok(Positions { _pool: pool, gpu, root, pso })
        })();
        match made {
            Ok(p) => {
                *ranges() = Some(Pool::new(size));
                POOL_GPU.store(p.gpu, Ordering::Release);
                tracing::info!(mb = size >> 20, "hardware ray tracing: the triangles' positions are copied into a pool (LEONIDA_HW_RT_POSITIONS=1)");
                Some(p)
            }
            Err(e) => {
                tracing::warn!(
                    mb = size >> 20,
                    error = %e,
                    "hardware ray tracing: the positions' pool or pass could not be made (its size: LEONIDA_HW_RT_POSITIONS_MB); hit triangles stay made up"
                );
                None
            }
        }
    }

    /// Records [`TRIANGLES`] for each bottom level of `writes` (its
    /// geometries as its build took them, its range): one dispatch a
    /// geometry. Sets a compute root signature and pipeline of ours.
    pub(super) fn write_copies(
        &self,
        list: &HostList,
        l: &ID3D12GraphicsCommandList4,
        writes: &[(&[D3D12_RAYTRACING_GEOMETRY_DESC], Arc<Range>)],
    ) {
        if writes.is_empty() {
            return;
        }
        let align = |a: u64| (a & !15, (a & 15) as u32);
        // SAFETY: an open list; our pass and its root signature live as long
        // as the process.
        unsafe {
            l.SetComputeRootSignature(&self.root);
            l.SetPipelineState(&self.pso);
        }
        for (geometries, range) in writes {
            let count_g = geometries.len() as u32;
            let mut first = 0u32;
            for (g, d) in geometries.iter().enumerate() {
                let triangles = triangles_of(d);
                // (boxes and empty geometries: the header's dwords only, every
                // view at the pool, which nothing reads)
                let t = if triangles == 0 {
                    D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC::default()
                } else {
                    // SAFETY: a triangle description (`triangles_of`).
                    unsafe { d.Anonymous.Triangles }
                };
                let index_size = match t.IndexFormat {
                    DXGI_FORMAT_R16_UINT => 2,
                    DXGI_FORMAT_R32_UINT => 4,
                    _ => 0,
                };
                let any = if t.VertexBuffer.StartAddress != 0 { t.VertexBuffer.StartAddress } else { self.gpu };
                let (vb, vbias) = align(any);
                let (ib, ibias) = align(if index_size != 0 && t.IndexBuffer != 0 { t.IndexBuffer } else { any });
                let (tf, tbias) = align(if t.Transform3x4 != 0 { t.Transform3x4 } else { any });
                let groups = triangles.div_ceil(64).clamp(1, MOST_GROUPS);
                let constants = [
                    triangles,
                    first,
                    g as u32,
                    count_g,
                    t.VertexFormat.0 as u32,
                    t.VertexBuffer.StrideInBytes as u32,
                    t.VertexCount,
                    vbias,
                    index_size,
                    ibias,
                    u32::from(t.Transform3x4 != 0),
                    tbias,
                    groups * 64,
                    0,
                    0,
                    0,
                ];
                // SAFETY: an open list; the inputs live while the list holds
                // them (the build's), the pool as long as the process.
                unsafe {
                    l.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
                    l.SetComputeRootShaderResourceView(1, vb);
                    l.SetComputeRootShaderResourceView(2, ib);
                    l.SetComputeRootShaderResourceView(3, tf);
                    l.SetComputeRootUnorderedAccessView(4, self.gpu + range.at);
                    l.Dispatch(groups, 1, 1);
                }
                first += triangles;
            }
            list.hold(Box::new(range.clone()));
            count(X_WRITTEN, 1);
            count(X_TRIANGLES, u64::from(first));
        }
        // The copies are read by the programs recorded after (and the next
        // writes of the same ranges wait for these).
        let uav = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
        // SAFETY: an open list.
        unsafe { l.ResourceBarrier(&[uav]) };
    }

    /// The pool's card address.
    pub(super) fn gpu(&self) -> u64 {
        self.gpu
    }
}

/// Thread groups our pass dispatches at most in x; its threads step by the
/// threads dispatched (D3D12's limit is 65535).
const MOST_GROUPS: u32 = 65535;

/// The pool's card address, for a translated program that reads the
/// positions (root UAV `u<SLOT_HIT_POOL>`); `None` without a pool.
pub(crate) fn pool() -> Option<u64> {
    let gpu = POOL_GPU.load(Ordering::Acquire);
    (gpu != 0).then_some(gpu)
}

/// The pool's bytes where there is one, else 0: the user-data dword
/// `leonida_shader::emit::USER_HIT_POSITIONS` (0: the program reads neither
/// the pool nor the arrays, which are then not bound).
pub(crate) fn pool_size() -> u32 {
    // (At most 4095 MiB: `pool_bytes`.)
    pool().map_or(0, |_| pool_bytes() as u32)
}

/// The pool's counts for the hardware ray-tracing report line, with a pool.
pub(super) fn report() -> Option<String> {
    pool()?;
    let (used, most, copies, triangles, arrays) =
        ranges().as_ref().map_or((0, 0, 0, 0, 0), |p| (p.used, p.most, p.copies, p.triangles, p.arrays));
    let c = |i: usize| COUNTS[i].load(Ordering::Relaxed);
    Some(format!(
        "positions' pool {} MB, {} MB used (most {} MB): copies {copies} alive ({triangles} triangles), {} written \
         ({} triangles), {} refused; instance arrays {arrays} alive, {} made, {} refused, {} moved",
        pool_bytes() >> 20,
        used >> 20,
        most >> 20,
        c(X_WRITTEN),
        c(X_TRIANGLES),
        c(X_REFUSED),
        c(X_ARRAYS),
        c(X_ARRAYS_REFUSED),
        c(X_ARRAYS_MOVED),
    ))
}

/// The per-slot pool offsets of a remap table's entries (`entries` as
/// `super::table_entries` makes them), from the copies of the host bottom
/// levels by console address: [`NONE`] for an empty slot, a structure
/// waiting for its build, or one with no copy.
pub(super) fn slot_copies(entries: &[[u64; 2]], copies: &HashMap<u64, u32>) -> Vec<u32> {
    entries
        .iter()
        .map(|e| if e[0] == 0 || e[1] == 0 { NONE } else { copies.get(&e[0]).copied().unwrap_or(NONE) })
        .collect()
}

/// A bottom level's copy of its triangles' positions ([`Range`]), one
/// geometry a dispatch, from the inputs its build reads: vertices at `vbias`
/// bytes into t0 (stride, count, the DXGI format the build takes: the decoded
/// console format 16 is R32G32B32_FLOAT), indices at `ibias` into t1 (2 or 4
/// bytes; 0: none, the vertices in threes), the Transform3x4 at `tbias` into
/// t2 (when `transform`), into u0 from the range's start. A vertex is decoded
/// as D3D12 reads it: UNORM n / (2^b - 1), SNORM max(n / (2^(b-1) - 1), -1), a
/// two-component format's z 0, a fourth component not read. An index past the
/// vertices reads the last vertex (a root view has no bounds). Thread 0
/// writes the geometry's dword of the header (and the first geometry's the
/// count, the last's the total); the threads step by `threads`. (Ported from
/// TrustNo1/Darner 75577da4 `hwrt/` `TRIANGLES`, GPL-3.0.)
pub(super) const TRIANGLES: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), SRV(t0), SRV(t1), SRV(t2), UAV(u0)"
cbuffer C : register(b0) {
    uint triangles; uint first; uint geometry; uint geometries;
    uint format; uint stride; uint vertices; uint vbias;
    uint index_size; uint ibias; uint transform; uint tbias;
    uint threads; uint unused0; uint unused1; uint unused2;
};
ByteAddressBuffer vb : register(t0);
ByteAddressBuffer ib : register(t1);
ByteAddressBuffer tf : register(t2);
RWByteAddressBuffer outb : register(u0);
uint byte_at(uint a) { return (vb.Load(a & ~3u) >> ((a & 3u) * 8u)) & 0xFFu; }
uint half_at(uint a) { return (vb.Load(a & ~3u) >> ((a & 2u) * 8u)) & 0xFFFFu; }
float unorm16(uint h) { return float(h) / 65535.0; }
float snorm16(uint h) { return max(float(asint(h << 16u) >> 16) / 32767.0, -1.0); }
float unorm8(uint b) { return float(b) / 255.0; }
float snorm8(uint b) { return max(float(asint(b << 24u) >> 24) / 127.0, -1.0); }
float3 vertex(uint v) {
    uint a = vbias + stride * min(v, vertices - 1u);
    if (format == 6u) return asfloat(vb.Load3(a));
    if (format == 10u) return f16tof32(uint3(half_at(a), half_at(a + 2u), half_at(a + 4u)));
    if (format == 34u) return float3(f16tof32(uint2(half_at(a), half_at(a + 2u))), 0.0);
    if (format == 13u) return float3(snorm16(half_at(a)), snorm16(half_at(a + 2u)), snorm16(half_at(a + 4u)));
    if (format == 37u) return float3(snorm16(half_at(a)), snorm16(half_at(a + 2u)), 0.0);
    if (format == 11u) return float3(unorm16(half_at(a)), unorm16(half_at(a + 2u)), unorm16(half_at(a + 4u)));
    if (format == 35u) return float3(unorm16(half_at(a)), unorm16(half_at(a + 2u)), 0.0);
    if (format == 24u) {
        uint w = vb.Load(a);
        return float3(float(w & 0x3FFu), float((w >> 10) & 0x3FFu), float((w >> 20) & 0x3FFu)) / 1023.0;
    }
    if (format == 28u) return float3(unorm8(byte_at(a)), unorm8(byte_at(a + 1u)), unorm8(byte_at(a + 2u)));
    if (format == 31u) return float3(snorm8(byte_at(a)), snorm8(byte_at(a + 1u)), snorm8(byte_at(a + 2u)));
    if (format == 49u) return float3(unorm8(byte_at(a)), unorm8(byte_at(a + 1u)), 0.0);
    if (format == 51u) return float3(snorm8(byte_at(a)), snorm8(byte_at(a + 1u)), 0.0);
    return float3(0.0, 0.0, 0.0);
}
uint index_of(uint k) {
    if (index_size == 0u) return k;
    if (index_size == 2u) {
        uint a = ibias + 2u * k;
        return (ib.Load(a & ~3u) >> ((a & 2u) * 8u)) & 0xFFFFu;
    }
    return ib.Load(ibias + 4u * k);
}
float3 placed(float3 p, float4 r0, float4 r1, float4 r2) {
    if (transform == 0u) return p;
    return float3(dot(r0.xyz, p) + r0.w, dot(r1.xyz, p) + r1.w, dot(r2.xyz, p) + r2.w);
}
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x == 0u) {
        if (geometry == 0u) outb.Store(0u, geometries);
        outb.Store(4u + 4u * geometry, first);
        if (geometry + 1u == geometries) outb.Store(8u + 4u * geometry, first + triangles);
    }
    // The transform is the dispatch's: read once, not per vertex.
    float4 r0 = float4(0.0, 0.0, 0.0, 0.0);
    float4 r1 = float4(0.0, 0.0, 0.0, 0.0);
    float4 r2 = float4(0.0, 0.0, 0.0, 0.0);
    if (transform != 0u && id.x < triangles) {
        r0 = asfloat(tf.Load4(tbias));
        r1 = asfloat(tf.Load4(tbias + 16u));
        r2 = asfloat(tf.Load4(tbias + 32u));
    }
    uint area = 4u * (geometries + 2u);
    for (uint t = id.x; t < triangles; t += threads) {
        float3 p0 = placed(vertex(index_of(3u * t)), r0, r1, r2);
        float3 p1 = placed(vertex(index_of(3u * t + 1u)), r0, r1, r2);
        float3 p2 = placed(vertex(index_of(3u * t + 2u)), r0, r1, r2);
        uint at = area + 36u * (first + t);
        outb.Store3(at, asuint(p0));
        outb.Store3(at + 12u, asuint(p1));
        outb.Store3(at + 24u, asuint(p2));
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::{NONE, Runs, copy_len, slot_copies};
    use std::collections::HashMap;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    /// Free runs are taken first fit and joined again on both sides.
    #[test]
    fn free_runs_are_taken_first_fit_and_joined_back() {
        let mut r = Runs::new(1024);
        assert_eq!(r.take(256), Some(0));
        assert_eq!(r.take(256), Some(256));
        assert_eq!(r.take(512), Some(512));
        assert_eq!(r.take(16), None, "full");
        r.give(256, 256);
        assert_eq!(r.take(512), None, "a hole of 256 only");
        r.give(0, 256);
        r.give(512, 512);
        assert_eq!(r.0.len(), 1, "one run again");
        assert_eq!(r.take(1024), Some(0));
    }

    fn triangles(vertices: u32, indices: u32, format: DXGI_FORMAT) -> D3D12_RAYTRACING_GEOMETRY_DESC {
        D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                    IndexFormat: format,
                    VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                    IndexCount: indices,
                    VertexCount: vertices,
                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: 0x1000, StrideInBytes: 12 },
                    ..Default::default()
                },
            },
        }
    }

    /// A copy is its header (the geometries' first triangles, the count, the
    /// total) and 36 bytes a triangle; a box geometry has no triangles.
    #[test]
    fn a_copy_holds_a_header_and_36_bytes_a_triangle() {
        let boxes = D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
            ..Default::default()
        };
        let g = [triangles(9, 0, DXGI_FORMAT_UNKNOWN), triangles(4, 6, DXGI_FORMAT_R16_UINT), boxes];
        assert_eq!(copy_len(&g), (4 * 5 + 36 * 5, 5));
        assert_eq!(copy_len(&[]), (8, 0));
    }

    /// A remap slot reads the copy of its bottom level, and none where the
    /// slot is empty, waits for its build (host address 0) or has no copy.
    #[test]
    fn a_table_slot_names_its_bottom_levels_copy() {
        let entries = [[0, 0], [0x10, 0xA0], [0x20, 0], [0x30, 0xB0]];
        let copies = HashMap::from([(0x10, 64), (0x20, 128)]);
        assert_eq!(slot_copies(&entries, &copies), [NONE, 64, NONE, NONE]);
    }

    /// The copies' pass compiles (FXC, as the host compiles it).
    #[test]
    fn the_copies_pass_compiles() {
        let code = crate::host::compile(super::TRIANGLES, windows::core::s!("main"), windows::core::s!("cs_5_1"));
        assert!(code.as_ref().is_ok_and(|c| !c.is_empty()), "TRIANGLES does not compile: {:?}", code.err());
    }
}
