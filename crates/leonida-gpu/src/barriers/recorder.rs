//! A host list's command list with the barriers it still owes.
//!
//! A barrier recorded after the work it closes makes the card wait there,
//! also where nothing that follows needs the wait. [`Recorder`] lets a few
//! of them be put off until the next command: the wait is then left out
//! where the command that follows does not need it, or recorded once for
//! several commands. From another port (docs/credits.md), whose code calls
//! a flush ahead of each place that records a command. Here the command list
//! itself does it: `Recorder` is what [`HostList::list`] holds, and every
//! use of the D3D12 list goes through [`Recorder::deref`], which records what
//! is owed first ([`Recorder::settle`]). Only calls that set state
//! (`SetPipelineState` and the like: they read and write no memory) and
//! markers are passed on as they are, and [`Recorder::raw`] gives the list
//! to code that has settled it itself. A new command somewhere in the crate
//! is therefore safe without knowing of this file.
//!
//! Nothing is ever owed while the switches that put barriers off are off
//! ([`Recorder::armed`] stays false): every call then records as it did.
//!
//! What may be put off now:
//! - the wait behind ray-tracing builds and structure copies, between calls
//!   of one level that touch different memory
//!   (`LEONIDA_RT_PARALLEL_BLAS`: [`Recorder::rt_batch`]).

#![allow(non_snake_case)] // the D3D12 methods passed on keep their names

use std::ffi::c_void;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Param;

use super::{
    ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, ACCESS_RTAS_READ, ACCESS_RTAS_WRITE, ACCESS_SHADER_RESOURCE,
    ACCESS_UNORDERED_ACCESS, Global, SYNC_ALL_SHADING, SYNC_BUILD_RTAS, SYNC_CLEAR_UNORDERED_ACCESS_VIEW,
    SYNC_COMPUTE_SHADING, SYNC_COPY, SYNC_COPY_RTAS, Texture, record,
};
#[allow(unused_imports)] // named in the documentation
use crate::host::HostList;

/// Ahead of a batch of builds or structure copies: what may have written
/// what they read (shaders of every stage, clears of unordered access views,
/// copies, earlier builds and structure copies), and the reads they
/// overwrite (traversals), before; the builds, the structure copies and the
/// compute passes that copy positions after. The stages after are the same
/// whatever the batch holds, so that a batch of copies followed with no wait
/// by one of builds has the builds' inputs ordered too.
///
/// Every access is one the DirectX specification allows with a stage named
/// beside it (`D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync
/// Compatibility"): the scratch memory's unordered access with
/// COMPUTE_SHADING, the inputs' SHADER_RESOURCE with both.
pub(super) const RT_BEFORE: Global = Global {
    sync: [
        SYNC_ALL_SHADING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | SYNC_COPY | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
        SYNC_COMPUTE_SHADING | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
    ],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_READ | ACCESS_RTAS_WRITE,
    ],
};

/// Between two builds of one call that share scratch memory or a
/// destination, or of which the second reads the first (a top level behind
/// the bottom levels of its call).
pub(super) const RT_BETWEEN: Global = Global {
    sync: [
        SYNC_COMPUTE_SHADING | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
        SYNC_COMPUTE_SHADING | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
    ],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_READ | ACCESS_RTAS_WRITE,
    ],
};

/// Behind a batch: its structures, scratch memory, positions and compacted
/// sizes, before; every shader stage (the title traverses with inline ray
/// queries only, there is no `DispatchRays`), builds, structure copies,
/// copies and clears after.
pub(super) const RT_AFTER: Global = Global {
    sync: [
        SYNC_COMPUTE_SHADING | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
        SYNC_ALL_SHADING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | SYNC_COPY | SYNC_BUILD_RTAS | SYNC_COPY_RTAS,
    ],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE
            | ACCESS_UNORDERED_ACCESS
            | ACCESS_COPY_SOURCE
            | ACCESS_COPY_DEST
            | ACCESS_RTAS_READ
            | ACCESS_RTAS_WRITE,
    ],
};

/// The barriers a list owes.
#[derive(Default)]
pub(super) struct Pending {
    /// [`RT_AFTER`], behind batches of one level (true: top levels) since
    /// the last barrier.
    rt: Option<bool>,
    /// The memory those batches write, and the structures their copies
    /// read: `[from, to)`, sorted, none touching another.
    rt_ranges: Vec<(u64, u64)>,
}

impl Pending {
    /// Forgets everything owed (the list starts anew).
    fn clear(&mut self) {
        self.rt = None;
        self.rt_ranges.clear();
    }

    /// Whether a batch of level `top` over `ranges` may run beside those
    /// before it, with no wait; its ranges are then added to theirs.
    fn rt_joins(&mut self, ranges: &[(u64, u64)], top: bool) -> bool {
        if self.rt != Some(top) || ranges_meet(&self.rt_ranges, ranges) {
            return false;
        }
        merge_ranges(&mut self.rt_ranges, ranges);
        true
    }

    /// A batch of level `top` over `ranges` was recorded: the wait behind it
    /// is owed.
    fn rt_owes(&mut self, ranges: &[(u64, u64)], top: bool) {
        if self.rt.is_none() {
            self.rt_ranges.clear();
            merge_ranges(&mut self.rt_ranges, ranges);
            self.rt = Some(top);
        }
    }

    /// Gives everything owed to `emit`, a call of it for each `Barrier`
    /// call, in order.
    fn settle(&mut self, emit: &mut dyn FnMut(&[Global], &[Texture])) {
        if self.rt.take().is_some() {
            self.rt_ranges.clear();
            emit(&[RT_AFTER], &[]);
        }
    }
}

/// Whether one of `ranges` meets one of `held` (sorted, none touching
/// another).
fn ranges_meet(held: &[(u64, u64)], ranges: &[(u64, u64)]) -> bool {
    ranges.iter().any(|&(from, to)| {
        // The last of `held` that starts below `to` is the one that reaches
        // highest of those.
        let at = held.partition_point(|&(start, _)| start < to);
        from < to && at > 0 && held[at - 1].1 > from
    })
}

/// Adds `ranges` to `held`, kept sorted with touching ones made one.
fn merge_ranges(held: &mut Vec<(u64, u64)>, ranges: &[(u64, u64)]) {
    held.extend(ranges.iter().copied().filter(|&(from, to)| from < to));
    if held.len() < 2 {
        return;
    }
    held.sort_unstable();
    let mut kept = 0;
    for i in 1..held.len() {
        let (from, to) = held[i];
        if from <= held[kept].1 {
            held[kept].1 = held[kept].1.max(to);
        } else {
            kept += 1;
            held[kept] = (from, to);
        }
    }
    held.truncate(kept + 1);
}

/// The D3D12 command list of a [`HostList`], with the barriers it owes (the
/// module's notes). Used by the thread that records the list, or with the
/// list closed, when it owes nothing ([`Recorder::deref`] has recorded all of
/// it ahead of `Close`).
pub(crate) struct Recorder {
    raw: ID3D12GraphicsCommandList,
    /// The same list, for its `Barrier`: cast once when the list is made.
    list7: ID3D12GraphicsCommandList7,
    /// Whether `pending` holds anything: the only thing looked at on the way
    /// to a command while nothing is.
    armed: AtomicBool,
    pending: Mutex<Pending>,
}

/// The D3D12 list with nothing owed: what is owed is recorded first.
impl Deref for Recorder {
    type Target = ID3D12GraphicsCommandList;

    #[inline]
    fn deref(&self) -> &ID3D12GraphicsCommandList {
        self.settle();
        &self.raw
    }
}

/// A call passed on with nothing recorded ahead of it: it only sets state.
macro_rules! state {
    ($($name:ident($($arg:ident: $kind:ty),*);)*) => {
        $(
            #[inline]
            pub(crate) unsafe fn $name(&self, $($arg: $kind),*) {
                // SAFETY: the caller's.
                unsafe { self.raw.$name($($arg),*) }
            }
        )*
    };
}

impl Recorder {
    pub(crate) fn new(raw: ID3D12GraphicsCommandList, list7: ID3D12GraphicsCommandList7) -> Recorder {
        Recorder { raw, list7, armed: AtomicBool::new(false), pending: Mutex::default() }
    }

    /// The D3D12 list as it is, whatever is owed: for marks and timestamps,
    /// and for code between [`Recorder::rt_batch`] and
    /// [`Recorder::rt_batch_done`].
    #[inline]
    pub(crate) fn raw(&self) -> &ID3D12GraphicsCommandList {
        &self.raw
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets what is owed: the list is opened anew, and nothing recorded
    /// before counts.
    pub(crate) fn forget(&self) {
        if self.armed.swap(false, Ordering::Relaxed) {
            self.pending().clear();
        }
    }

    /// Records what is owed.
    #[inline]
    pub(crate) fn settle(&self) {
        if self.armed.load(Ordering::Relaxed) {
            self.settle_now();
        }
    }

    #[cold]
    fn settle_now(&self) {
        self.armed.store(false, Ordering::Relaxed);
        self.pending().settle(&mut |globals, textures| record(&self.list7, globals, textures));
    }

    /// Records one `Barrier` call of `globals` and `textures` (not both
    /// empty), behind what is owed.
    pub(super) fn barrier(&self, globals: &[Global], textures: &[Texture]) {
        self.settle();
        record(&self.list7, globals, textures);
    }

    /// Ahead of a batch of builds or structure copies of one level (`top`:
    /// top levels) that writes `ranges` (destinations, scratch memory,
    /// copies of positions; a structure copy's source too, which it reads):
    /// true where it may run beside the batches before it, with no wait;
    /// else what is owed is recorded, and the caller waits
    /// ([`Recorder::rt_before`]). [`Recorder::rt_batch_done`] follows the
    /// batch; between the two the list is used through [`Recorder::raw`].
    ///
    /// Beside means: since the wait ahead of the first of those batches
    /// ([`RT_BEFORE`]) nothing but batches of this level was recorded (any
    /// other command records what is owed on its way, [`Recorder::deref`]),
    /// and this one touches none of the memory they write. A top level reads
    /// the bottom levels, so the two levels never run beside each other.
    pub(crate) fn rt_batch(&self, ranges: &[(u64, u64)], top: bool) -> bool {
        if self.armed.load(Ordering::Relaxed) && self.pending().rt_joins(ranges, top) {
            return true;
        }
        self.settle();
        false
    }

    /// The batch announced by [`Recorder::rt_batch`] is recorded: the wait
    /// behind it is put off ([`RT_AFTER`]).
    pub(crate) fn rt_batch_done(&self, ranges: &[(u64, u64)], top: bool) {
        self.pending().rt_owes(ranges, top);
        self.armed.store(true, Ordering::Relaxed);
    }

    /// The wait ahead of builds or structure copies ([`RT_BEFORE`]).
    pub(crate) fn rt_before(&self) {
        self.barrier(&[RT_BEFORE], &[]);
    }

    /// The wait between builds of one call ([`RT_BETWEEN`]), recorded at
    /// once, beside what is owed: that is behind batches this one does not
    /// meet.
    pub(crate) fn rt_between(&self) {
        record(&self.list7, &[RT_BETWEEN], &[]);
    }

    /// The wait behind builds, recorded at once ([`RT_AFTER`]).
    pub(crate) fn rt_after(&self) {
        self.barrier(&[RT_AFTER], &[]);
    }

    state! {
        IASetPrimitiveTopology(topology: D3D_PRIMITIVE_TOPOLOGY);
        IASetIndexBuffer(view: Option<*const D3D12_INDEX_BUFFER_VIEW>);
        IASetVertexBuffers(first: u32, views: Option<&[D3D12_VERTEX_BUFFER_VIEW]>);
        RSSetViewports(viewports: &[D3D12_VIEWPORT]);
        RSSetScissorRects(rects: &[RECT]);
        OMSetBlendFactor(factor: Option<&[f32; 4]>);
        OMSetStencilRef(reference: u32);
        OMSetRenderTargets(
            count: u32,
            targets: Option<*const D3D12_CPU_DESCRIPTOR_HANDLE>,
            range: bool,
            depth: Option<*const D3D12_CPU_DESCRIPTOR_HANDLE>
        );
        SetDescriptorHeaps(heaps: &[Option<ID3D12DescriptorHeap>]);
        SetComputeRootDescriptorTable(param: u32, table: D3D12_GPU_DESCRIPTOR_HANDLE);
        SetGraphicsRootDescriptorTable(param: u32, table: D3D12_GPU_DESCRIPTOR_HANDLE);
        SetComputeRoot32BitConstant(param: u32, value: u32, at: u32);
        SetComputeRoot32BitConstants(param: u32, count: u32, values: *const c_void, at: u32);
        SetGraphicsRoot32BitConstants(param: u32, count: u32, values: *const c_void, at: u32);
        SetComputeRootConstantBufferView(param: u32, address: u64);
        SetGraphicsRootConstantBufferView(param: u32, address: u64);
        SetComputeRootShaderResourceView(param: u32, address: u64);
        SetGraphicsRootShaderResourceView(param: u32, address: u64);
        SetComputeRootUnorderedAccessView(param: u32, address: u64);
        SetGraphicsRootUnorderedAccessView(param: u32, address: u64);
        SetMarker(metadata: u32, data: Option<*const c_void>, size: u32);
        BeginEvent(metadata: u32, data: Option<*const c_void>, size: u32);
        EndEvent();
    }

    #[inline]
    pub(crate) unsafe fn SetPipelineState(&self, pipeline: impl Param<ID3D12PipelineState>) {
        // SAFETY: the caller's.
        unsafe { self.raw.SetPipelineState(pipeline) }
    }

    #[inline]
    pub(crate) unsafe fn SetComputeRootSignature(&self, root: impl Param<ID3D12RootSignature>) {
        // SAFETY: the caller's.
        unsafe { self.raw.SetComputeRootSignature(root) }
    }

    #[inline]
    pub(crate) unsafe fn SetGraphicsRootSignature(&self, root: impl Param<ID3D12RootSignature>) {
        // SAFETY: the caller's.
        unsafe { self.raw.SetGraphicsRootSignature(root) }
    }

    /// Only on a device that supports depth bounds.
    #[inline]
    pub(crate) unsafe fn OMSetDepthBounds(&self, min: f32, max: f32) {
        // SAFETY: the caller's.
        unsafe { self.list7.OMSetDepthBounds(min, max) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `Barrier` calls `pending` gives when it is settled.
    fn settled(pending: &mut Pending) -> Vec<(Vec<Global>, usize)> {
        let mut calls = Vec::new();
        pending.settle(&mut |globals, textures| calls.push((globals.to_vec(), textures.len())));
        calls
    }

    #[test]
    fn ranges_meet_only_where_they_share_a_byte() {
        let held = [(0x100, 0x200), (0x400, 0x500), (0x900, 0xa00)];
        for (range, meets) in [
            ((0x0, 0x100), false),
            ((0x200, 0x400), false),
            ((0x500, 0x900), false),
            ((0xa00, 0xb00), false),
            ((0x300, 0x300), false),
            ((0x450, 0x450), false),
            ((0x0, 0x101), true),
            ((0x1ff, 0x300), true),
            ((0x420, 0x430), true),
            ((0x4ff, 0x901), true),
            ((0x0, 0x1000), true),
        ] {
            assert_eq!(ranges_meet(&held, &[range]), meets, "{range:#x?}");
            assert_eq!(ranges_meet(&held, &[(0x300, 0x310), range]), meets, "{range:#x?} second");
        }
        assert!(!ranges_meet(&[], &[(0, u64::MAX)]));
        assert!(!ranges_meet(&held, &[]));
    }

    /// The sorted search answers as a look at every pair does, over ranges
    /// added batch by batch.
    #[test]
    fn merged_ranges_answer_as_every_range_kept() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        for _ in 0..200 {
            let mut held = Vec::new();
            let mut all: Vec<(u64, u64)> = Vec::new();
            for _ in 0..12 {
                let batch: Vec<(u64, u64)> = (0..next(4))
                    .map(|_| {
                        let from = next(400);
                        (from, from + next(20))
                    })
                    .collect();
                let meets = batch
                    .iter()
                    .any(|&(a, b)| all.iter().any(|&(c, d)| a < b && c < d && a < d && c < b));
                assert_eq!(ranges_meet(&held, &batch), meets, "{held:?} {batch:?}");
                merge_ranges(&mut held, &batch);
                all.extend(&batch);
                assert!(held.windows(2).all(|w| w[0].1 < w[1].0), "{held:?}");
            }
        }
    }

    #[test]
    fn batches_of_one_level_on_other_memory_share_one_wait() {
        let mut p = Pending::default();
        assert!(!p.rt_joins(&[(0, 10)], false), "the first batch waits");
        p.rt_owes(&[(0, 10), (100, 110)], false);
        assert!(p.rt_joins(&[(10, 20), (110, 120)], false));
        p.rt_owes(&[(10, 20), (110, 120)], false);
        // (the second's ranges count for the third)
        assert!(!p.rt_joins(&[(15, 16)], false));
        assert!(p.rt_joins(&[(20, 30)], false));
        p.rt_owes(&[(20, 30)], false);
        assert_eq!(settled(&mut p), [(vec![RT_AFTER], 0)], "one wait behind the three");
        assert!(settled(&mut p).is_empty(), "owed once");
        assert!(!p.rt_joins(&[(1000, 1010)], false), "after the wait a batch is a first one");
    }

    #[test]
    fn a_top_level_never_runs_beside_bottom_levels() {
        for first in [false, true] {
            let mut p = Pending::default();
            p.rt_owes(&[(0, 10)], first);
            assert!(!p.rt_joins(&[(20, 30)], !first));
            assert!(p.rt_joins(&[(20, 30)], first));
        }
    }

    #[test]
    fn a_list_started_anew_owes_nothing() {
        let mut p = Pending::default();
        p.rt_owes(&[(0, 10)], false);
        p.clear();
        assert!(settled(&mut p).is_empty());
        assert!(!p.rt_joins(&[(20, 30)], false));
    }

    /// The waits of the builds name accesses D3D12 takes in a global
    /// barrier, each with a stage the specification allows it with
    /// (`D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync
    /// Compatibility").
    #[test]
    fn the_waits_of_the_builds_are_barriers_d3d12_takes() {
        for g in [RT_BEFORE, RT_BETWEEN, RT_AFTER] {
            assert!(g.global_takes());
            for side in [0, 1] {
                assert!(super::super::pair_allowed(g.sync[side], g.access[side]), "{g:?} side {side}");
            }
        }
        // What follows a batch waits for all a batch does, and the batch
        // waits for all that can follow one.
        assert_eq!(RT_AFTER.sync[0], RT_BEFORE.sync[1]);
        assert_eq!(RT_AFTER.sync[1], RT_BEFORE.sync[0]);
        assert_eq!(RT_BETWEEN.sync, [RT_BEFORE.sync[1]; 2]);
    }
}

/// Builds run beside each other on a device (ignored: a device test): bottom levels whose
/// vertices a dispatch ahead of them on the list writes, structure copies of them, a top level
/// over the copies, and rays that must meet every triangle.
#[cfg(test)]
mod device_tests {
    use super::super::device_copy_source_tests::{buffer, compute_pipeline, devices, run, shader};
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN};
    use windows::core::Interface;

    /// Bottom levels a run, and the triangles of each: a grid of 64 x 64.
    const LEVELS: u32 = 48;
    const TRIANGLES: u32 = 4096;
    const BYTES: u64 = TRIANGLES as u64 * 36;

    /// Writes the triangles of level `slot`, one a cell of the grid, at a depth that changes from
    /// cell to cell, after work that keeps the dispatch long enough to be overtaken.
    const VERTICES: &str = "RWByteAddressBuffer to : register(u0);\n\
        cbuffer Level : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {\n\
            float spin = id.x + slot * 7;\n\
            for (uint i = 0; i < 256; i++) { spin = frac(spin * 1.61803 + 0.1); }\n\
            float3 a = float3(id.x % 64, id.x / 64, slot + spin * 0.25);\n\
            uint at = slot * 4096 * 36 + id.x * 36;\n\
            to.Store3(at, asuint(a)); to.Store3(at + 12, asuint(a + float3(1, 0, 0)));\n\
            to.Store3(at + 24, asuint(a + float3(0, 1, 0)));\n\
        }\n";

    /// A ray through each triangle of level `slot`: which triangle of which instance it met and
    /// how far.
    const RAYS: &str = "RaytracingAccelerationStructure scene : register(t0);\n\
        RWByteAddressBuffer met : register(u0);\n\
        cbuffer Level : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {\n\
            RayDesc ray;\n\
            ray.Origin = float3(id.x % 64 + 0.25, id.x / 64 + 0.25, slot - 0.25);\n\
            ray.Direction = float3(0, 0, 1); ray.TMin = 0; ray.TMax = 0.9;\n\
            RayQuery<RAY_FLAG_FORCE_OPAQUE> q;\n\
            q.TraceRayInline(scene, 0, 0xff, ray);\n\
            q.Proceed();\n\
            uint2 hit = uint2(0xffffffff, 0);\n\
            if (q.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {\n\
                hit = uint2(q.CommittedInstanceID() << 16 | q.CommittedPrimitiveIndex(), asuint(q.CommittedRayT()));\n\
            }\n\
            met.Store2((slot * 4096 + id.x) * 8, hit);\n\
        }\n";

    /// [`RAYS`] compiled by the Windows SDK's `dxc.exe` (or the one `DXC` names): ray queries
    /// need shader model 6.5, which the system's compiler does not know.
    fn rays() -> Option<Vec<u8>> {
        let dxc = std::env::var_os("DXC").map(std::path::PathBuf::from).or_else(|| {
            let kits = std::path::Path::new(&std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            let mut found: Vec<_> = std::fs::read_dir(kits)
                .ok()?
                .filter_map(|e| Some(e.ok()?.path().join("x64/dxc.exe")))
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            found.pop()
        })?;
        let name = |end: &str| std::env::temp_dir().join(format!("leonida-rays-{}.{end}", std::process::id()));
        let (source, code) = (name("hlsl"), name("dxil"));
        std::fs::write(&source, RAYS).expect("the shader is written");
        let out = std::process::Command::new(dxc).args(["-T", "cs_6_5", "-Fo"]).arg(&code).arg(&source).output().ok()?;
        let compiled = std::fs::read(&code).ok();
        _ = std::fs::remove_file(&source);
        _ = std::fs::remove_file(&code);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        compiled
    }

    fn structure_memory(device: &ID3D12Device, size: u64) -> ID3D12Resource {
        buffer(device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)
    }

    /// The first `n` pairs of dwords of `from`.
    fn read(device: &ID3D12Device, from: &ID3D12Resource, n: u64) -> Vec<[u32; 2]> {
        let back = buffer(device, D3D12_HEAP_TYPE_READBACK, n * 8, D3D12_RESOURCE_STATE_COPY_DEST);
        run(device, 1, |_, list, list7| {
            record(list7, &[super::super::FULL], &[]);
            // SAFETY: an open list, live buffers of that many bytes at least.
            unsafe { list.CopyBufferRegion(&back, 0, from, 0, n * 8) };
        });
        // SAFETY: the run was waited for; the pairs are mapped.
        unsafe {
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).expect("the read back maps");
            let pairs = std::slice::from_raw_parts(data.cast::<[u32; 2]>(), n as usize).to_vec();
            back.Unmap(0, None);
            pairs
        }
    }

    /// The waits around the calls of [`traced`].
    #[derive(Clone, Copy, PartialEq)]
    enum Waits {
        /// Around each call, as [`crate::rt`] records them with the switch off.
        Each,
        /// Through [`Recorder::rt_batch`].
        Beside,
        /// None at all (the witness).
        Never,
    }

    /// What the rays met, and how many calls waited: [`LEVELS`] bottom levels, each built by a
    /// call of its own behind the dispatches that write their vertices and copied by another, and
    /// a top level over the copies.
    fn traced(device: &ID3D12Device, root: &ID3D12RootSignature, rays: &[u8], waits: Waits) -> (Vec<[u32; 2]>, u32) {
        let device5: ID3D12Device5 = device.cast().expect("a device with ray tracing");
        let write = compute_pipeline(device, root, &shader(VERTICES, windows::core::s!("cs_5_1")));
        let trace = compute_pipeline(device, root, rays);
        let levels = u64::from(LEVELS);
        let common = |size| buffer(device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_COMMON);
        // SAFETY: a live buffer, at each use.
        let at = |b: &ID3D12Resource| unsafe { b.GetGPUVirtualAddress() };
        let vertices = common(BYTES * levels);
        let geometry: Vec<D3D12_RAYTRACING_GEOMETRY_DESC> = (0..levels)
            .map(|level| D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        IndexFormat: DXGI_FORMAT_UNKNOWN,
                        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                        VertexCount: TRIANGLES * 3,
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            StartAddress: at(&vertices) + level * BYTES,
                            StrideInBytes: 12,
                        },
                        ..Default::default()
                    },
                },
            })
            .collect();
        let bottom = |level: usize| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
            NumDescs: 1,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry[level] },
        };
        let instances = buffer(device, D3D12_HEAP_TYPE_UPLOAD, 64 * levels, D3D12_RESOURCE_STATE_GENERIC_READ);
        let over = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
            NumDescs: LEVELS,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: at(&instances) },
        };
        let sizes = |inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS| {
            let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            // SAFETY: inputs whose descriptions live through the call.
            unsafe { device5.GetRaytracingAccelerationStructurePrebuildInfo(inputs, &mut info) };
            let room = |n: u64| n.max(1).next_multiple_of(1 << 16);
            (room(info.ResultDataMaxSizeInBytes), room(info.ScratchDataSizeInBytes))
        };
        let (size, work_size) = sizes(&bottom(0));
        let (top_size, top_work_size) = sizes(&over);
        let built = structure_memory(device, size * levels);
        let copies = structure_memory(device, size * levels);
        let top = structure_memory(device, top_size);
        let (work, top_work) = (common(work_size * levels), common(top_work_size));
        // SAFETY: an upload buffer of `levels` instances, mapped for this write alone.
        unsafe {
            let mut data = std::ptr::null_mut();
            instances.Map(0, None, Some(&mut data)).expect("the instances map");
            for level in 0..LEVELS {
                let mut instance = D3D12_RAYTRACING_INSTANCE_DESC {
                    _bitfield1: level | 0xff << 24,
                    _bitfield2: 0,
                    AccelerationStructure: at(&copies) + u64::from(level) * size,
                    ..Default::default()
                };
                (instance.Transform[0], instance.Transform[5], instance.Transform[10]) = (1.0, 1.0, 1.0);
                data.cast::<D3D12_RAYTRACING_INSTANCE_DESC>().add(level as usize).write(instance);
            }
            instances.Unmap(0, None);
        }
        let met = common(levels * u64::from(TRIANGLES) * 8);
        let mut waited = 0;
        run(device, 1, |_, list, list7| {
            let recorder = Recorder::new(list.clone(), list7.clone());
            let list4: ID3D12GraphicsCommandList4 = recorder.raw().cast().expect("a list with ray tracing");
            let uav = || {
                let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
                // SAFETY: an open list.
                unsafe { recorder.ResourceBarrier(&[barrier]) };
            };
            let mut call = |memory: &[(u64, u64)], top: bool, record: &dyn Fn()| match waits {
                Waits::Never => record(),
                Waits::Beside => {
                    if !recorder.rt_batch(memory, top) {
                        recorder.rt_before();
                        waited += 1;
                    }
                    record();
                    recorder.rt_batch_done(memory, top);
                }
                Waits::Each => {
                    uav();
                    record();
                    uav();
                    waited += 1;
                }
            };
            let span = |from: u64, len: u64| (from, from + len);
            // SAFETY: an open list; live objects, held through the run.
            unsafe {
                recorder.SetComputeRootSignature(root);
                recorder.SetPipelineState(&write);
                recorder.SetComputeRootUnorderedAccessView(1, at(&vertices));
                for level in 0..LEVELS {
                    recorder.SetComputeRoot32BitConstant(0, level, 0);
                    recorder.Dispatch(TRIANGLES / 64, 1, 1);
                }
                let build = |to: u64, from: u64, inputs| {
                    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: to,
                        Inputs: inputs,
                        SourceAccelerationStructureData: 0,
                        ScratchAccelerationStructureData: from,
                    };
                    list4.BuildRaytracingAccelerationStructure(&desc, None);
                };
                for level in 0..levels {
                    let (to, work) = (at(&built) + level * size, at(&work) + level * work_size);
                    call(&[span(to, size), span(work, work_size)], false, &|| build(to, work, bottom(level as usize)));
                }
                for level in 0..levels {
                    let (to, from) = (at(&copies) + level * size, at(&built) + level * size);
                    call(&[span(from, size), span(to, size)], false, &|| {
                        list4.CopyRaytracingAccelerationStructure(
                            to,
                            from,
                            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE,
                        );
                    });
                }
                let memory = [span(at(&top), top_size), span(at(&top_work), top_work_size)];
                call(&memory, true, &|| build(at(&top), at(&top_work), over));
                // (through the recorder: the wait behind the top level is recorded ahead of the rays)
                recorder.SetPipelineState(&trace);
                recorder.SetComputeRootUnorderedAccessView(1, at(&met));
                recorder.SetComputeRootShaderResourceView(2, at(&top));
                for level in 0..LEVELS {
                    recorder.SetComputeRoot32BitConstant(0, level, 0);
                    recorder.Dispatch(TRIANGLES / 64, 1, 1);
                }
            }
        });
        (read(device, &met, levels * u64::from(TRIANGLES)), waited)
    }

    /// On the default adapter and WARP, where they have inline ray queries: with one wait for all
    /// the builds, one for the copies that read them and one for the top level, every ray meets
    /// the triangle it meets with a wait around each call, as far away. The witness, no wait at
    /// all: what the rays miss or meet elsewhere is said, and judged on an NVIDIA card, which is
    /// known to run ahead.
    #[test]
    #[ignore = "requires D3D12 ray tracing and dxc.exe (device test)"]
    fn rays_meet_the_triangles_of_builds_run_beside_each_other() {
        let rays = rays().expect("dxc.exe of a Windows SDK, or the DXC variable");
        let mut judged = 0;
        for (name, nvidia, device, root) in devices() {
            let tier = crate::host::raytracing_tier(&device).unwrap_or(0);
            if tier < D3D12_RAYTRACING_TIER_1_1.0 {
                eprintln!("{name}: no inline ray queries");
                continue;
            }
            // (Not counted: in WARP's first run of the shaders a few rays, other ones each time,
            // miss their triangle whatever the waits, FULL around every call among them.)
            _ = traced(&device, &root, &rays, Waits::Each);
            let (each, waits) = traced(&device, &root, &rays, Waits::Each);
            let (beside, fewer) = traced(&device, &root, &rays, Waits::Beside);
            let (never, _) = traced(&device, &root, &rays, Waits::Never);
            let own = each.iter().enumerate().filter(|(i, hit)| {
                let (level, triangle) = (*i as u32 / TRIANGLES, *i as u32 % TRIANGLES);
                hit[0] == level << 16 | triangle
            });
            let (own, all) = (own.count(), each.len());
            let unlike = |other: &[[u32; 2]]| each.iter().zip(other).filter(|(a, b)| a != b).count();
            let (wrong, early) = (unlike(&beside), unlike(&never));
            eprintln!(
                "{name}: {own} of {all} rays meet their triangle; unlike beside each other {wrong}, with no wait \
                 {early}; calls that waited {waits} and {fewer}"
            );
            assert_eq!(own, all, "{name}: a wait around each call");
            assert_eq!(wrong, 0, "{name}: builds beside each other");
            assert_eq!((waits, fewer), (2 * LEVELS + 1, 3));
            assert!(early > 0 || !nvidia, "{name}: the witness shows no hole");
            judged += 1;
        }
        assert!(judged > 0, "no device with ray tracing");
    }
}
