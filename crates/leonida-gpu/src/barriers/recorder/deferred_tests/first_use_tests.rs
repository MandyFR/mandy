//! Where a card's driver spends the time a new pipeline's first use takes: `crate::pipeline::first_bind` and
//! `crate::pipeline::apart` rest on the guess that it finishes a pipeline when it is first set, not at the first draw.
//! Ignored by default: to be run on a card nothing else works on.

use super::super::super::device_copy_source_tests::buffer;
use super::mesh_tests::{cards, dxc, mesh_pipeline};
use super::*;
use std::time::Instant;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;

/// Long enough for its compile to be seen, and of no other run: `n` stands in it as a number.
fn mesh(n: u32) -> String {
    format!(
        "struct V {{ float4 at : SV_Position; float4 a : A; float4 b : B; }};
cbuffer Of : register(b0) {{ uint slot; }};
[outputtopology(\"triangle\")] [numthreads(32, 1, 1)]
void main(uint i : SV_GroupIndex, out vertices V v[32], out indices uint3 t[30]) {{
    SetMeshOutputCounts(32, 30);
    float4 x = float4(i, slot, {n}u, 1) * 0.001;
    [loop] for (uint k = 0; k < 4 + (slot & 1); k++) x = sin(x.yzwx * 1.7 + k) + cos(x.wxyz * {n}.0e-9);
    v[i].at = float4(x.xy * 0.1, 0.5, 1); v[i].a = x; v[i].b = x * x + {n}.0e-9;
    if (i < 30) t[i] = uint3(i, i + 1, i + 2);
}}"
    )
}

fn vertices(n: u32) -> String {
    format!(
        "struct V {{ float4 at : SV_Position; float4 a : A; float4 b : B; }};
cbuffer Of : register(b0) {{ uint slot; }};
V main(uint i : SV_VertexID) {{
    float4 x = float4(i, slot, {n}u, 1) * 0.001;
    [loop] for (uint k = 0; k < 4 + (slot & 1); k++) x = sin(x.yzwx * 1.7 + k) + cos(x.wxyz * {n}.0e-9);
    V v; v.at = float4(x.xy * 0.1, 0.5, 1); v.a = x; v.b = x * x + {n}.0e-9;
    return v;
}}"
    )
}

fn pixels(n: u32) -> String {
    format!(
        "struct V {{ float4 at : SV_Position; float4 a : A; float4 b : B; }};
RWByteAddressBuffer counters : register(u0);
void main(V v) {{
    float4 x = v.a + {n}.0e-9;
    [unroll] for (uint k = 0; k < 24; k++) x = normalize(x.yzwx * v.b + sin(x.wxyz + k * {n}.0e-9)) + ddx(x) * 0.1;
    if (x.x > 0.2) discard;
    uint before; counters.InterlockedAdd(0, asuint(x.y) & 1, before);
}}"
    )
}

fn vertex_pipeline(device: &ID3D12Device, root: &ID3D12RootSignature, vertices: &[u8], pixels: &[u8]) -> ID3D12PipelineState {
    let code = |c: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: c.as_ptr().cast(), BytecodeLength: c.len() };
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        VS: code(vertices),
        PS: code(pixels),
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        ..Default::default()
    };
    desc.SampleDesc.Count = 1;
    // SAFETY: the description borrows the root signature and lets it go again below.
    unsafe {
        desc.pRootSignature = std::mem::ManuallyDrop::new(Some(root.clone()));
        let made = device.CreateGraphicsPipelineState(&desc);
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        made.expect("a pipeline")
    }
}

/// What a list does with the pipeline it sets.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    None,
    /// A dispatch of no group, or a draw of no vertex and no instance.
    Empty,
    Drawn,
}

const STEPS: [&str; 5] = ["SetPipelineState", "state behind it", "the draw", "Close", "ExecuteCommandLists"];

/// Middle and largest of `times`, in microseconds.
fn told(times: &[f64]) -> String {
    let mut times = times.to_vec();
    times.sort_by(f64::total_cmp);
    format!("{:>8.1} {:>9.1}", times[times.len() / 2], times[times.len() - 1])
}

/// Pipelines no cache can know. A third of them are set and drawn in one list; a third are set in a list without a draw, and
/// a third with an empty one, and these are drawn in the next. The time of each call then, once more at once, and
/// again when others were drawn meanwhile. Where a step costs more than when others were drawn meanwhile, the driver does
/// something there for a pipeline's first use, as far as time can tell.
#[test]
#[ignore = "requires D3D12 mesh shaders and dxc.exe (device test); alone on the card"]
fn where_a_pipelines_first_use_takes_its_time() {
    const PIPELINES: u32 = 120;
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u32 & 0x00ff_ffff;
    let first = |meshes: bool, n| if meshes { dxc(&mesh(n), "ms_6_5") } else { dxc(&vertices(n), "vs_6_0") };
    let programs = [true, false].map(|meshes| {
        let from = run + if meshes { 0 } else { PIPELINES };
        (0..PIPELINES).map(|p| (first(meshes, from + p), dxc(&pixels(from + p), "ps_6_0"))).collect::<Vec<_>>()
    });
    let mut ran = 0;
    for (name, vendor, device) in cards() {
        let mut o7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        // SAFETY: a plain query into our own structure.
        _ = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, (&raw mut o7).cast(), size_of_val(&o7) as u32) };
        if o7.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED {
            eprintln!("{name}: no mesh shaders");
            continue;
        }
        let root = crate::host::root_signature_from_params(
            &device,
            &[crate::host::root_param_constants(0, 1), crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)],
        )
        .expect("a root signature");
        let counters = buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        // SAFETY: plain creations.
        let (queue, allocator, fence) = unsafe {
            let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&desc).expect("a queue");
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            (queue, allocator, fence)
        };
        // SAFETY: as above.
        let list: ID3D12GraphicsCommandList6 =
            unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None) }.expect("a list with mesh dispatches");
        // SAFETY: an open list.
        unsafe { list.Close() }.expect("closes");
        let mut sent = 0;
        // One list with the pipeline and its work; each step's time in microseconds.
        let mut once = |pipeline: &ID3D12PipelineState, meshes: bool, work: Work| {
            let mut times = [0.0; 5];
            // SAFETY: a closed list whose last run is over; live objects, held through the run.
            unsafe {
                allocator.Reset().expect("the allocator is free");
                list.Reset(&allocator, None).expect("the list opens");
                list.SetGraphicsRootSignature(&root);
                let mut at = Instant::now();
                let mut step = |n: usize| {
                    times[n] = at.elapsed().as_secs_f64() * 1e6;
                    at = Instant::now();
                };
                list.SetPipelineState(pipeline);
                step(0);
                list.SetGraphicsRoot32BitConstant(0, 1, 0);
                list.SetGraphicsRootUnorderedAccessView(1, counters.GetGPUVirtualAddress());
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                list.RSSetViewports(&[D3D12_VIEWPORT { Width: 32.0, Height: 32.0, MaxDepth: 1.0, ..Default::default() }]);
                list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: 32, bottom: 32 }]);
                step(1);
                let n = u32::from(work == Work::Drawn);
                match work {
                    Work::None => {}
                    _ if meshes => list.DispatchMesh(n, 1, 1),
                    _ => list.DrawInstanced(3 * n, n, 0, 0),
                }
                step(2);
                list.Close().expect("the list closes");
                step(3);
                queue.ExecuteCommandLists(&[Some(list.cast().expect("a list"))]);
                step(4);
                sent += 1;
                queue.Signal(&fence, sent).expect("signals");
                fence.SetEventOnCompletion(sent, Default::default()).expect("the card is done");
                device.GetDeviceRemovedReason().expect("the card stays");
            }
            times
        };
        for (meshes, programs) in [true, false].into_iter().zip(&programs) {
            let make = if meshes { mesh_pipeline } else { vertex_pipeline };
            let mut made = Vec::new();
            let pipelines: Vec<_> = programs
                .iter()
                .map(|(first, pixels)| {
                    let at = Instant::now();
                    let pipeline = make(&device, &root, first, pixels);
                    made.push(at.elapsed().as_secs_f64() * 1e6);
                    pipeline
                })
                .collect();
            let columns = ["set and drawn", "set ahead", "drawn behind", "empty draw ahead", "drawn behind", "once more", "later again"];
            let mut runs: [Vec<[f64; 5]>; 7] = Default::default();
            for (n, pipeline) in pipelines.iter().enumerate() {
                match n % 3 {
                    0 => runs[0].push(once(pipeline, meshes, Work::Drawn)),
                    1 => {
                        runs[1].push(once(pipeline, meshes, Work::None));
                        runs[2].push(once(pipeline, meshes, Work::Drawn));
                    }
                    _ => {
                        runs[3].push(once(pipeline, meshes, Work::Empty));
                        runs[4].push(once(pipeline, meshes, Work::Drawn));
                    }
                }
                runs[5].push(once(pipeline, meshes, Work::Drawn));
            }
            runs[6] = pipelines.iter().map(|pipeline| once(pipeline, meshes, Work::Drawn)).collect();
            let what = if meshes { "mesh" } else { "vertex" };
            eprintln!("{name} ({vendor:#06x}): {PIPELINES} new {what} pipelines, making one {} us (middle, largest)", told(&made));
            eprintln!("{:<20}{}", "us: middle, largest", columns.map(|c| format!("{c:>19}")).concat());
            for (n, step) in STEPS.iter().enumerate() {
                let of = |runs: &Vec<[f64; 5]>| format!(" {}", told(&runs.iter().map(|r| r[n]).collect::<Vec<_>>()));
                eprintln!("{step:<20}{}", runs.each_ref().map(of).concat());
            }
        }
        ran += 1;
    }
    assert!(ran > 0, "no card with mesh shaders");
}
