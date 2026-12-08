//! CPU write and read rates of a 16 MiB buffer in a GPU upload heap next to
//! the same buffer in an upload heap, without the game (not run by default:
//! `cargo test -p leonida-gpu --test upload_heap_bench -- --ignored --nocapture`).
//!
//! The UPLOAD heap gets a committed buffer of 16 MiB, mapped whole; the
//! GPU_UPLOAD heap gets its own heap of the same size with a placed buffer over
//! it, as `tests/heap_probe.rs` does, so the bytes measured are the bytes the
//! game would map. On a discrete card a third buffer is made in a
//! `D3D12_HEAP_TYPE_CUSTOM` heap with `D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE` and
//! `D3D12_MEMORY_POOL_L1` (write-combined card memory; on a UMA adapter L1 and
//! L0 are one pool, so the line says the heap is impossible and it is skipped).
//! Per try a sequential `memcpy` of 16 MiB goes from the process's memory into
//! the mapping; then 1 MiB comes back out of the mapping into the process. The
//! read stays out of the CPU cache by taking its 1 MiB window from a different
//! offset on every try (3/4 MiB steps, so 20 tries read 20 distinct windows and
//! none repeats the same bytes). Both rates are the median of 20 tries, in GB/s
//! (10^9 bytes a second, as `tests/heap_probe.rs` counts them) and in
//! milliseconds.
//!
//! A second write pass, reported on a `stream` line below each heap's `memcpy`
//! line, writes the same 16 MiB with non-temporal stores aligned on cache lines
//! (AVX2 `_mm256_stream_si256` when the CPU has AVX2, otherwise SSE2
//! `_mm_stream_si128`, then `_mm_sfence`). It skips the read-for-ownership of a
//! normal store and leaves nothing of the destination in the cache. The source
//! is the same in-process 16 MiB and stays warm from the `memcpy` tries, so this
//! line measures the store side alone. Median of 20 tries too. The pass needs a
//! 64-byte aligned destination: when `Map` hands back a pointer that is not, it
//! prints `stream skipped: Map returned an unaligned pointer` and skips the pass
//! instead of faulting.
//!
//! A multi-thread variant runs only on the GPU upload buffer: 1, 2, 4 and 8
//! threads each `memcpy` their own distinct, contiguous slice of the same 16 MiB
//! mapping, and a line per thread count shows the total rate (16 MiB over the
//! wall time of the whole pass, median of 20). One thread spinning up more total
//! bandwidth than one core means the ceiling is per core (write-combining is
//! per-buffer bookkeeping), and the way around it is to write with several
//! threads rather than one.
//!
//! For each buffer the test prints the heap's real `CPUPageProperty` and
//! `MemoryPoolPreference` (the device's `GetCustomHeapProperties` for the type,
//! then the resource's own `GetHeapProperties`), and it prints
//! `QueryVideoMemoryInfo` for the local and non-local segments (budget and use)
//! before any buffer is made and after each one, so a line shows whether a heap
//! drew on card VRAM or on the PC's memory.
//!
//! The test runs in an optimized build as
//! `cargo test --release -p leonida-gpu --test upload_heap_bench -- --ignored --nocapture`.
//!
//! The device is made on the first hardware adapter DXGI lists for high
//! performance, and the test prints its name and vendor id so a number says
//! which card answered. Without GPU upload heaps (driver or no resizable BAR)
//! it prints `GPUUploadHeapSupported: false` and returns.
//!
//! No game files, no shaders: only the host's D3D12 runtime.
#![cfg(windows)]

use std::time::Instant;

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::*;

const MIB: u64 = 1 << 20;
/// The buffer each heap holds, and the CPU write pass over it.
const WRITE_SIZE: u64 = 16 * MIB;
/// The CPU read pass out of each mapping.
const READ_SIZE: u64 = MIB;
/// How far the read window moves per try, so no try reads cached bytes.
const READ_STRIDE: u64 = 3 * MIB / 4;
const TRIALS: usize = 20;
/// Thread counts of the GPU upload write pass.
const THREAD_COUNTS: [usize; 4] = [1, 2, 4, 8];

struct Card {
    device: ID3D12Device,
}

/// One heap's measured rates.
struct Row {
    write_gbs: f64,
    write_ms: f64,
    stream_gbs: Option<f64>,
    stream_ms: Option<f64>,
    read_gbs: f64,
    read_ms: f64,
}

/// One heap to build and measure: its line label, the heap properties asked
/// for, whether it is a placed buffer over its own heap, and its resource
/// state.
struct Spec {
    label: &'static str,
    properties: D3D12_HEAP_PROPERTIES,
    placed: bool,
    state: D3D12_RESOURCE_STATES,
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

fn heap_type_name(t: D3D12_HEAP_TYPE) -> &'static str {
    if t == D3D12_HEAP_TYPE_DEFAULT {
        "DEFAULT"
    } else if t == D3D12_HEAP_TYPE_UPLOAD {
        "UPLOAD"
    } else if t == D3D12_HEAP_TYPE_READBACK {
        "READBACK"
    } else if t == D3D12_HEAP_TYPE_CUSTOM {
        "CUSTOM"
    } else if t == D3D12_HEAP_TYPE_GPU_UPLOAD {
        "GPU_UPLOAD"
    } else {
        "UNKNOWN"
    }
}

fn cpu_page_name(p: D3D12_CPU_PAGE_PROPERTY) -> &'static str {
    if p == D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE {
        "NOT_AVAILABLE"
    } else if p == D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE {
        "WRITE_COMBINE"
    } else if p == D3D12_CPU_PAGE_PROPERTY_WRITE_BACK {
        "WRITE_BACK"
    } else {
        "UNKNOWN"
    }
}

fn memory_pool_name(p: D3D12_MEMORY_POOL) -> &'static str {
    if p == D3D12_MEMORY_POOL_L0 {
        "L0"
    } else if p == D3D12_MEMORY_POOL_L1 {
        "L1"
    } else {
        "UNKNOWN"
    }
}

/// A `QueryVideoMemoryInfo` reading of the two segment groups this bench
/// compares: the card's own memory (`LOCAL`) and the PC's (`NON_LOCAL`).
struct MemoryInfo {
    local_budget: u64,
    local_usage: u64,
    non_local_budget: u64,
    non_local_usage: u64,
}

/// The device adapter's local and non-local video-memory budget and use, or
/// `None` after printing which query failed.
fn memory_info(device: &ID3D12Device) -> Option<MemoryInfo> {
    let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: plain queries on the adapter that owns `device`; both out
    // pointers are live locals.
    unsafe {
        let factory: IDXGIFactory4 = match CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) {
            Ok(factory) => factory,
            Err(e) => {
                println!("memory: CreateDXGIFactory2 failed: {e}");
                return None;
            }
        };
        let adapter: IDXGIAdapter3 = match factory.EnumAdapterByLuid(device.GetAdapterLuid()) {
            Ok(adapter) => adapter,
            Err(e) => {
                println!("memory: EnumAdapterByLuid failed: {e}");
                return None;
            }
        };
        if let Err(e) = adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
        {
            println!("memory: QueryVideoMemoryInfo(LOCAL) failed: {e}");
            return None;
        }
        if let Err(e) =
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local)
        {
            println!("memory: QueryVideoMemoryInfo(NON_LOCAL) failed: {e}");
            return None;
        }
    }
    Some(MemoryInfo {
        local_budget: local.Budget,
        local_usage: local.CurrentUsage,
        non_local_budget: non_local.Budget,
        non_local_usage: non_local.CurrentUsage,
    })
}

fn print_memory(tag: &str, m: &MemoryInfo) {
    println!(
        "memory {tag}: LOCAL {}/{} MiB used/budget, NON_LOCAL {}/{} MiB used/budget",
        m.local_usage / MIB,
        m.local_budget / MIB,
        m.non_local_usage / MIB,
        m.non_local_budget / MIB,
    );
}

/// The real heap properties the device gave `buffer`, so the line shows the
/// `CPUPageProperty` and `MemoryPoolPreference` that were actually allocated,
/// not the ones asked for.
fn print_resource_heap(label: &str, buffer: &ID3D12Resource) {
    let mut heap = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: plain query on a live resource; the out pointer is a live local.
    match unsafe { buffer.GetHeapProperties(Some(&mut heap), None) } {
        Ok(()) => println!(
            "{label}: resource heap CPUPage={} MemoryPool={}",
            cpu_page_name(heap.CPUPageProperty),
            memory_pool_name(heap.MemoryPoolPreference),
        ),
        Err(e) => println!("{label}: GetHeapProperties failed: {e}"),
    }
}

/// Writes every byte of `host` into `data` with AVX2 non-temporal stores, 32
/// bytes at a time. The caller drains them with an `sfence`.
///
/// # Safety
/// `data` must map at least `host.len()` bytes, be 32-byte aligned, and have no
/// GPU work running over it. The CPU must support AVX2 (the caller checks).
#[target_feature(enable = "avx2")]
unsafe fn stream_avx2(data: *mut u8, host: &[u8]) {
    use std::arch::x86_64::{__m256i, _mm256_loadu_si256, _mm256_stream_si256};
    let mut off = 0;
    // SAFETY: the caller guarantees `data` covers `host.len()` bytes and is
    // 32-byte aligned; `off + 32 <= host.len()` keeps the load in bounds.
    unsafe {
        while off + 32 <= host.len() {
            let v: __m256i = _mm256_loadu_si256(host.as_ptr().add(off).cast());
            _mm256_stream_si256(data.add(off).cast(), v);
            off += 32;
        }
        // SAFETY: `data` also covers these tail bytes; `off` is a multiple of
        // 32 so `data + off` stays 16-byte aligned for the SSE2 stores, which
        // then copy the last 1..=15 bytes as plain stores.
        if off < host.len() {
            stream_tail(data.add(off), host.as_ptr().add(off), host.len() - off);
        }
    }
}

/// Writes `len` bytes of `src` into `dst` with SSE2 non-temporal stores, one
/// 16-byte store per step and a plain store for any trailing bytes.
///
/// # Safety
/// `dst` must map `len` bytes, be 16-byte aligned, and have no GPU work running.
unsafe fn stream_tail(dst: *mut u8, src: *const u8, len: usize) {
    use std::arch::x86_64::{_mm_loadu_si128, _mm_stream_si128};
    let mut off = 0;
    // SAFETY: `dst` covers `len` bytes and is 16-byte aligned; bounds checked.
    unsafe {
        while off + 16 <= len {
            let v = _mm_loadu_si128(src.add(off).cast());
            _mm_stream_si128(dst.add(off).cast(), v);
            off += 16;
        }
        std::ptr::copy_nonoverlapping(src.add(off), dst.add(off), len - off);
    }
}

/// Writes `host` into `data` with non-temporal stores: AVX2 when the CPU has
/// it, SSE2 otherwise, then an `sfence` on either path so the writes have
/// drained before the caller's clock stops.
///
/// # Safety
/// `data` must map at least `host.len()` bytes, be 64-byte aligned, and have no
/// GPU work running over it.
unsafe fn stream_write(data: *mut u8, host: &[u8]) {
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 was just detected on this CPU; the other bounds hold.
        unsafe { stream_avx2(data, host) };
    } else {
        // SAFETY: SSE2 is baseline on x86_64; the other bounds hold.
        unsafe { stream_tail(data, host.as_ptr(), host.len()) };
    }
    // SAFETY: baseline on x86_64; drains the non-temporal stores of either path.
    unsafe { std::arch::x86_64::_mm_sfence() };
}

/// The first hardware adapter by performance, or `None`.
fn open_card() -> Option<Card> {
    // SAFETY: plain creation; every out pointer is a live local.
    unsafe {
        let factory: IDXGIFactory6 = match CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) {
            Ok(factory) => factory,
            Err(e) => {
                println!("CreateDXGIFactory2 failed: {e}");
                return None;
            }
        };
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                i,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            ) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            match D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                Ok(()) => {}
                Err(e) => {
                    println!("D3D12CreateDevice on adapter {i} failed: {e}");
                    continue;
                }
            }
            if let Some(device) = device {
                let name = String::from_utf16_lossy(&desc.Description);
                println!(
                    "adapter: {} (vendor {:#06x}, {} MiB dedicated)",
                    name.trim_end_matches('\0'),
                    desc.VendorId,
                    desc.DedicatedVideoMemory / MIB as usize
                );
                return Some(Card { device });
            }
        }
        None
    }
}

/// A buffer of `WRITE_SIZE` bytes with `properties`, in `state`. When `placed`,
/// it sits at offset 0 of its own buffers-only heap (what `tests/heap_probe.rs`
/// does for GPU_UPLOAD); otherwise it is a committed buffer.
fn make_buffer(
    device: &ID3D12Device,
    label: &str,
    properties: &D3D12_HEAP_PROPERTIES,
    placed: bool,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer over `WRITE_SIZE` bytes.
    unsafe {
        let result = if placed {
            let mut heap_obj: Option<ID3D12Heap> = None;
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: WRITE_SIZE,
                Properties: *properties,
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            };
            if let Err(e) = device.CreateHeap(&desc, &mut heap_obj) {
                println!("{label}: CreateHeap failed: {e}");
                return None;
            }
            let heap_obj = match heap_obj {
                Some(heap_obj) => heap_obj,
                None => {
                    println!("{label}: CreateHeap returned no heap");
                    return None;
                }
            };
            device.CreatePlacedResource(
                &heap_obj,
                0,
                &buffer_desc(WRITE_SIZE),
                state,
                None,
                &mut buffer,
            )
        } else {
            device.CreateCommittedResource(
                properties,
                D3D12_HEAP_FLAG_NONE,
                &buffer_desc(WRITE_SIZE),
                state,
                None,
                &mut buffer,
            )
        };
        if let Err(e) = result {
            println!("{label}: buffer creation failed: {e}");
            return None;
        }
    }
    buffer
}

/// Maps `buffer`, writes `WRITE_SIZE` and reads `READ_SIZE` from the CPU, and
/// returns both medians.
fn run_bench(
    label: &str,
    buffer: &ID3D12Resource,
    host: &mut [u8],
    read_host: &mut [u8],
) -> Option<Row> {
    let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a CPU-visible buffer, mapped whole for the CPU's passes.
    if let Err(e) = unsafe { buffer.Map(0, None, Some(&mut p)) } {
        println!("{label}: Map failed: {e}");
        return None;
    }
    let data = p.cast::<u8>();

    // An untimed pass first, so the mapping's first touch (page tables,
    // write-combined setup) is not one of the 20 tries.
    // SAFETY: `data` maps `WRITE_SIZE` bytes and `host` holds as many; no GPU
    // work is running on the buffer.
    unsafe { std::ptr::copy_nonoverlapping(host.as_ptr(), data, WRITE_SIZE as usize) };

    let mut writes = Vec::with_capacity(TRIALS);
    for _ in 0..TRIALS {
        let t = Instant::now();
        // SAFETY: as above.
        unsafe { std::ptr::copy_nonoverlapping(host.as_ptr(), data, WRITE_SIZE as usize) };
        writes.push(t.elapsed().as_secs_f64());
    }
    std::hint::black_box(&writes);

    // One untimed non-temporal pass, so its TLB entry and code path are warm
    // before the timed tries (the destination pages are already resident from
    // the `memcpy` warm-up above). The non-temporal stores need a 64-byte
    // aligned destination; if the driver's `Map` gave us any other pointer, skip
    // the pass and say why rather than fault on an unaligned store.
    let stream_aligned = (data as usize).is_multiple_of(64);
    if !stream_aligned {
        println!("{label}: stream skipped: Map returned an unaligned pointer");
    }
    // SAFETY: as for the `memcpy`: `data` maps `WRITE_SIZE` bytes, is 64-byte
    // aligned (checked just above), and no GPU work is running on the buffer.
    if stream_aligned {
        unsafe { stream_write(data, host) };
    }

    // Non-temporal stores skip the destination read-for-ownership; `host` stays
    // warm from the `memcpy` tries, so this is the store side alone.
    let mut streams = Vec::with_capacity(TRIALS);
    if stream_aligned {
        for _ in 0..TRIALS {
            let t = Instant::now();
            // SAFETY: as above.
            unsafe { stream_write(data, host) };
            streams.push(t.elapsed().as_secs_f64());
        }
        std::hint::black_box(&streams);
    }

    // SAFETY: as above, `READ_SIZE` <= `WRITE_SIZE`.
    unsafe { std::ptr::copy_nonoverlapping(data, read_host.as_mut_ptr(), READ_SIZE as usize) };

    // Each try takes its 1 MiB window from a different offset (3/4 MiB apart,
    // wrapping before the last `READ_SIZE` bytes), so the bytes were not left in
    // the CPU cache by the previous try and the rate is the mapping's, not the
    // cache's.
    let mut reads = Vec::with_capacity(TRIALS);
    for i in 0..TRIALS {
        let offset = (i as u64 * READ_STRIDE) % (WRITE_SIZE - READ_SIZE);
        let t = Instant::now();
        // SAFETY: `offset + READ_SIZE <= WRITE_SIZE`, and `data` maps them.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.add(offset as usize),
                read_host.as_mut_ptr(),
                READ_SIZE as usize,
            )
        };
        reads.push(t.elapsed().as_secs_f64());
    }
    std::hint::black_box(&read_host);
    // SAFETY: mapped above and the CPU is done with it.
    unsafe { buffer.Unmap(0, None) };

    let write = median(writes);
    let stream = if streams.is_empty() {
        None
    } else {
        let s = median(streams);
        Some((gbs(WRITE_SIZE, s), s * 1e3))
    };
    let read = median(reads);
    Some(Row {
        write_gbs: gbs(WRITE_SIZE, write),
        write_ms: write * 1e3,
        stream_gbs: stream.map(|(g, _)| g),
        stream_ms: stream.map(|(_, ms)| ms),
        read_gbs: gbs(READ_SIZE, read),
        read_ms: read * 1e3,
    })
}

/// Total CPU write rate of the mapping when `threads` threads each `memcpy`
/// their own contiguous slice of it, plus the wall time of one whole pass.
///
/// Every thread copies `host.len() / threads` bytes (the last one takes any
/// remainder), so the bytes written are disjoint and no lock is needed. The
/// total rate is `WRITE_SIZE` over the slowest thread's finish, i.e. the wall
/// time of the whole `scope`; it is the median of `TRIALS` passes.
///
/// # Safety
/// `data` must map `WRITE_SIZE` bytes with no GPU work running over it; `host`
/// must hold `WRITE_SIZE` bytes.
unsafe fn threaded_write(data: *mut u8, host: &[u8], threads: usize) -> (f64, f64) {
    let data_addr = data as usize;
    let write = |threads: usize| {
        let per = host.len() / threads;
        std::thread::scope(|scope| {
            for i in 0..threads {
                let start = i * per;
                let end = if i + 1 == threads {
                    host.len()
                } else {
                    start + per
                };
                let src = &host[start..end];
                scope.spawn(move || {
                    // SAFETY: each thread writes its own `start..end` range of
                    // the mapping, inside `WRITE_SIZE`; no other thread touches
                    // those bytes and no GPU work runs over the buffer.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            src.as_ptr(),
                            (data_addr + start) as *mut u8,
                            end - start,
                        )
                    };
                });
            }
        });
    };
    // One untimed pass, so thread creation and the mapping's first touch are
    // not one of the tries.
    write(threads);
    let mut times = Vec::with_capacity(TRIALS);
    for _ in 0..TRIALS {
        let t = Instant::now();
        write(threads);
        times.push(t.elapsed().as_secs_f64());
    }
    let wall = median(times);
    (gbs(WRITE_SIZE, wall), wall * 1e3)
}

/// Maps `buffer` once and measures its CPU write rate with 1, 2, 4 and 8
/// threads, printing a line per thread count.
fn run_thread_bench(label: &str, buffer: &ID3D12Resource, host: &[u8]) {
    let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a CPU-visible buffer, mapped whole for the CPU's write passes.
    if let Err(e) = unsafe { buffer.Map(0, None, Some(&mut p)) } {
        println!("{label} threads: Map failed: {e}");
        return;
    }
    let data = p.cast::<u8>();
    // SAFETY: `data` maps `WRITE_SIZE` bytes and `host` holds as many; no GPU
    // work is running on the buffer (the untimed first touch).
    unsafe { std::ptr::copy_nonoverlapping(host.as_ptr(), data, WRITE_SIZE as usize) };

    println!(
        "{:<20} {:>10} {:>10}",
        format!("{label} threads"),
        "write GB/s",
        "write ms"
    );
    for &threads in &THREAD_COUNTS {
        // SAFETY: as above; every thread writes a disjoint slice of the mapping.
        let (gbs, ms) = unsafe { threaded_write(data, host, threads) };
        println!(
            "{:<20} {:>10.2} {:>10.2}",
            format!("{threads} thread{}", if threads == 1 { "" } else { "s" }),
            gbs,
            ms
        );
    }
    // SAFETY: mapped above and the CPU is done with it.
    unsafe { buffer.Unmap(0, None) };
}

#[test]
#[ignore = "measures the PC's adapter; run by hand with --ignored --nocapture"]
fn upload_heaps_cpu_copy() {
    let Some(card) = open_card() else {
        println!("no hardware D3D12 adapter: skipped");
        return;
    };
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: writes `options` of the given size.
    let support = unsafe {
        card.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS16,
            (&raw mut options).cast(),
            size_of_val(&options) as u32,
        )
    };
    let supported = support.is_ok() && options.GPUUploadHeapSupported.as_bool();
    println!("D3D12_OPTIONS16.GPUUploadHeapSupported: {supported}");
    if !supported {
        return;
    }

    let mut host = vec![0xa5u8; WRITE_SIZE as usize];
    let mut read_host = vec![0u8; READ_SIZE as usize];

    // The device's answer for the two heaps this bench can ask of it, and for
    // DEFAULT, whose pool tells a UMA adapter (one pool, L0) from a discrete one
    // (L1 card memory and L0 system memory apart).
    // SAFETY: plain queries; the returned structs come back by value.
    let upload_props = unsafe {
        card.device
            .GetCustomHeapProperties(0, D3D12_HEAP_TYPE_UPLOAD)
    };
    // SAFETY: as above.
    let gpu_upload_props = unsafe {
        card.device
            .GetCustomHeapProperties(0, D3D12_HEAP_TYPE_GPU_UPLOAD)
    };
    // SAFETY: as above.
    let default_props = unsafe {
        card.device
            .GetCustomHeapProperties(0, D3D12_HEAP_TYPE_DEFAULT)
    };
    let uma = default_props.MemoryPoolPreference == D3D12_MEMORY_POOL_L0;
    for (t, p) in [
        (D3D12_HEAP_TYPE_DEFAULT, default_props),
        (D3D12_HEAP_TYPE_UPLOAD, upload_props),
        (D3D12_HEAP_TYPE_GPU_UPLOAD, gpu_upload_props),
    ] {
        println!(
            "GetCustomHeapProperties({}): CPUPage={} MemoryPool={}",
            heap_type_name(t),
            cpu_page_name(p.CPUPageProperty),
            memory_pool_name(p.MemoryPoolPreference),
        );
    }

    let mut specs = vec![
        Spec {
            label: "UPLOAD",
            properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_UPLOAD,
                ..Default::default()
            },
            placed: false,
            state: D3D12_RESOURCE_STATE_GENERIC_READ,
        },
        Spec {
            label: "GPU_UPLOAD",
            properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
                ..Default::default()
            },
            placed: true,
            state: D3D12_RESOURCE_STATE_COMMON,
        },
    ];
    if uma {
        println!("CUSTOM L1 WC: not possible on a UMA adapter (L1 and L0 are one pool)");
    } else {
        specs.push(Spec {
            label: "CUSTOM L1 WC",
            properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L1,
                ..Default::default()
            },
            placed: false,
            state: D3D12_RESOURCE_STATE_GENERIC_READ,
        });
    }

    // Video memory before any buffer, then after each one, so the delta tells
    // whether that heap landed in card VRAM (LOCAL) or in the PC's memory.
    if let Some(m) = memory_info(&card.device) {
        print_memory("before buffers", &m);
    }
    let mut created: Vec<(&'static str, ID3D12Resource)> = Vec::new();
    for spec in &specs {
        match make_buffer(
            &card.device,
            spec.label,
            &spec.properties,
            spec.placed,
            spec.state,
        ) {
            Some(buffer) => {
                print_resource_heap(spec.label, &buffer);
                created.push((spec.label, buffer));
                if let Some(m) = memory_info(&card.device) {
                    print_memory(&format!("after {}", spec.label), &m);
                }
            }
            None => println!(
                "{} : unavailable (the heap or its buffer could not be made)",
                spec.label
            ),
        }
    }

    println!(
        "{:<18} {:>10} {:>10} {:>10} {:>10}",
        "heap", "write GB/s", "write ms", "read GB/s", "read ms"
    );
    for &(label, ref buffer) in &created {
        match run_bench(label, buffer, &mut host, &mut read_host) {
            Some(r) => {
                println!(
                    "{:<18} {:>10.2} {:>10.2} {:>10.2} {:>10.3}",
                    label, r.write_gbs, r.write_ms, r.read_gbs, r.read_ms
                );
                if let (Some(gbs), Some(ms)) = (r.stream_gbs, r.stream_ms) {
                    println!(
                        "{:<18} {:>10.2} {:>10.2} {:>10} {:>10}",
                        format!("{label} stream"),
                        gbs,
                        ms,
                        "-",
                        "-"
                    );
                }
            }
            None => println!("{label:<18} unavailable (the mapping could not be made)"),
        }
    }

    // The multi-thread write pass only makes sense on the GPU upload buffer:
    // it is the heap the "write-combining is per core" question is about.
    if let Some((_, buffer)) = created.iter().find(|(label, _)| *label == "GPU_UPLOAD") {
        run_thread_bench("GPU_UPLOAD", buffer, &host);
    }
    std::hint::black_box(&host);
    std::hint::black_box(&created);
}

/// The non-temporal write copies every byte, including the trailing group the
/// 32-byte blocks do not fill: an odd length exercises both the 16-byte stores
/// and the plain bytes after them, on the AVX2 path and on the SSE2 one. No
/// GPU, no heap.
#[test]
fn stream_write_copies_every_byte_including_a_tail() {
    let source: Vec<u8> = (0..(64 + 37)).map(|i| (i * 7 + 3) as u8).collect();
    #[repr(align(64))]
    struct Aligned([u8; 64 + 37]);
    let mut destination = Aligned([0u8; 64 + 37]);
    // SAFETY: `destination` is 64-byte aligned (the struct's align) and holds
    // `source.len()` bytes; no GPU work runs over it and the call stays here.
    unsafe { stream_write(destination.0.as_mut_ptr(), &source) };
    assert_eq!(&destination.0[..], &source[..]);
}
