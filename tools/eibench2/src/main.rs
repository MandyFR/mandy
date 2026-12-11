//! Per-command cost of indirect mesh draws with real state, out of the game (eibench, extended).
use std::mem::ManuallyDrop;
use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::*;

const N: u32 = 2000;
const REPS: usize = 11;

#[repr(C, align(8))]
struct SubRoot { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, rs: ManuallyDrop<Option<ID3D12RootSignature>> }
#[repr(C, align(8))]
struct SubCode { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, bc: D3D12_SHADER_BYTECODE }
#[repr(C, align(8))]
struct SubRast { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, d: D3D12_RASTERIZER_DESC }
#[repr(C, align(8))]
struct SubRt { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, d: D3D12_RT_FORMAT_ARRAY }
#[repr(C, align(8))]
struct SubDs { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, d: DXGI_FORMAT }
#[repr(C)]
struct Stream { root: SubRoot, ms: SubCode, ps: SubCode, rast: SubRast, rt: SubRt, ds: SubDs }

unsafe fn committed(dev: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let mut out: Option<ID3D12Resource> = None;
    unsafe { dev.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut out) }.expect("resource");
    out.unwrap()
}
unsafe fn buffer(dev: &ID3D12Device, size: u64, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES, uav: bool) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: size, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: if uav { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE }, ..Default::default()
    };
    unsafe { committed(dev, &desc, kind, state) }
}
unsafe fn target(dev: &ID3D12Device, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 1280, Height: 720, DepthOrArraySize: 1, MipLevels: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: flags, ..Default::default()
    };
    unsafe { committed(dev, &desc, D3D12_HEAP_TYPE_DEFAULT, state) }
}
fn code(name: &str) -> Vec<u8> { std::fs::read(format!("cso/{name}.cso")).expect(name) }
unsafe fn global(list: &ID3D12GraphicsCommandList7, sb: u32, sa: u32, ab: u32, aa: u32) {
    let g = D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC(sb as i32), SyncAfter: D3D12_BARRIER_SYNC(sa as i32), AccessBefore: D3D12_BARRIER_ACCESS(ab as i32), AccessAfter: D3D12_BARRIER_ACCESS(aa as i32) };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &g } };
    unsafe { list.Barrier(&[group]) }
}

fn main() { unsafe { run() } }
unsafe fn run() { unsafe {
    let mut dev: Option<ID3D12Device> = None;
    D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_1, &mut dev).expect("device");
    let dev = dev.unwrap();
    let dev2: ID3D12Device2 = dev.cast().expect("ID3D12Device2");
    // Root: 16 constants b0; table t0..t3; CBV b1; SRV t8; UAV u0 (compute).
    let range = D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 4, BaseShaderRegister: 0, RegisterSpace: 0, OffsetInDescriptorsFromTableStart: 0 };
    let desc = |ty, reg| D3D12_ROOT_PARAMETER { ParameterType: ty, Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: reg, RegisterSpace: 0 } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL };
    let params = [
        D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 16 } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
        D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
        desc(D3D12_ROOT_PARAMETER_TYPE_CBV, 1), desc(D3D12_ROOT_PARAMETER_TYPE_SRV, 8), desc(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
    ];
    let rsd = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 5, pParameters: params.as_ptr(), ..Default::default() };
    let mut blob = None;
    D3D12SerializeRootSignature(&rsd, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).expect("root sig");
    let blob = blob.unwrap();
    let bytes = std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize());
    let rs: ID3D12RootSignature = dev.CreateRootSignature(0, bytes).expect("root sig");
    let pso = |ms: &str, ps: &str| -> ID3D12PipelineState {
        let (m, p) = (code(ms), code(ps));
        let mut formats = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 1, ..Default::default() };
        formats.RTFormats[0] = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let stream = Stream {
            root: SubRoot { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, rs: ManuallyDrop::new(Some(rs.clone())) },
            ms: SubCode { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, bc: D3D12_SHADER_BYTECODE { pShaderBytecode: m.as_ptr() as _, BytecodeLength: m.len() } },
            ps: SubCode { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, bc: D3D12_SHADER_BYTECODE { pShaderBytecode: p.as_ptr() as _, BytecodeLength: p.len() } },
            rast: SubRast { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, d: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() } },
            rt: SubRt { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, d: formats },
            ds: SubDs { ty: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, d: DXGI_FORMAT_D32_FLOAT },
        };
        let d = D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: std::mem::size_of::<Stream>(), pPipelineStateSubobjectStream: &stream as *const _ as *mut _ };
        let made = dev2.CreatePipelineState(&d).expect("mesh pipeline");
        let _ = ManuallyDrop::into_inner(stream.root.rs);
        made
    };
    let short: Vec<_> = (0..64).map(|i| pso(&format!("mss{i}"), &format!("pss{i}"))).collect();
    let long: Vec<_> = (0..64).map(|i| pso(&format!("msl{i}"), &format!("psl{i}"))).collect();
    let big = pso("msbig", "pss0");
    let longm: Vec<_> = (0..64).map(|i| pso(&format!("msl{i}"), &format!("pss{i}"))).collect();
    let longp: Vec<_> = (0..64).map(|i| pso(&format!("mss{i}"), &format!("psl{i}"))).collect();
    let cs = code("cs");
    let comp: ID3D12PipelineState = {
        let d = D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::transmute_copy(&rs), CS: D3D12_SHADER_BYTECODE { pShaderBytecode: cs.as_ptr() as _, BytecodeLength: cs.len() }, ..Default::default() };
        dev.CreateComputePipelineState(&d).expect("compute")
    };
    let arg = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, ..Default::default() };
    let sigd = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &arg, NodeMask: 0 };
    let mut sig: Option<ID3D12CommandSignature> = None;
    dev.CreateCommandSignature(&sigd, None, &mut sig).expect("signature");
    let sig = sig.unwrap();

    let argc = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
    let sigd = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argc, NodeMask: 0 };
    let mut sigc: Option<ID3D12CommandSignature> = None;
    dev.CreateCommandSignature(&sigd, None, &mut sigc).expect("signature");
    let sigc = sigc.unwrap();
    let spread: u64 = 65536;
    let card = buffer(&dev, spread * N as u64, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON, true);
    let up = buffer(&dev, spread * N as u64, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, false);
    let mut p = std::ptr::null_mut();
    up.Map(0, None, Some(&mut p)).unwrap();
    std::ptr::write_bytes(p as *mut u8, 0, (spread * N as u64) as usize);
    // Records at every 64 KiB + 4096 (one group), and packed 12 bytes apart at 32768 (one group), zeros at 48000.
    for i in 0..N as u64 {
        let w = (p as *mut u8).add((i * spread + 4096) as usize) as *mut [u32; 3];
        *w = [1, 1, 1];
    }
    let pk = (p as *mut u8).add(65536 + 8192) as *mut [u32; 3];
    for i in 0..N as usize { *pk.add(i) = [1, 1, 1]; }
    let packed = 65536u64 + 8192; // N * 12 = 24000 < 57344, ends before the next 64K
    let zeros = 8u64;
    let data = buffer(&dev, 1 << 20, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON, true);
    let rt_state = D3D12_RESOURCE_STATE_RENDER_TARGET;
    let rts = [0, 1].map(|_| target(&dev, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, rt_state));
    let ds = target(&dev, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE);
    let dev10: ID3D12Device10 = dev.cast().unwrap();
    let mut et: Option<ID3D12Resource> = None;
    {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let d = D3D12_RESOURCE_DESC1 { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 1280, Height: 720, DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R16G16B16A16_FLOAT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default() };
        dev10.CreateCommittedResource3(&heap, D3D12_HEAP_FLAG_NONE, &d, D3D12_BARRIER_LAYOUT_RENDER_TARGET, None, None, None, &mut et).expect("enhanced target");
    }
    let et = et.unwrap();
    let rtvs: ID3D12DescriptorHeap = dev.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 2, ..Default::default() }).unwrap();
    let dsvs: ID3D12DescriptorHeap = dev.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV, NumDescriptors: 1, ..Default::default() }).unwrap();
    let step = dev.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
    let rh = [0, 1].map(|i| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: rtvs.GetCPUDescriptorHandleForHeapStart().ptr + i * step });
    dev.CreateRenderTargetView(&et, None, rh[0]);
    dev.CreateRenderTargetView(&rts[1], None, rh[1]);
    let dh = dsvs.GetCPUDescriptorHandleForHeapStart();
    dev.CreateDepthStencilView(&ds, None, dh);
    let views: ID3D12DescriptorHeap = dev.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 65536, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, ..Default::default() }).unwrap();
    let vstep = dev.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
    let (vc, vg) = (views.GetCPUDescriptorHandleForHeapStart().ptr, views.GetGPUDescriptorHandleForHeapStart().ptr);
    for i in 0..65536usize {
        let d = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS, ViewDimension: D3D12_SRV_DIMENSION_BUFFER, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { FirstElement: ((i % 8) * 64) as u64, NumElements: 64, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW } } };
        dev.CreateShaderResourceView(&data, Some(&d), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: vc + i * vstep });
    }
    let (card_gpu, up_gpu, data_gpu) = (card.GetGPUVirtualAddress(), up.GetGPUVirtualAddress(), data.GetGPUVirtualAddress());

    let queue: ID3D12CommandQueue = dev.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
    let freq = queue.GetTimestampFrequency().unwrap() as f64;
    let alloc: ID3D12CommandAllocator = dev.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
    let list: ID3D12GraphicsCommandList7 = dev.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
    let fence: ID3D12Fence = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
    let event = CreateEventW(None, false, false, None).unwrap();
    let mut value = 0u64;
    let mut go = |list: &ID3D12GraphicsCommandList7| {
        list.Close().unwrap();
        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        value += 1;
        queue.Signal(&fence, value).unwrap();
        fence.SetEventOnCompletion(value, event).unwrap();
        WaitForSingleObject(event, INFINITE);
    };
    list.CopyBufferRegion(&card, 0, &up, 0, spread * N as u64);
    go(&list);
    let mut qh: Option<ID3D12QueryHeap> = None;
    dev.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut qh).unwrap();
    let qh = qh.unwrap();
    let imm = buffer(&dev, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COPY_DEST, false);
    let back_gpu = imm.GetGPUVirtualAddress();
    let back = buffer(&dev, 16, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST, false);

    // One draw's state, by switches.
    #[derive(Clone, Copy, Default)]
    struct Case {
        name: &'static str,
        psos: u32,        // distinct pipelines cycled (1 = same)
        long: bool, big: u32,
        ei: u8,           // 0 DispatchMesh, 1 EI packed card, 2 EI spread card, 3 EI spread upload, 4 EI empty, 9 none
        roots: u8,        // 0 none, 1 table+CBV+SRV on the card, 2 the CBV/SRV in upload memory
        barrier: u32,     // a barrier every n draws (0 none)
        kind: u8,         // 0 FULL, 1 UAV compute -> all shading read, 2 UAV -> indirect
        comp: bool,       // a dispatch after each draw
        targets: u32,     // OMSetRenderTargets every n
        every: u32,       // the dispatch (or `other`) after every n-th draw only (0: each)
        runs: u32,        // each pipeline drawn this many times in a row (0: 1)
        other: u8,        // beside draws: 1 copy 256 bytes, 2 clear UAV-less: WriteBufferImmediate, 3 n dispatches in a row (8), 4 texture RT>SRV>RT barriers, 5 clear depth
        mask: u8,         // long code in: 0 both, 1 mesh only, 2 pixel only
        gs: u8,           // global barrier given in raw: 1 RT|DS>pixel read, 2 ALL>ALL any access but UAV only
    }
    let c = Case { psos: 1, ei: 1, ..Default::default() };
    let l = Case { psos: 64, long: true, roots: 1, ..c };
    let cases = [
        Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, Case { name: "warm-up", ..l }, 
        Case { name: "control: 64 long + roots", ..l },
        Case { name: "RT>GENERIC pixel|COPY, acc SRV|COPYSRC", other: 11, every: 10, ..l },
        Case { name: "RT>GENERIC ALL, acc SRV|COPYSRC", other: 23, every: 10, ..l },
        Case { name: "RT>GENERIC all shading|COPY", other: 13, every: 10, ..l },
        Case { name: "RT>GENERIC pixel|compute|COPY", other: 24, every: 10, ..l },
        Case { name: "RT>GENERIC pixel|compute", other: 25, every: 10, ..l },
        Case { name: "fwd pixel|COPY, back ALL", other: 26, every: 10, ..l },
        Case { name: "fwd ALL, back pixel|COPY", other: 27, every: 10, ..l },
        Case { name: "GLOBAL ALL UAV|COPYDST>ALL many reads", barrier: 10, kind: 15, ..l },
        Case { name: "GLOBAL ALL COMMON>ALL COMMON", barrier: 10, ..l },
        Case { name: "GLOBAL pixel COMMON>compute COMMON", barrier: 10, kind: 16, ..l },
        Case { name: "dispatch + GLOBAL ALL UAV|CD>reads", barrier: 10, kind: 15, comp: true, every: 10, ..l },
        Case { name: "control again", ..l },
    ];
    println!("eibench2: {N} commands a list, median of {REPS} lists");
    for k in &cases {
        let mut times = Vec::new();
        for _ in 0..REPS + 2 {
            alloc.Reset().unwrap();
            list.Reset(&alloc, None).unwrap();
            list.SetDescriptorHeaps(&[Some(views.clone())]);
            list.SetGraphicsRootSignature(&rs);
            list.SetComputeRootSignature(&rs);
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: 1280.0, Height: 720.0, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: 1280, bottom: 720 }]);
            list.OMSetRenderTargets(1, Some(&rh[0]), false, Some(&dh));
            list.ClearRenderTargetView(rh[0], &[0.0; 4], None);
            list.ClearDepthStencilView(dh, D3D12_CLEAR_FLAG_DEPTH, 1.0, 0, None);
            let zero = [k.big; 16];
            list.SetGraphicsRoot32BitConstants(0, 16, zero.as_ptr() as _, 0);
            list.SetComputeRoot32BitConstants(0, 16, zero.as_ptr() as _, 0);
            list.SetGraphicsRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: vg });
            list.SetGraphicsRootConstantBufferView(2, data_gpu);
            list.SetGraphicsRootShaderResourceView(3, data_gpu);
            list.SetGraphicsRootUnorderedAccessView(4, data_gpu);
            list.SetComputeRootUnorderedAccessView(4, data_gpu + 65536);
            let pool = match (k.long, k.mask) { (false, _) => &short, (_, 1) => &longm, (_, 2) => &longp, _ => &long };
            let runs = k.runs.max(1);
            let every = k.every.max(1);
            if k.psos == 1 { list.SetPipelineState(if k.big > 0 { &big } else { &pool[0] }); }
            global(&list, 1, 1, 0, 0);
            list.EndQuery(&qh, D3D12_QUERY_TYPE_TIMESTAMP, 0);
            for i in 0..N {
                if k.comp && k.ei != 9 && (i == 0 || (i + every - 1) % every == 0) || k.psos > 1 { list.SetPipelineState(if k.big > 0 { &big } else { &pool[(i / runs % k.psos) as usize] }); }
                if k.targets > 0 { list.OMSetRenderTargets(1, Some(&rh[(i / k.targets & 1) as usize]), false, Some(&dh)); }
                let ids = [i, i * 7, 0, 0];
                if k.ei != 9 { list.SetGraphicsRoot32BitConstants(0, 4, ids.as_ptr() as _, 0); }
                if k.roots > 0 {
                    let (base, at) = if k.roots == 2 { (up_gpu, i as u64 * spread) } else { (card_gpu, i as u64 * spread) };
                    list.SetGraphicsRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: vg + (i as u64 * 4 * vstep as u64) });
                    list.SetGraphicsRootConstantBufferView(2, base + at);
                    list.SetGraphicsRootShaderResourceView(3, base + at + 8192);
                }
                match k.ei {
                    0 => list.DispatchMesh(1, 1, 1),
                    1 => list.ExecuteIndirect(&sig, 1, &card, packed + i as u64 * 12, None, 0),
                    2 => list.ExecuteIndirect(&sig, 1, &card, i as u64 * spread + 4096, None, 0),
                    3 => list.ExecuteIndirect(&sig, 1, &up, i as u64 * spread + 4096, None, 0),
                    4 => list.ExecuteIndirect(&sig, 1, &card, i as u64 * spread + zeros, None, 0),
                    _ => {}
                }
                if k.comp && i % every == 0 {
                    if k.ei != 9 || i == 0 { list.SetPipelineState(&comp); }
                    list.SetComputeRoot32BitConstants(0, 4, ids.as_ptr() as _, 0);
                    for _ in 0..if k.other == 3 { 8 } else { 1 } { if k.other == 5 { list.ExecuteIndirect(&sigc, 1, &card, i as u64 * spread + zeros, None, 0) } else { list.Dispatch(1, 1, 1) } }
                }
                if k.other == 1 && i % every == 0 { list.CopyBufferRegion(&data, 65536 + (i as u64 & 1023) * 256, &card, i as u64 * 256, 256); }
                if k.other == 2 && i % every == 0 {
                    let w = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: back_gpu + 8, Value: i };
                    list.WriteBufferImmediate(1, &w, None);
                }
                if k.other >= 10 && i % every == 0 {
                    let tx = |sb: u32, sa: u32, ab: u32, aa: u32, lb: i32, la: i32| {
                        let t = D3D12_TEXTURE_BARRIER { SyncBefore: D3D12_BARRIER_SYNC(sb as i32), SyncAfter: D3D12_BARRIER_SYNC(sa as i32), AccessBefore: D3D12_BARRIER_ACCESS(ab as i32), AccessAfter: D3D12_BARRIER_ACCESS(aa as i32),
                            LayoutBefore: D3D12_BARRIER_LAYOUT(lb), LayoutAfter: D3D12_BARRIER_LAYOUT(la), pResource: std::mem::transmute_copy(&et), Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: 0xffffffff, ..Default::default() }, Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE };
                        let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: &t } };
                        list.Barrier(&[group]);
                    };
                    let (sync, access, layout) = match k.other { 10 | 15 => (0x10, 0x80, 6), 11 => (0x10 | 0x200, 0x80 | 0x800, 1), 12 => (0x1000, 0x80, 6), 13 => (0x1000 | 0x200, 0x80 | 0x800, 1), 16 => (0x10, 0x80, 1), 23 | 27 => (1, 0x880, 1), 24 => (0x10 | 0x80 | 0x200, 0x880, 1), 25 => (0x90, 0x80, 1), 26 => (0x210, 0x880, 1), 17 => (0x10 | 0x200, 0x80, 1), 18 => (0x80 | 0x200, 0x80 | 0x800, 1), 19 => (1, 0, 0), 20 => (1, 0x80, 1), 21 | 22 => (1, 0x80, 6), _ => (0x80, 0x80, 6) };
                    let (bs, ba) = match k.other { 26 => (1, 0x880), 27 => (0x10 | 0x200, 0x880), _ => (sync, access) };
                    let first = if k.other == 22 { 1 } else { 0x40 };
                    tx(first, sync, 0x8, access, 2, layout);
                    tx(bs, 0x40, ba, 0x8, layout, 2);
                    if k.other == 15 { global(&list, 1, 1, 0, 0); }
                }
                if k.other == 4 && i % every == 0 {
                    let t = |a: D3D12_RESOURCE_STATES, b: D3D12_RESOURCE_STATES| D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 { Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER { pResource: std::mem::transmute_copy(&rts[0]), Subresource: 0xffffffff, StateBefore: a, StateAfter: b }) } };
                    list.ResourceBarrier(&[t(rt_state, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)]);
                    list.ResourceBarrier(&[t(D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, rt_state)]);
                }
                if k.barrier > 0 && i % k.barrier == 0 {
                    match k.kind {
                        0 => global(&list, 1, 1, 0, 0),
                        1 => global(&list, 0x80, 0x1000, 0x10, 0x80),
                        2 => global(&list, 0x80, 0x800, 0x10, 0x200),
                        3 => global(&list, 0x40, 0x10, 0x8, 0x80),
                        4 => global(&list, 1, 1, 0x10, 0x10 | 0x80),
                        5 => global(&list, 0x80, 0x800 | 0x80, 0x10, 0x200 | 0x80),
                        6 => global(&list, 0x20, 0x20, 0x20, 0x40),
                        7 => global(&list, 1, 0x10, 0, 0),
                        8 => global(&list, 0x1000, 0x1000, 0x10, 0x80),
                        9 => global(&list, 2, 0x80, 0, 0),
                        11 => global(&list, 0x10, 0x10, 0, 0),
                        12 => global(&list, 0x20, 0x10, 0, 0),
                        15 => global(&list, 1, 1, 0x10 | 0x400, 0x10 | 0x80 | 0x400 | 0x800 | 0x200 | 0x1 | 0x2 | 0x4),
                        16 => global(&list, 0x10, 0x80, 0, 0),
                        13 => global(&list, 0x80, 0x80, 0x10, 0x10),
                        14 => global(&list, 0x80, 0x1000 | 0x200, 0x10, 0x80 | 0x800),
                        _ => global(&list, 0x80, 2, 0, 0),
                    }
                }
            }
            list.EndQuery(&qh, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(&qh, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &back, 0);
            go(&list);
            let mut r = std::ptr::null_mut();
            back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 16 }), Some(&mut r)).unwrap();
            let t = std::slice::from_raw_parts(r as *const u64, 2);
            times.push((t[1] - t[0]) as f64 / freq * 1e6);
            back.Unmap(0, None);
        }
        let mut kept = times[2..].to_vec();
        kept.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{:<38} {:>8.3} us a command   (min {:.3}, max {:.3})", k.name, kept[kept.len() / 2] / N as f64, kept[0] / N as f64, kept[kept.len() - 1] / N as f64);
    }
    dev.GetDeviceRemovedReason().expect("device removed");
    let _ = CloseHandle(event);
} }
