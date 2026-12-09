//! Where a GPU upload heap lives and how fast each side reads and writes it,
//! without the game (not run by default:
//! `cargo test -p leonida-gpu --test heap_probe -- --ignored --nocapture`).
//!
//! One buffer of 174 MiB (the size of the title's graphics heap) in a heap of
//! each type: DEFAULT, GPU_UPLOAD (`ALLOW_ONLY_BUFFERS`, as the heap twin
//! makes it), UPLOAD and READBACK. For each: the process's use of the card's
//! memory (LOCAL) and of the PC's (NON_LOCAL) before the heap, after it, after
//! the CPU or the GPU touched every page and after a GPU fill; then GB/s
//! (10^9 bytes a second, median of 5) of CPU writes and reads (`memcpy` to and
//! from the mapping), of GPU reads by a compute shader (every 16 bytes of the
//! buffer loaded from a raw SRV and folded, so the loads stay), and of GPU
//! reads and writes by `CopyBufferRegion` to and from a DEFAULT buffer, on the
//! direct queue and on a copy queue. Every GPU pass is timed by timestamps.
//!
//! The last lines say whether only copies read the GPU upload heap slowly or
//! every GPU access does, and give the verdict with the thresholds of phase
//! 0(i) of the plan: GO when the GPU upload heap is in the card's memory (LOCAL
//! grew by 0.9 x 174 MiB or more, NON_LOCAL by 10 MiB or less) and shaders read
//! it and the GPU writes it at 0.8 x DEFAULT or more; below 0.5 x, or outside
//! the card's memory, every placement outside class (a) is dead. Without GPU
//! upload heaps (driver, no resizable BAR) it prints `unsupported` and passes.
//!
//! The shader is HLSL compiled here by `D3DCompile` (`cs_5_1`), as
//! `tests/replay.rs` does. It uses the system's D3D12 runtime (a test has no
//! Agility SDK exports).
#![cfg(windows)]

use std::time::Instant;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{Interface, s};

const MIB: u64 = 1 << 20;
const SIZE: u64 = 174 * MIB;
const TRIALS: usize = 5;
/// A CPU read pass longer than this is cut to a window of the buffer.
const READ_SECONDS: f64 = 1.5;
/// Thread groups of the reading shader (256 threads each).
const GROUPS: u32 = 1024;
const THREADS: u32 = GROUPS * 256;

const READ: &str = r#"
#define RS "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0)"
cbuffer Params : register(b0) { uint count; uint stride; };
ByteAddressBuffer src : register(t0);
RWByteAddressBuffer sums : register(u0);
[RootSignature(RS)]
[numthreads(256, 1, 1)]
void main(uint id : SV_DispatchThreadID) {
    uint4 acc = uint4(id, 0, 0, 0);
    for (uint i = id; i < count; i += stride) {
        acc ^= src.Load4(i * 16);
    }
    sums.Store4(id * 16, acc);
}
"#;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Default,
    GpuUpload,
    Upload,
    Readback,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Default => "DEFAULT",
            Kind::GpuUpload => "GPU_UPLOAD",
            Kind::Upload => "UPLOAD",
            Kind::Readback => "READBACK",
        }
    }
    fn heap(self) -> D3D12_HEAP_TYPE {
        match self {
            Kind::Default => D3D12_HEAP_TYPE_DEFAULT,
            Kind::GpuUpload => D3D12_HEAP_TYPE_GPU_UPLOAD,
            Kind::Upload => D3D12_HEAP_TYPE_UPLOAD,
            Kind::Readback => D3D12_HEAP_TYPE_READBACK,
        }
    }
    fn state(self) -> D3D12_RESOURCE_STATES {
        match self {
            Kind::Default | Kind::GpuUpload => D3D12_RESOURCE_STATE_COMMON,
            Kind::Upload => D3D12_RESOURCE_STATE_GENERIC_READ,
            Kind::Readback => D3D12_RESOURCE_STATE_COPY_DEST,
        }
    }
    fn mapped(self) -> bool {
        self != Kind::Default
    }
    /// The GPU may read it (a readback buffer stays in COPY_DEST).
    fn gpu_reads(self) -> bool {
        self != Kind::Readback
    }
    /// The GPU may copy into it (an upload buffer stays in GENERIC_READ).
    fn gpu_writes(self) -> bool {
        self != Kind::Upload
    }
}

#[derive(Clone, Copy, Default)]
struct Memory {
    local: u64,
    non_local: u64,
}

#[derive(Default)]
struct Result1 {
    /// LOCAL and NON_LOCAL growth after the heap, after touching, after a GPU fill.
    grew: [(i64, i64); 3],
    cpu_write: Option<f64>,
    cpu_read: Option<(f64, u64)>,
    /// Read by a compute shader.
    shader_read: Option<f64>,
    /// Read and written by copies on the direct queue.
    gpu_read: Option<f64>,
    gpu_write: Option<f64>,
    /// The same on a copy queue.
    copy_queue_read: Option<f64>,
    copy_queue_write: Option<f64>,
}

/// A queue with its list and timestamps.
struct Lane {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    stamps: ID3D12QueryHeap,
    resolved: ID3D12Resource,
    frequency: u64,
}

struct Gpu {
    device: ID3D12Device,
    adapter: IDXGIAdapter3,
    direct: Lane,
    copy: Option<Lane>,
    fence: ID3D12Fence,
    event: HANDLE,
    value: u64,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    sums: ID3D12Resource,
}

fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn gbs(bytes: u64, seconds: f64) -> f64 {
    bytes as f64 / seconds / 1e9
}

fn mib(bytes: i64) -> f64 {
    bytes as f64 / MIB as f64
}

fn compile(source: &str) -> Vec<u8> {
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the source and names live through the call; the blobs own their bytes.
    unsafe {
        let r = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        if r.is_err() {
            let e = errors.unwrap();
            let text =
                std::slice::from_raw_parts(e.GetBufferPointer().cast::<u8>(), e.GetBufferSize());
            panic!("{}", String::from_utf8_lossy(text));
        }
        let code = code.unwrap();
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
            .to_vec()
    }
}

fn committed(
    device: &ID3D12Device,
    kind: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe {
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: kind,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                None,
                &mut buffer,
            )
            .ok()?;
    }
    buffer
}

impl Lane {
    fn new(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> Option<Lane> {
        let stamp_kind = if kind == D3D12_COMMAND_LIST_TYPE_COPY {
            D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP
        } else {
            D3D12_QUERY_HEAP_TYPE_TIMESTAMP
        };
        // SAFETY: plain creation; every out pointer is a live local.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: kind,
                    ..Default::default()
                })
                .ok()?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).ok()?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &allocator, None).ok()?;
            list.Close().ok()?;
            let mut stamps: Option<ID3D12QueryHeap> = None;
            device
                .CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC {
                        Type: stamp_kind,
                        Count: 2,
                        NodeMask: 0,
                    },
                    &mut stamps,
                )
                .ok()?;
            let resolved = committed(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &buffer_desc(16),
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            let frequency = queue.GetTimestampFrequency().ok()?;
            Some(Lane {
                queue,
                allocator,
                list,
                stamps: stamps?,
                resolved,
                frequency,
            })
        }
    }
}

impl Gpu {
    /// The first hardware adapter by performance, or `None`.
    fn new() -> Option<Gpu> {
        // SAFETY: plain creation; every out pointer is a live local.
        unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let mut i = 0;
            let (adapter, device) = loop {
                let adapter: IDXGIAdapter1 = factory
                    .EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                    .ok()?;
                i += 1;
                let desc = adapter.GetDesc1().ok()?;
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let mut device: Option<ID3D12Device> = None;
                if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_ok()
                    && let Some(device) = device
                {
                    let name = String::from_utf16_lossy(&desc.Description);
                    println!(
                        "adapter: {} ({} MiB dedicated)",
                        name.trim_end_matches('\0'),
                        desc.DedicatedVideoMemory / MIB as usize
                    );
                    break (adapter, device);
                }
            };
            let adapter: IDXGIAdapter3 = adapter.cast().ok()?;
            let direct = Lane::new(&device, D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
            let stamped = device
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS3,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
                .is_ok()
                && options.CopyQueueTimestampQueriesSupported.as_bool();
            let copy = if stamped {
                Lane::new(&device, D3D12_COMMAND_LIST_TYPE_COPY)
            } else {
                None
            };
            if copy.is_none() {
                println!("no timestamps on a copy queue: copy-queue passes left out");
            }
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            let event = CreateEventW(None, false, false, None).ok()?;
            let cs = compile(READ);
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &cs).ok()?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: cs.as_ptr().cast(),
                        BytecodeLength: cs.len(),
                    },
                    ..Default::default()
                })
                .ok()?;
            let sums = committed(
                &device,
                D3D12_HEAP_TYPE_DEFAULT,
                &D3D12_RESOURCE_DESC {
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..buffer_desc(u64::from(THREADS) * 16)
                },
                D3D12_RESOURCE_STATE_COMMON,
            )?;
            Some(Gpu {
                device,
                adapter,
                direct,
                copy,
                fence,
                event,
                value: 0,
                root,
                pso,
                sums,
            })
        }
    }

    fn gpu_upload_supported(&self) -> bool {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        // SAFETY: writes `options` of the given size.
        let ok = unsafe {
            self.device
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS16,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
                .is_ok()
        };
        ok && options.GPUUploadHeapSupported.as_bool()
    }

    fn segment(&self, group: DXGI_MEMORY_SEGMENT_GROUP) -> DXGI_QUERY_VIDEO_MEMORY_INFO {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: writes `info`.
        unsafe { self.adapter.QueryVideoMemoryInfo(0, group, &mut info) }.unwrap();
        info
    }

    fn memory(&self) -> Memory {
        Memory {
            local: self.segment(DXGI_MEMORY_SEGMENT_GROUP_LOCAL).CurrentUsage,
            non_local: self
                .segment(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)
                .CurrentUsage,
        }
    }

    /// Records `work` between two timestamps on the direct queue (or the copy
    /// queue), runs it, waits and returns its GPU time in seconds.
    fn timed(&mut self, on_copy: bool, work: impl FnOnce(&Gpu, &ID3D12GraphicsCommandList)) -> f64 {
        let lane = if on_copy {
            self.copy.as_ref().unwrap()
        } else {
            &self.direct
        };
        let value = self.value + 1;
        // SAFETY: the list is closed and every queue idle (each submission is
        // waited for); `work` records only what its queue takes.
        let seconds = unsafe {
            lane.allocator.Reset().unwrap();
            lane.list.Reset(&lane.allocator, None).unwrap();
            lane.list
                .EndQuery(&lane.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
            work(self, &lane.list);
            lane.list
                .EndQuery(&lane.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            lane.list.ResolveQueryData(
                &lane.stamps,
                D3D12_QUERY_TYPE_TIMESTAMP,
                0,
                2,
                &lane.resolved,
                0,
            );
            lane.list.Close().unwrap();
            lane.queue
                .ExecuteCommandLists(&[Some(lane.list.cast().unwrap())]);
            lane.queue.Signal(&self.fence, value).unwrap();
            self.fence.SetEventOnCompletion(value, self.event).unwrap();
            WaitForSingleObject(self.event, INFINITE);
            let mut data = std::ptr::null_mut();
            lane.resolved
                .Map(0, Some(&D3D12_RANGE { Begin: 0, End: 16 }), Some(&mut data))
                .unwrap();
            let t = std::ptr::read_unaligned(data.cast::<[u64; 2]>());
            lane.resolved
                .Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            t[1].saturating_sub(t[0]).max(1) as f64 / lane.frequency as f64
        };
        self.value = value;
        seconds
    }

    /// One copy of `SIZE` bytes; both buffers are in states a copy takes
    /// (COMMON promotes; UPLOAD is GENERIC_READ, READBACK is COPY_DEST).
    fn copy(&mut self, on_copy: bool, dst: &ID3D12Resource, src: &ID3D12Resource) -> f64 {
        self.timed(on_copy, |_, list| {
            // SAFETY: both buffers are `SIZE` bytes.
            unsafe { list.CopyBufferRegion(dst, 0, src, 0, SIZE) }
        })
    }

    /// Every 16 bytes of `src` loaded by a compute shader.
    fn shader_read(&mut self, src: &ID3D12Resource) -> f64 {
        self.timed(false, |gpu, list| {
            let constants = [(SIZE / 16) as u32, THREADS];
            // SAFETY: a raw SRV and UAV of live buffers (COMMON promotes; an
            // upload buffer's GENERIC_READ takes shader reads).
            unsafe {
                list.SetComputeRootSignature(&gpu.root);
                list.SetPipelineState(&gpu.pso);
                list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
                list.SetComputeRootShaderResourceView(1, src.GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, gpu.sums.GetGPUVirtualAddress());
                list.Dispatch(GROUPS, 1, 1);
            }
        })
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: the event was made by `new` and nothing waits on it.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.event);
        }
    }
}

fn grew(after: Memory, before: Memory) -> (i64, i64) {
    (
        after.local as i64 - before.local as i64,
        after.non_local as i64 - before.non_local as i64,
    )
}

/// GB/s of `pass` over `SIZE` bytes, median of `TRIALS`.
fn rate(gpu: &mut Gpu, mut pass: impl FnMut(&mut Gpu) -> f64) -> Option<f64> {
    let times = (0..TRIALS).map(|_| pass(gpu)).collect();
    Some(gbs(SIZE, median(times)))
}

/// Makes a heap of `kind`, a buffer over all of it, and measures both.
fn probe(gpu: &mut Gpu, kind: Kind, card: &ID3D12Resource, host: &mut [u8]) -> Option<Result1> {
    let mut r = Result1::default();
    let m0 = gpu.memory();
    let mut heap: Option<ID3D12Heap> = None;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: SIZE,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: kind.heap(),
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    // SAFETY: plain creation.
    if let Err(e) = unsafe { gpu.device.CreateHeap(&desc, &mut heap) } {
        println!("{}: no heap of {} MiB: {e}", kind.name(), SIZE / MIB);
        return None;
    }
    let heap = heap?;
    let m1 = gpu.memory();
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: a buffer over the whole heap, in the state its type needs.
    unsafe {
        gpu.device
            .CreatePlacedResource(
                &heap,
                0,
                &buffer_desc(SIZE),
                kind.state(),
                None,
                &mut buffer,
            )
            .unwrap();
    }
    let buffer = buffer?;
    let mut data: *mut u8 = std::ptr::null_mut();
    if kind.mapped() {
        let mut p = std::ptr::null_mut();
        // SAFETY: a CPU-visible buffer, mapped whole for the CPU's passes.
        unsafe { buffer.Map(0, None, Some(&mut p)) }.unwrap();
        data = p.cast();
        // Touch every page from the CPU.
        // SAFETY: `data` maps `SIZE` bytes.
        unsafe { std::ptr::write_bytes(data, 0x5a, SIZE as usize) };
    } else {
        gpu.copy(false, &buffer, card);
    }
    let m2 = gpu.memory();
    if kind.gpu_writes() {
        gpu.copy(false, &buffer, card);
    }
    let m3 = gpu.memory();
    r.grew = [grew(m1, m0), grew(m2, m0), grew(m3, m0)];

    if kind.mapped() {
        let mut w = Vec::new();
        for _ in 0..TRIALS {
            let t = Instant::now();
            // SAFETY: `data` maps `SIZE` bytes, `host` holds as many; no GPU work is running.
            unsafe { std::ptr::copy_nonoverlapping(host.as_ptr(), data, SIZE as usize) };
            w.push(t.elapsed().as_secs_f64());
        }
        r.cpu_write = Some(gbs(SIZE, median(w)));
        // A first short pass says how much of the buffer a read pass can cover.
        let mut window = 4 * MIB;
        let t = Instant::now();
        // SAFETY: as above, `window` <= `SIZE`.
        unsafe { std::ptr::copy_nonoverlapping(data, host.as_mut_ptr(), window as usize) };
        let speed = window as f64 / t.elapsed().as_secs_f64();
        window = if SIZE as f64 / speed <= READ_SECONDS {
            SIZE
        } else {
            (((speed * READ_SECONDS) as u64) / MIB * MIB).clamp(4 * MIB, SIZE)
        };
        let mut rd = Vec::new();
        for _ in 0..TRIALS {
            let t = Instant::now();
            // SAFETY: as above.
            unsafe { std::ptr::copy_nonoverlapping(data, host.as_mut_ptr(), window as usize) };
            rd.push(t.elapsed().as_secs_f64());
        }
        std::hint::black_box(&host);
        r.cpu_read = Some((gbs(window, median(rd)), window));
        // Unmapped before the GPU's passes, so a live mapping cannot change them.
        // SAFETY: mapped above.
        unsafe { buffer.Unmap(0, None) };
    }
    let copy_queue = gpu.copy.is_some();
    if kind.gpu_reads() {
        r.shader_read = rate(gpu, |g| g.shader_read(&buffer));
        r.gpu_read = rate(gpu, |g| g.copy(false, card, &buffer));
        if copy_queue {
            r.copy_queue_read = rate(gpu, |g| g.copy(true, card, &buffer));
        }
    }
    if kind.gpu_writes() {
        r.gpu_write = rate(gpu, |g| g.copy(false, &buffer, card));
        if copy_queue {
            r.copy_queue_write = rate(gpu, |g| g.copy(true, &buffer, card));
        }
    }
    Some(r)
}

fn ratio(v: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(v? / b?)
}

fn show(kind: Kind, r: &Result1, base: Option<&Result1>) {
    let line = |what: &str, v: Option<f64>, b: Option<f64>| {
        let of = ratio(v, b).map_or(String::new(), |x| format!(" ({x:.2} x DEFAULT)"));
        let v = v.map_or("n/a".to_string(), |v| format!("{v:.2} GB/s"));
        println!("  {what:<28} {v}{of}");
    };
    println!("{}:", kind.name());
    for (what, (l, n)) in [
        "after CreateHeap",
        "after touching every page",
        "after a GPU fill",
    ]
    .iter()
    .zip(r.grew)
    {
        println!(
            "  {what:<28} LOCAL {:+8.1} MiB, NON_LOCAL {:+8.1} MiB",
            mib(l),
            mib(n)
        );
    }
    line("CPU write", r.cpu_write, None);
    match r.cpu_read {
        Some((v, w)) if w < SIZE => {
            println!(
                "  {:<28} {v:.3} GB/s (over the first {} MiB)",
                "CPU read",
                w / MIB
            )
        }
        Some((v, _)) => println!("  {:<28} {v:.3} GB/s", "CPU read"),
        None => println!("  {:<28} n/a", "CPU read"),
    }
    let b = |f: fn(&Result1) -> Option<f64>| base.and_then(f);
    line(
        "GPU read, compute shader",
        r.shader_read,
        b(|b| b.shader_read),
    );
    line("GPU read, copy (direct)", r.gpu_read, b(|b| b.gpu_read));
    line(
        "GPU read, copy (copy queue)",
        r.copy_queue_read,
        b(|b| b.copy_queue_read),
    );
    line("GPU write, copy (direct)", r.gpu_write, b(|b| b.gpu_write));
    line(
        "GPU write, copy (copy queue)",
        r.copy_queue_write,
        b(|b| b.copy_queue_write),
    );
}

#[test]
#[ignore = "measures the PC's adapter; run by hand with --ignored --nocapture"]
fn probe_gpu_upload_heap() {
    let Some(mut gpu) = Gpu::new() else {
        println!("no hardware D3D12 adapter: skipped");
        return;
    };
    for (name, group) in [
        ("LOCAL (card)", DXGI_MEMORY_SEGMENT_GROUP_LOCAL),
        ("NON_LOCAL (PC)", DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL),
    ] {
        let s = gpu.segment(group);
        println!(
            "budget {name}: {} MiB, in use {} MiB, reservable {} MiB",
            s.Budget / MIB,
            s.CurrentUsage / MIB,
            s.AvailableForReservation / MIB
        );
    }
    let supported = gpu.gpu_upload_supported();
    println!("D3D12_OPTIONS16.GPUUploadHeapSupported: {supported}");
    let card = committed(
        &gpu.device,
        D3D12_HEAP_TYPE_DEFAULT,
        &buffer_desc(SIZE),
        D3D12_RESOURCE_STATE_COMMON,
    )
    .expect("a DEFAULT buffer");
    let mut host = vec![0xa5u8; SIZE as usize];
    let base = probe(&mut gpu, Kind::Default, &card, &mut host).expect("a DEFAULT heap");
    show(Kind::Default, &base, None);
    for kind in [Kind::Upload, Kind::Readback] {
        if let Some(r) = probe(&mut gpu, kind, &card, &mut host) {
            show(kind, &r, Some(&base));
        }
    }
    if !supported {
        println!("verdict: unsupported (no GPU upload heap: driver or resizable BAR)");
        return;
    }
    let Some(up) = probe(&mut gpu, Kind::GpuUpload, &card, &mut host) else {
        println!("verdict: unsupported (the GPU upload heap could not be made)");
        return;
    };
    show(Kind::GpuUpload, &up, Some(&base));

    let (local, non_local) = up.grew[2];
    let in_card = local as f64 >= 0.9 * SIZE as f64 && non_local <= 10 * MIB as i64;
    let shader = ratio(up.shader_read, base.shader_read).unwrap_or(0.0);
    let direct = ratio(up.gpu_read, base.gpu_read);
    let queue = ratio(up.copy_queue_read, base.copy_queue_read);
    let slowest_copy = [direct, queue]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
    let w = ratio(up.gpu_write, base.gpu_write).unwrap_or(0.0);
    let access = if shader < 0.5 {
        "every GPU access reads it slowly (the compute shader too)"
    } else if slowest_copy < 0.5 {
        "copies only read it slowly; the compute shader reads it at card speed"
    } else {
        "every GPU access reads it at card speed"
    };
    let x = |v: Option<f64>| v.map_or("n/a".to_string(), |v| format!("{v:.2}"));
    println!(
        "GPU reads of GPU_UPLOAD: {access} | x DEFAULT: shader {shader:.2}, copy direct {}, copy queue {}",
        x(direct),
        x(queue)
    );
    // Shaders read the twin and copies write it: those two decide.
    let worst = shader.min(w);
    let cpu = up.cpu_write.unwrap_or(0.0);
    let verdict = if !in_card {
        "DEAD outside (a): the heap is not in the card's memory"
    } else if worst >= 0.8 {
        "GO"
    } else if worst >= 0.5 {
        "(a) only"
    } else {
        "DEAD outside (a): shaders read it or the GPU writes it under 0.5 x DEFAULT"
    };
    println!(
        "verdict: {verdict} | in card memory: {in_card} (LOCAL {:+.1} MiB, NON_LOCAL {:+.1} MiB; needs >= {:.1} and <= 10) \
         | shader read {shader:.2} x, copy write {w:.2} x DEFAULT (GO >= 0.8, dead < 0.5) \
         | CPU write {cpu:.2} GB/s ((a) on GPU upload needs >= 8: {})",
        mib(local),
        mib(non_local),
        0.9 * (SIZE / MIB) as f64,
        if cpu >= 8.0 { "yes" } else { "no" }
    );
}
