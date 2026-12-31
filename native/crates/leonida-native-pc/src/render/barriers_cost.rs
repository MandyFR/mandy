//! Times for people: what the kinds of barriers cost on this card (a measurement, not a test of anything).
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use std::time::{Duration, Instant};

use super::pipelines::tests::compiled;
use super::testgpu::{Gpu, committed};

const EACH: u32 = 400;

pub(super) fn signature(device: &ID3D12Device) -> ID3D12RootSignature {
    let p = |kind, register| D3D12_ROOT_PARAMETER {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 0 } },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let all = [p(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)];
    let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 1, pParameters: all.as_ptr(), ..Default::default() };
    let mut blob: Option<ID3DBlob> = None;
    // SAFETY: the description lives for the call; the blob is read while it is held.
    unsafe {
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
        let blob = blob.unwrap();
        device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())).unwrap()
    }
}

fn texture(device: &ID3D12Device, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC1 {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 2560,
        Height: 1440,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    let mut r: Option<ID3D12Resource> = None;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let device: ID3D12Device10 = windows::core::Interface::cast(device).unwrap();
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource3(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_COMMON, None, None, None, &mut r) }.unwrap();
    r.unwrap()
}

type Way = (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS, D3D12_BARRIER_LAYOUT);

/// Several textures in one call, with a barrier for everything or without.
fn some(list: &ID3D12GraphicsCommandList7, from: Way, to: Way, textures: &[ID3D12Resource], global: bool) {
    let g = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let of = |t: &ID3D12Resource| D3D12_TEXTURE_BARRIER {
        SyncBefore: from.0,
        SyncAfter: to.0,
        AccessBefore: from.1,
        AccessAfter: to.1,
        LayoutBefore: from.2,
        LayoutAfter: to.2,
        // SAFETY: lent for the call.
        pResource: unsafe { std::mem::transmute_copy(t) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    };
    let these: Vec<_> = textures.iter().map(of).collect();
    let mut groups = Vec::new();
    if global {
        groups.push(D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &g } });
    }
    let (kind, n) = (D3D12_BARRIER_TYPE_TEXTURE, these.len() as u32);
    groups.push(D3D12_BARRIER_GROUP { Type: kind, NumBarriers: n, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: these.as_ptr() } });
    // SAFETY: the descriptions live for the call.
    unsafe { list.Barrier(&groups) };
}

fn all(list: &ID3D12GraphicsCommandList7, from: Way, to: Way, texture: Option<&ID3D12Resource>, global: bool) {
    let g = D3D12_GLOBAL_BARRIER { SyncBefore: from.0, SyncAfter: to.0, AccessBefore: from.1, AccessAfter: to.1 };
    let t = texture.map(|t| D3D12_TEXTURE_BARRIER {
        SyncBefore: from.0,
        SyncAfter: to.0,
        AccessBefore: from.1,
        AccessAfter: to.1,
        LayoutBefore: from.2,
        LayoutAfter: to.2,
        // SAFETY: lent for the call.
        pResource: unsafe { std::mem::transmute_copy(t) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    });
    let mut groups = Vec::new();
    if global {
        groups.push(D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &g } });
    }
    if let Some(t) = &t {
        groups.push(D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: t } });
    }
    // SAFETY: the descriptions live for the call.
    unsafe { list.Barrier(&groups) };
}

/// The report on a lost card goes by this: the note that a piece is begun, behind a barrier for everything, comes when what was before the barrier is done. Direct3D
/// promises less, that what was before it has started. So many times the note was there before the mark that says it is done, of how many, and by how long at the most.
/// (Two parts of a card may write the two: some microseconds between them say nothing. The work in front of the barrier takes far longer: a front end that ran on would
/// be ahead by that.)
fn notes_ahead_of_their_wait(gpu: &Gpu) -> Option<(u32, u32, Duration)> {
    const TIMES: u32 = 20;
    let d = &gpu.device;
    let code = compiled(
        "cs_6_6",
        "RWStructuredBuffer<uint> o : register(u0); [numthreads(64, 1, 1)] void main(uint3 i : SV_DispatchThreadID) {
            uint v = i.x; [loop] for (uint n = 0; n < 20000; ++n) v = v * 1664525 + 1013904223 + (v >> 13); o[i.x & 1023] = v; }",
    )?;
    let root = signature(d);
    let (mut ahead, mut longest) = (0, Duration::ZERO);
    // SAFETY: plain creations and lists of our own, run to their end before what they use goes; the words are read as the card writes them.
    unsafe {
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pso: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        let buffer = committed(d, D3D12_HEAP_TYPE_DEFAULT, 65536, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let (words, _heap, noted) = super::stood::memory(d, 65536).unwrap();
        let at = noted.GetGPUVirtualAddress();
        for time in 1..=TIMES {
            let memory: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList7 = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None).unwrap();
            let note = |word: u64, mode| l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at + 4 * word, Value: time }, Some(&mode));
            l.SetComputeRootSignature(&root);
            l.SetPipelineState(&pso);
            l.SetComputeRootUnorderedAccessView(0, buffer.GetGPUVirtualAddress());
            l.Dispatch(512, 1, 1);
            note(0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
            let every = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_COMMON);
            all(&l, every, every, None, true);
            note(1, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
            l.Dispatch(1, 1, 1);
            l.Close().unwrap();
            let word = |n: usize| (*(words as *const std::sync::atomic::AtomicU32).add(n)).load(std::sync::atomic::Ordering::Acquire);
            // (Not for ever: a card can be lost.)
            let until = Instant::now() + Duration::from_secs(20);
            let there = |n: usize| {
                while word(n) != time && Instant::now() < until {
                    std::hint::spin_loop();
                }
                assert_eq!(word(n), time, "word {n} never came");
            };
            std::thread::scope(|s| {
                let first = s.spawn(|| {
                    there(1);
                    // (Looked at behind the note: what was done in between counts for the note.)
                    let noted = (word(0) != time).then(Instant::now);
                    there(0);
                    noted.map(|noted| noted.elapsed())
                });
                gpu.execute(&l);
                if let Some(by) = first.join().unwrap() {
                    (ahead, longest) = (ahead + 1, longest.max(by));
                }
            });
        }
    }
    Some((ahead, TIMES, longest))
}

/// On the software card, whatever else is there.
#[test]
fn a_note_behind_a_wait_comes_when_what_was_before_it_is_done() {
    let Some((ahead, times, longest)) = notes_ahead_of_their_wait(&Gpu::software()) else { return };
    assert_eq!(ahead, 0, "of {times}, by {longest:?}");
}

#[test]
#[ignore = "for its numbers, on this card"]
fn how_often_a_note_is_ahead_of_its_wait() {
    let Some(gpu) = Gpu::get() else { return };
    let Some((ahead, times, longest)) = notes_ahead_of_their_wait(&gpu) else { return };
    println!("a note behind a barrier for everything was there before the mark that the work in front of it is done: {ahead} of {times} times, by {longest:?} at the most");
}

/// What it costs that the card writes when all before a piece is done, where hundreds of pieces run side by side (`stood.rs`, "What is done"): 365 calls that wait for nothing, as
/// one of the game's lists has them, two thirds of them for no groups. By turns, each way against the one of today in the same list. (`LEONIDA_NATIVE_TEST_ROUNDS=<n>`: 200.)
#[test]
#[ignore = "a measurement"]
fn what_notes_of_what_is_done_cost() {
    const CALLS: u32 = 365;
    let rounds: usize = std::env::var("LEONIDA_NATIVE_TEST_ROUNDS").map_or(200, |n| n.parse().unwrap());
    let Some(gpu) = Gpu::alone() else { return println!("no card: nothing was measured") };
    let d = &gpu.device;
    let Some(code) = compiled(
        "cs_6_6",
        "RWStructuredBuffer<uint> o : register(u0); [numthreads(32, 1, 1)] void main(uint3 i : SV_DispatchThreadID) { uint v = i.x * 3; [loop] for (uint n = 0; n < 400; n++) v = v * 1664525 + 1013904223; o[i.x & 1023] = v; }",
    ) else {
        return println!("no compiler: nothing was measured");
    };
    let root = signature(d);
    // SAFETY: plain creations and lists of our own, run to their end before what they use goes.
    unsafe {
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pso: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        let buffer = committed(d, D3D12_HEAP_TYPE_DEFAULT, 65536, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // (The memory the real ones go to: this process's, lent to the device.)
        let (_words, _heap, noted) = super::stood::memory(d, 65536).unwrap();
        let at = noted.GetGPUVirtualAddress();
        let write = |l: &ID3D12GraphicsCommandList7, word: u64, value: u32, mode| l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at + 4 * word, Value: value }, Some(&mode));
        // How often what is done is noted (0: never), and whether each piece waits for the one before.
        let ways = [("begun alone, as it is", 0u32, false), ("done, in front of every 32nd", 32, false), ("done, in front of each", 1, false), ("a wait in front of each", 0, true)];
        let mut queries: Option<ID3D12QueryHeap> = None;
        d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2 * ways.len() as u32, NodeMask: 0 }, &mut queries).unwrap();
        let queries = queries.unwrap();
        let bytes = 16 * ways.len() as u64;
        let times = committed(d, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE);
        let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
        let every = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_COMMON);
        let mut took = vec![Vec::new(); ways.len()];
        // (The first rounds find a card at rest, and are not counted.)
        const FIRST: usize = 8;
        for round in 0..FIRST + rounds {
            gpu.run(|l| {
                l.SetComputeRootSignature(&root);
                l.SetPipelineState(&pso);
                l.SetComputeRootUnorderedAccessView(0, buffer.GetGPUVirtualAddress());
                for n in 0..ways.len() {
                    // (Another one first each time.)
                    let way = (n + round) % ways.len();
                    let (_, done, waits) = ways[way];
                    all(l, every, every, None, true);
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 2 * way as u32);
                    for call in 0..CALLS {
                        if waits {
                            all(l, every, every, None, true);
                        }
                        if done != 0 && call != 0 && call % done == 0 {
                            write(l, 0, call, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
                        }
                        write(l, 1, call + 1, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
                        l.Dispatch(if call % 3 == 0 { 40 + 7 * (call % 41) } else { 0 }, 1, 1);
                    }
                    all(l, every, every, None, true);
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 2 * way as u32 + 1);
                }
                l.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2 * ways.len() as u32, &times, 0);
            });
            let t: Vec<u64> = gpu.read_buffer(&times, 0, bytes).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
            if round >= FIRST {
                (0..ways.len()).for_each(|way| took[way].push((t[2 * way + 1] - t[2 * way]) as f64 / rate * 1e6));
            }
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let card = {
            let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory4 = windows::Win32::Graphics::Dxgi::CreateDXGIFactory1().unwrap();
            factory.EnumAdapterByLuid::<windows::Win32::Graphics::Dxgi::IDXGIAdapter1>(d.GetAdapterLuid()).and_then(|card| card.GetDesc1()).unwrap()
        };
        println!("{CALLS} calls side by side, {rounds} rounds, on {}:", String::from_utf16_lossy(&card.Description).trim_end_matches('\0'));
        for (way, (name, ..)) in ways.iter().enumerate() {
            let more: Vec<f64> = took[way].iter().zip(&took[0]).map(|(t, bare)| t - bare).collect();
            let by = mean(&more);
            let scatter = (more.iter().map(|m| (m - by).powi(2)).sum::<f64>() / (more.len().max(2) - 1) as f64).sqrt();
            println!("  {:8.2} us ({by:+7.2}, by 95 % within {:.2} of that)  {name}", mean(&took[way]), 1.96 * scatter / (more.len() as f64).sqrt());
        }
    }
    let said = gpu.complaints();
    println!("{} complaints{}", said.len(), said.first().map_or(String::new(), |s| format!(": {s}")));
}

#[test]
#[ignore = "a measurement"]
fn what_barriers_cost() {
    let Some(gpu) = Gpu::get() else { return };
    let d = &gpu.device;
    let Some(code) = compiled(
        "cs_6_6",
        "RWStructuredBuffer<uint> o : register(u0); [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { uint v = i.x * 3 + i.y; [loop] for (uint n = 0; n < 24; n++) v = v * 1664525 + 1013904223; o[(i.x + i.y * 64) & 4095] = v; }",
    ) else {
        return;
    };
    let root = signature(d);
    // SAFETY: plain creations and lists of our own, run to their end; every barrier says what the texture is.
    unsafe {
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pso: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        let buffer = committed(d, D3D12_HEAP_TYPE_DEFAULT, 65536, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let written = texture(d, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let target = texture(d, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let depth = texture(d, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
        let heap = |kind| -> ID3D12DescriptorHeap { d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 1, ..Default::default() }).unwrap() };
        let (rtv, dsv) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
        let (rtv_at, dsv_at) = (rtv.GetCPUDescriptorHandleForHeapStart(), dsv.GetCPUDescriptorHandleForHeapStart());
        d.CreateRenderTargetView(&target, None, rtv_at);
        d.CreateDepthStencilView(&depth, None, dsv_at);
        let mut queries: Option<ID3D12QueryHeap> = None;
        d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
        let queries = queries.unwrap();
        let times = committed(d, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE);
        let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;

        use D3D12_BARRIER_ACCESS_COMMON as ANY;
        use D3D12_BARRIER_LAYOUT_COMMON as HOME;
        use D3D12_BARRIER_SYNC_ALL as ALL;
        const CS: D3D12_BARRIER_SYNC = D3D12_BARRIER_SYNC_COMPUTE_SHADING;
        const UAV: D3D12_BARRIER_ACCESS = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS;
        const SRV: D3D12_BARRIER_ACCESS = D3D12_BARRIER_ACCESS_SHADER_RESOURCE;
        let both = D3D12_BARRIER_ACCESS(UAV.0 | SRV.0);
        let most = D3D12_BARRIER_ACCESS(UAV.0 | SRV.0 | D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0 | D3D12_BARRIER_ACCESS_CONSTANT_BUFFER.0);
        let shading = D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0);
        const WRITTEN: D3D12_BARRIER_LAYOUT = D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS;
        const READ: D3D12_BARRIER_LAYOUT = D3D12_BARRIER_LAYOUT_SHADER_RESOURCE;
        let nothing = |_: &ID3D12GraphicsCommandList7| {};
        // (What the card notes of how far it is: `stood.rs`. Its memory is the processor's there, too.)
        let noted = committed(d, D3D12_HEAP_TYPE_READBACK, 16, D3D12_RESOURCE_FLAG_NONE);
        let at = noted.GetGPUVirtualAddress();
        let [done, begun] = [(at, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT), (at + 4, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN)];
        let notes = |l: &ID3D12GraphicsCommandList7, all: &[(u64, D3D12_WRITEBUFFERIMMEDIATE_MODE)]| {
            let marks: Vec<_> = all.iter().map(|&(at, _)| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at, Value: 1 }).collect();
            let modes: Vec<_> = all.iter().map(|&(_, mode)| mode).collect();
            l.WriteBufferImmediate(marks.len() as u32, marks.as_ptr(), Some(modes.as_ptr()));
        };
        let six: Vec<ID3D12Resource> = (0..6).map(|_| texture(d, DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)).collect();
        let clears = D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0);
        const ANYONE: Way = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_COMMON);
        /// Home of targets and depth where there is no queue but the graphics queue.
        const NEAR: Way = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON);
        const RT: Way = (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET);
        let z = D3D12_BARRIER_ACCESS_DEPTH_STENCIL_WRITE;
        let zs: Way = (D3D12_BARRIER_SYNC_DEPTH_STENCIL, z, D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE);
        let readers: Way = (
            D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_COPY.0),
            D3D12_BARRIER_ACCESS(SRV.0 | D3D12_BARRIER_ACCESS_COPY_SOURCE.0 | D3D12_BARRIER_ACCESS_COPY_DEST.0),
            HOME,
        );
        let ways: Vec<(&str, Box<dyn Fn(&ID3D12GraphicsCommandList7)>)> = vec![
            ("nothing between", Box::new(nothing)),
            ("  noted: begun", Box::new(move |l| notes(l, &[begun]))),
            ("  noted: done and begun", Box::new(move |l| notes(l, &[done, begun]))),
            ("everything for everything (ours today)", Box::new(|l| all(l, (ALL, ANY, HOME), (ALL, ANY, HOME), None, true))),
            ("  noted in front of it: begun", Box::new(move |l| {
                notes(l, &[begun]);
                all(l, (ALL, ANY, HOME), (ALL, ANY, HOME), None, true);
            })),
            ("  noted behind it: begun", Box::new(move |l| {
                all(l, (ALL, ANY, HOME), (ALL, ANY, HOME), None, true);
                notes(l, &[begun]);
            })),
            ("  noted behind it: done and begun", Box::new(move |l| {
                all(l, (ALL, ANY, HOME), (ALL, ANY, HOME), None, true);
                notes(l, &[done, begun]);
            })),
            ("compute writes for compute", Box::new(move |l| all(l, (CS, UAV, HOME), (CS, both, HOME), None, true))),
            // (Not the arguments of indirect calls: no shader reads those, and Intel's driver goes down with them asked for beside shading alone.)
            ("compute writes for compute, all it reads", Box::new(move |l| all(l, (CS, UAV, HOME), (CS, D3D12_BARRIER_ACCESS(both.0 | D3D12_BARRIER_ACCESS_CONSTANT_BUFFER.0), HOME), None, true))),
            ("compute writes for all shading and indirect", Box::new(move |l| all(l, (CS, UAV, HOME), (shading, most, HOME), None, true))),
            ("all shading's writes for all shading and indirect", Box::new(move |l| all(l, (D3D12_BARRIER_SYNC_ALL_SHADING, UAV, HOME), (shading, most, HOME), None, true))),
            ("all shading's writes for everything", Box::new(move |l| all(l, (D3D12_BARRIER_SYNC_ALL_SHADING, UAV, HOME), (ALL, ANY, HOME), None, true))),
            ("a legacy barrier for writes", Box::new(|l| {
                let b = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
                l.ResourceBarrier(&[b]);
            })),
            ("a texture written and home again (ours today, two)", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (ALL, ANY, HOME), (ALL, ANY, WRITTEN), Some(&w), true);
                    all(l, (ALL, ANY, WRITTEN), (ALL, ANY, HOME), Some(&w), true);
                }
            })),
            ("a texture written and read, exactly (two)", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (CS, SRV, READ), (CS, UAV, WRITTEN), Some(&w), false);
                    all(l, (CS, UAV, WRITTEN), (CS, SRV, READ), Some(&w), false);
                }
            })),
            ("  the same, home for read", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (CS, SRV, HOME), (CS, UAV, WRITTEN), Some(&w), false);
                    all(l, (CS, UAV, WRITTEN), (CS, SRV, HOME), Some(&w), false);
                }
            })),
            ("  the same, home for read, any access", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (CS, ANY, HOME), (CS, UAV, WRITTEN), Some(&w), false);
                    all(l, (CS, UAV, WRITTEN), (CS, ANY, HOME), Some(&w), false);
                }
            })),
            ("  the same, exact layouts, waits for everything", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (ALL, SRV, READ), (ALL, UAV, WRITTEN), Some(&w), false);
                    all(l, (ALL, UAV, WRITTEN), (ALL, SRV, READ), Some(&w), false);
                }
            })),
            ("  the same, exact layouts, any access, everything", Box::new({
                let w = written.clone();
                move |l| {
                    all(l, (ALL, ANY, READ), (ALL, ANY, WRITTEN), Some(&w), false);
                    all(l, (ALL, ANY, WRITTEN), (ALL, ANY, READ), Some(&w), false);
                }
            })),
            ("  the same, direct queue's layouts, all shading", Box::new({
                let w = written.clone();
                let s = D3D12_BARRIER_SYNC_ALL_SHADING;
                let (r, u) = (D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS);
                move |l| {
                    all(l, (s, SRV, r), (s, UAV, u), Some(&w), false);
                    all(l, (s, UAV, u), (s, SRV, r), Some(&w), false);
                }
            })),
            ("  the same, general read, all shading and copies", Box::new({
                let w = written.clone();
                let s = D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_COPY.0);
                let a = D3D12_BARRIER_ACCESS(SRV.0 | D3D12_BARRIER_ACCESS_COPY_SOURCE.0);
                let r = D3D12_BARRIER_LAYOUT_GENERIC_READ;
                move |l| {
                    all(l, (s, a, r), (CS, UAV, WRITTEN), Some(&w), false);
                    all(l, (CS, UAV, WRITTEN), (s, a, r), Some(&w), false);
                }
            })),
            ("a target and home again (ours today, two)", Box::new({
                let t = target.clone();
                move |l| {
                    all(l, (ALL, ANY, HOME), (ALL, ANY, D3D12_BARRIER_LAYOUT_RENDER_TARGET), Some(&t), true);
                    all(l, (ALL, ANY, D3D12_BARRIER_LAYOUT_RENDER_TARGET), (ALL, ANY, HOME), Some(&t), true);
                }
            })),
            ("a target and read, exactly (two)", Box::new({
                let t = target.clone();
                let ps = D3D12_BARRIER_SYNC_PIXEL_SHADING;
                move |l| {
                    all(l, (ps, SRV, READ), (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET), Some(&t), false);
                    all(l, (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET), (ps, SRV, READ), Some(&t), false);
                }
            })),
            ("  the same, home for read", Box::new({
                let t = target.clone();
                let ps = D3D12_BARRIER_SYNC_PIXEL_SHADING;
                const RT: Way = (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET);
                move |l| {
                    all(l, (ps, SRV, HOME), RT, Some(&t), false);
                    all(l, RT, (ps, SRV, HOME), Some(&t), false);
                }
            })),
            ("  the same, home, any access, everything", Box::new({
                let t = target.clone();
                const RT: Way = (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET);
                move |l| {
                    all(l, (ALL, ANY, HOME), RT, Some(&t), false);
                    all(l, RT, (ALL, ANY, HOME), Some(&t), false);
                }
            })),
            ("NEW written: exact there, anyone at home, with the one for everything (two)", Box::new({
                let w = [written.clone()];
                move |l| {
                    some(l, ANYONE, (clears, UAV, WRITTEN), &w, true);
                    some(l, (clears, UAV, WRITTEN), ANYONE, &w, true);
                }
            })),
            ("NEW written: the same without the one for everything", Box::new({
                let w = [written.clone()];
                move |l| {
                    some(l, ANYONE, (clears, UAV, WRITTEN), &w, false);
                    some(l, (clears, UAV, WRITTEN), ANYONE, &w, false);
                }
            })),
            ("NEW written: readers and copies at home, without", Box::new({
                let w = [written.clone()];
                move |l| {
                    some(l, readers, (clears, UAV, WRITTEN), &w, false);
                    some(l, (clears, UAV, WRITTEN), readers, &w, false);
                }
            })),
            ("six targets, ours today (two)", Box::new({
                let t = six.clone();
                move |l| {
                    some(l, ANYONE, (ALL, ANY, D3D12_BARRIER_LAYOUT_RENDER_TARGET), &t, true);
                    some(l, (ALL, ANY, D3D12_BARRIER_LAYOUT_RENDER_TARGET), ANYONE, &t, true);
                }
            })),
            ("NEW six targets, with the one for everything", Box::new({
                let t = six.clone();
                move |l| {
                    some(l, ANYONE, RT, &t, true);
                    some(l, RT, ANYONE, &t, true);
                }
            })),
            ("NEW six targets, without", Box::new({
                let t = six.clone();
                move |l| {
                    some(l, ANYONE, RT, &t, false);
                    some(l, RT, ANYONE, &t, false);
                }
            })),
            ("NEW depth, with the one for everything (two)", Box::new({
                let t = [depth.clone()];
                move |l| {
                    some(l, ANYONE, zs, &t, true);
                    some(l, zs, ANYONE, &t, true);
                }
            })),
            ("NEW depth, without", Box::new({
                let t = [depth.clone()];
                move |l| {
                    some(l, ANYONE, zs, &t, false);
                    some(l, zs, ANYONE, &t, false);
                }
            })),
            ("target and home again, without", Box::new({
                let t = [target.clone()];
                move |l| {
                    some(l, ANYONE, RT, &t, false);
                    some(l, RT, ANYONE, &t, false);
                }
            })),
            ("the graphics queue's own home: target, without", Box::new({
                let t = [target.clone()];
                move |l| {
                    some(l, NEAR, RT, &t, false);
                    some(l, RT, NEAR, &t, false);
                }
            })),
            ("the graphics queue's own home: depth, without", Box::new({
                let t = [depth.clone()];
                move |l| {
                    some(l, NEAR, zs, &t, false);
                    some(l, zs, NEAR, &t, false);
                }
            })),
            ("depth and home again (ours today, two)", Box::new({
                let t = depth.clone();
                move |l| {
                    all(l, (ALL, ANY, HOME), (ALL, ANY, D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE), Some(&t), true);
                    all(l, (ALL, ANY, D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE), (ALL, ANY, HOME), Some(&t), true);
                }
            })),
        ];
        // The exact ways begin and end in another layout than home.
        let around = |l: &ID3D12GraphicsCommandList7, name: &str, there: bool| {
            let (t, other) = if name.starts_with("a texture written and read") || name.contains("exact layouts") {
                (&written, READ)
            } else if name.contains("direct queue") {
                (&written, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE)
            } else if name.contains("general read") {
                (&written, D3D12_BARRIER_LAYOUT_GENERIC_READ)
            } else if let Some(what) = name.strip_prefix("the graphics queue's own home: ") {
                (if what.starts_with("depth") { &depth } else { &target }, NEAR.2)
            } else if name.starts_with("a target and read") {
                (&target, READ)
            } else {
                return;
            };
            let (from, to) = if there { (HOME, other) } else { (other, HOME) };
            all(l, (ALL, ANY, from), (ALL, ANY, to), Some(t), false);
        };
        for (what, groups) in [("one small group each", [1u32, 1]), ("64x64 groups each", [64, 64])] {
            println!("{EACH} dispatches of {what}:");
            let mut bare = 0.0;
            for (name, way) in &ways {
                let mut least = f64::MAX;
                for _ in 0..5 {
                    gpu.run(|l| {
                        around(l, name, true);
                        l.SetComputeRootSignature(&root);
                        l.SetPipelineState(&pso);
                        l.SetComputeRootUnorderedAccessView(0, buffer.GetGPUVirtualAddress());
                        all(l, (ALL, ANY, HOME), (ALL, ANY, HOME), None, true);
                        l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                        for _ in 0..EACH {
                            way(l);
                            l.Dispatch(groups[0], groups[1], 1);
                        }
                        l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                        around(l, name, false);
                        l.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                    });
                    let t: Vec<u64> = gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                    least = least.min((t[1] - t[0]) as f64 / rate * 1e6 / f64::from(EACH));
                }
                if bare == 0.0 {
                    bare = least;
                }
                println!("  {least:7.2} us ({:+6.2})  {name}", least - bare);
            }
        }
    }
    let said = gpu.complaints();
    println!("{} complaints{}", said.len(), said.first().map_or(String::new(), |s| format!(": {s}")));
}
