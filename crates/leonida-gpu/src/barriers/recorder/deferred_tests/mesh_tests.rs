//! A mesh pipeline taken off its list behind its dispatches (`crate::meshrest`), on a list that writes down its calls and,
//! ignored by default, on every card of the PC.

use super::super::NO_MESH;
use super::super::super::device_copy_source_tests::{buffer, run, wrong_dwords};
use super::*;
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Dxgi::*;

/// A call's name, and the first number behind it (`SetPipelineState`: the pipeline).
fn read(call: &[u8]) -> (String, u64) {
    let end = call.iter().position(|&b| b == 0).unwrap_or(call.len());
    let first = call.get(end + 1..end + 9).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes);
    (String::from_utf8_lossy(&call[..end]).into_owned(), first)
}

/// Whether a call of this name is state a mesh pipeline may stay on the list for. (The two calls that take timestamps are
/// also a query's end and its result: said of neither.)
fn state(name: &str) -> bool {
    matches!(
        name,
        "SetPipelineState" | "IASetPrimitiveTopology" | "IASetIndexBuffer" | "IASetVertexBuffers" | "RSSetViewports"
            | "RSSetScissorRects" | "OMSetBlendFactor" | "OMSetStencilRef" | "OMSetDepthBounds" | "SetMarker" | "BeginEvent"
            | "EndEvent" | "EndQuery" | "ResolveQueryData"
    ) || (name.starts_with("SetComputeRoot") || name.starts_with("SetGraphicsRoot")) && !name.ends_with("Signature")
}

/// Calls drawn at random with runs of mesh dispatches among them, as `crate::draw` makes them: the pipeline bound where it
/// is not the one bound last.
fn with_meshes(r: &Recorder, o: &Objects, meshes: &Objects, seed: u64, calls: u64) {
    let mut d = Draw(seed);
    for _ in 0..calls {
        if d.below(4) > 0 {
            call(r, o, &mut d);
            continue;
        }
        let pipeline: ID3D12PipelineState = meshes.get(d.next());
        // SAFETY: the mock's.
        unsafe {
            r.set_mesh_pipeline(&pipeline);
            for _ in 0..1 + d.below(4) {
                match d.below(6) {
                    0 => r.CopyBufferRegion(&o.get(d.next()), 0, &o.get(d.next()), 0, 64),
                    1 => r.owe(&[global(&mut d)], &[]),
                    2 => {
                        _ = r.raw();
                    }
                    3 => r.OMSetStencilRef(3),
                    _ => {}
                }
                if d.below(3) == 0 {
                    r.before_mesh_indirect();
                    r.ExecuteIndirect(&o.get(1), 1, &o.get(2), 0, None, 0);
                } else {
                    r.DispatchMesh(5, 1, 1);
                }
            }
            // (Every other kind of work has a pipeline of its own.)
            r.SetPipelineState(&o.get(d.next()));
        }
    }
}

/// The list with the plain pipeline gets the calls of the list without it, each piece of work with the pipeline it has
/// there, and nothing but state while a mesh pipeline is on it.
#[test]
fn a_mesh_pipeline_is_on_the_list_for_its_own_dispatches_alone() {
    let (objects, meshes, plain) = (Objects::new(), Objects::new(), Objects::new());
    let rest: ID3D12PipelineState = plain.get(0);
    let mut taken_off = 0;
    for noted in [false, true] {
        for seed in 1..40u64 {
            let mocks = [MockList::new(), MockList::new()];
            for (mock, rest) in mocks.iter().zip([None, Some(rest.clone())]) {
                let mut r = mock.recorder(noted);
                r.rest = rest;
                with_meshes(&r, &objects, &meshes, seed.wrapping_mul(0x9e37_79b9_7f4a_7c15), 300);
                closed(&r);
                r.forget();
            }
            let is_mesh = |p: u64| (0..64).any(|n| meshes.get::<ID3D12PipelineState>(n).as_raw() as u64 == p);
            let [without, with] = mocks.each_ref().map(|mock| {
                let mut on = 0;
                let mut work = Vec::new();
                for call in mock.taken() {
                    let (name, first) = read(&call);
                    if name == "SetPipelineState" {
                        on = first;
                    } else {
                        work.push((name, call, on));
                    }
                }
                work
            });
            assert_eq!(without.len(), with.len(), "seed {seed}, noted {noted}");
            for (at, ((name, had, before), (_, has, now))) in without.iter().zip(&with).enumerate() {
                let what = format!("seed {seed}, noted {noted}, call {at}: {name}");
                assert!(had == has, "{what}: another call");
                if !is_mesh(*before) {
                    assert_eq!(before, now, "{what}: another pipeline");
                } else if name == "DispatchMesh" || name == "ExecuteIndirect" {
                    assert_eq!(before, now, "{what}: without its pipeline");
                } else if !state(name) {
                    assert_eq!(*now, rest.as_raw() as u64, "{what}: behind a mesh pipeline");
                    taken_off += 1;
                }
            }
        }
    }
    assert!(taken_off > 1000, "{taken_off} calls behind a mesh pipeline in all: the test looks at nothing");
}

/// A run of mesh dispatches with state alone between them has one bind, and a list opened again starts with none.
#[test]
fn a_run_of_mesh_dispatches_has_one_bind() {
    let (objects, mock) = (Objects::new(), MockList::new());
    let mut r = mock.recorder(false);
    r.rest = Some(objects.get(0));
    let mesh: ID3D12PipelineState = objects.get(1);
    // SAFETY: the mock's.
    unsafe {
        r.set_mesh_pipeline(&mesh);
        for group in 0..3 {
            r.SetGraphicsRoot32BitConstants(0, 1, (&raw const group).cast(), 0);
            r.DispatchMesh(1, 1, 1);
        }
        r.Dispatch(1, 1, 1);
        r.DispatchMesh(1, 1, 1);
    }
    // (Four mesh dispatches, a dispatch, and the mesh pipeline put on the list twice.)
    use crate::barriers::weight;
    assert_eq!(r.weight(), 4 * weight::MESH + weight::WORK + 2 * weight::MESH_PIPELINE);
    closed(&r);
    let names: Vec<String> = mock.taken().iter().map(|c| read(c).0).filter(|n| !n.starts_with("SetGraphics")).collect();
    let (bind, mesh_work) = ("SetPipelineState", "DispatchMesh");
    assert_eq!(names, [bind, mesh_work, mesh_work, mesh_work, bind, "Dispatch", bind, mesh_work, bind, "Close"]);
    drop(mesh);
    r.forget();
    assert_eq!((r.mesh.load(Ordering::Relaxed), objects.held()), (NO_MESH, 1), "the plain pipeline alone is held");
}

/// On a PC whose card was lost the card notes each program a list goes on with (`crate::standing`): the note is work as
/// any other, and never behind a mesh pipeline.
#[test]
fn a_program_is_noted_behind_no_mesh_pipeline() {
    // Made where they are, and noted for a thread of ours.
    for deferred in [false, true] {
        let (objects, mock) = (Objects::new(), MockList::new());
        let mut r = mock.recorder(deferred);
        r.rest = Some(objects.get(0));
        // SAFETY: the mock's.
        unsafe {
            r.goes_on_with("[mesh 3333333344444444]"); // (No mark yet: not in the list below.)
            r.program_at.store(0x1000, Ordering::Relaxed);
            for n in 1..3 {
                r.goes_on_with("[mesh 1111111122222222]");
                r.set_mesh_pipeline(&objects.get(n));
                r.DispatchMesh(1, 1, 1);
            }
        }
        closed(&r);
        let names: Vec<String> = mock.taken().iter().map(|c| read(c).0).collect();
        let (bind, mesh_work, note) = ("SetPipelineState", "DispatchMesh", "WriteBufferImmediate");
        assert_eq!(names, [note, bind, mesh_work, bind, note, bind, mesh_work, bind, "Close"], "deferred {deferred}");
        r.forget();
    }
}

// ---- on the cards of the PC ----

const MESH: &str = "struct V { float4 at : SV_Position; };
[outputtopology(\"triangle\")] [numthreads(1, 1, 1)]
void main(out vertices V v[3], out indices uint3 t[1]) {
    SetMeshOutputCounts(3, 1);
    v[0].at = float4(-1, 1, 0, 1); v[1].at = float4(3, 1, 0, 1); v[2].at = float4(-1, -3, 0, 1);
    t[0] = uint3(0, 1, 2);
}";
const PIXELS: &str = "RWByteAddressBuffer counters : register(u0);
cbuffer Pair : register(b0) { uint slot; };
void main(float4 at : SV_Position) { uint before; counters.InterlockedAdd(slot * 4, 1, before); }";

/// `source` compiled by the Windows SDK's `dxc.exe` (or the one `DXC` names).
pub(super) fn dxc(source: &str, target: &str) -> Vec<u8> {
    let dxc = std::env::var_os("DXC").map(std::path::PathBuf::from).or_else(|| {
        let kits = std::path::Path::new(&std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
        let found = std::fs::read_dir(kits).ok()?.filter_map(|e| Some(e.ok()?.path().join("x64/dxc.exe")));
        found.filter(|p| p.is_file()).max()
    });
    let name = |end: &str| std::env::temp_dir().join(format!("leonida-meshrest-{}-{target}.{end}", std::process::id()));
    let (from, to) = (name("hlsl"), name("dxil"));
    std::fs::write(&from, source).expect("the shader is written");
    let dxc = dxc.expect("dxc.exe of a Windows SDK, or the DXC variable");
    let out = std::process::Command::new(dxc).args(["-T", target, "-Fo"]).arg(&to).arg(&from).output().expect("dxc.exe runs");
    let code = std::fs::read(&to);
    _ = std::fs::remove_file(&from);
    _ = std::fs::remove_file(&to);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    code.expect("the shader")
}

/// Every hardware adapter of the PC: its name, its vendor id and its device.
pub(crate) fn cards() -> Vec<(String, u32, ID3D12Device)> {
    // SAFETY: plain DXGI and D3D12 calls with valid out pointers.
    unsafe {
        let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
        (0..)
            .map_while(|i| dxgi.EnumAdapters1(i).ok())
            .filter_map(|adapter| {
                let desc = adapter.GetDesc1().ok()?;
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    return None;
                }
                let mut device: Option<ID3D12Device> = None;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
                let name = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned();
                Some((format!("{name} ({:#06x}:{:#06x})", desc.VendorId, desc.DeviceId), desc.VendorId, device?))
            })
            .collect()
    }
}

#[repr(C, align(8))]
struct Sub<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);

pub(super) fn mesh_pipeline(device: &ID3D12Device, root: &ID3D12RootSignature, mesh: &[u8], pixels: &[u8]) -> ID3D12PipelineState {
    #[repr(C)]
    struct Stream {
        root: Sub<*mut c_void>,
        mesh: Sub<D3D12_SHADER_BYTECODE>,
        pixels: Sub<D3D12_SHADER_BYTECODE>,
        rasterizer: Sub<D3D12_RASTERIZER_DESC>,
    }
    let code = |c: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: c.as_ptr().cast(), BytecodeLength: c.len() };
    let mut stream = Stream {
        root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
        mesh: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, code(mesh)),
        pixels: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, code(pixels)),
        rasterizer: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER,
            D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
        ),
    };
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: size_of::<Stream>(),
        pPipelineStateSubobjectStream: (&raw mut stream).cast(),
    };
    let device2: ID3D12Device2 = device.cast().expect("a device with pipeline streams");
    // SAFETY: the stream borrows live objects and bytes through the call.
    unsafe { device2.CreatePipelineState(&desc) }.expect("a mesh pipeline")
}

/// On every card with mesh shaders: lists of mesh dispatches, one in three indirect, each followed by a barrier and a copy
/// of what its pixels counted, and a dispatch now and then. With the mesh pipeline taken off behind each run and without,
/// recorded here and by a thread of ours, the copies hold every pixel, and the device stays.
#[test]
#[ignore = "requires D3D12 mesh shaders and dxc.exe (device test)"]
fn cards_run_mesh_dispatches_with_the_plain_pipeline_between_them() {
    const PAIRS: u32 = 512;
    const LISTS: u32 = 8;
    const SIDE: u32 = 32;
    let (mesh, pixels) = (dxc(MESH, "ms_6_5"), dxc(PIXELS, "ps_6_0"));
    let clear = "RWByteAddressBuffer counters : register(u0); [numthreads(1, 1, 1)] void main() { counters.Store(0, 0); }";
    let mut ran = Vec::new();
    for (name, _, device) in cards() {
        let mut o7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        let mut o12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
        // SAFETY: plain queries into our own structures.
        unsafe {
            _ = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, (&raw mut o7).cast(), size_of_val(&o7) as u32);
            _ = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut o12).cast(), size_of_val(&o12) as u32);
        }
        let barycentrics = crate::host::barycentrics_supported(&device);
        eprintln!("{name}: SV_Barycentrics {barycentrics:?}, which the title's pixel programs need and this test does not");
        if o7.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED || !o12.EnhancedBarriersSupported.as_bool() {
            eprintln!("{name}: mesh shader tier {}, enhanced barriers {}", o7.MeshShaderTier.0, o12.EnhancedBarriersSupported.0);
            continue;
        }
        let root = crate::host::root_signature_from_params(
            &device,
            &[
                crate::host::root_param_constants(0, 1),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            ],
        )
        .expect("a root signature");
        let drawn = mesh_pipeline(&device, &root, &mesh, &pixels);
        let code = super::super::super::device_copy_source_tests::shader(clear, windows::core::s!("cs_5_1"));
        let clears = super::super::super::device_copy_source_tests::compute_pipeline(&device, &root, &code);
        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let mut signature: Option<ID3D12CommandSignature> = None;
        // SAFETY: a valid description and out pointer.
        unsafe { device.CreateCommandSignature(&desc, None, &mut signature) }.expect("a command signature");
        let signature = signature.expect("a command signature");
        let args = buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: an upload buffer, mapped for this write alone.
        unsafe {
            let mut data = std::ptr::null_mut();
            args.Map(0, None, Some(&mut data)).expect("the arguments map");
            data.cast::<[u32; 3]>().write([1, 1, 1]);
            args.Unmap(0, None);
        }
        let plain = crate::meshrest::make(&device).expect("the plain pipeline");
        for (rest, noted) in [(false, false), (true, false), (true, true)] {
            let n = u64::from(PAIRS * LISTS);
            let common = |size| buffer(&device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_COMMON);
            let (counters, copies, other) = (common(n * 4), common(n * 4), common(256));
            let since = std::time::Instant::now();
            run(&device, LISTS, |l, list, list7| {
                let mut r = Recorder::new(list.clone(), list7.clone());
                r.rest = rest.then(|| plain.clone());
                if noted {
                    r.defer_always();
                    r.opened();
                }
                // SAFETY: an open list; live objects, held through the run.
                unsafe {
                    r.SetGraphicsRootSignature(&root);
                    r.SetComputeRootSignature(&root);
                    r.SetGraphicsRootUnorderedAccessView(1, counters.GetGPUVirtualAddress());
                    r.SetComputeRootUnorderedAccessView(1, other.GetGPUVirtualAddress());
                    r.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    r.RSSetViewports(&[D3D12_VIEWPORT { Width: SIDE as f32, Height: SIDE as f32, MaxDepth: 1.0, ..Default::default() }]);
                    r.RSSetScissorRects(&[RECT { left: 0, top: 0, right: SIDE as i32, bottom: SIDE as i32 }]);
                    let mut bound = false;
                    for p in 0..PAIRS {
                        let slot = l * PAIRS + p;
                        if !bound {
                            r.set_mesh_pipeline(&drawn);
                            bound = true;
                        }
                        r.SetGraphicsRoot32BitConstants(0, 1, (&raw const slot).cast(), 0);
                        if p % 3 == 0 {
                            r.before_mesh_indirect();
                            r.ExecuteIndirect(&signature, 1, &args, 0, None, 0);
                        } else {
                            r.DispatchMesh(1, 1, 1);
                        }
                        r.barrier(&[super::super::super::FULL], &[]);
                        let at = u64::from(slot) * 4;
                        r.CopyBufferRegion(&copies, at, &counters, at, 4);
                        if p % 5 == 0 {
                            r.SetPipelineState(&clears);
                            r.Dispatch(1, 1, 1);
                            bound = false;
                        }
                    }
                }
                r.settle();
                r.leave_mesh();
                r.finished();
            });
            let wrong = wrong_dwords(&device, &copies, n, SIDE * SIDE);
            eprintln!("{name}: plain pipeline {rest}, noted {noted}: {wrong} of {n} copies wrong, {} ms", since.elapsed().as_millis());
            assert_eq!(wrong, 0, "{name}: plain pipeline {rest}, noted {noted}");
        }
        ran.push(name);
    }
    assert!(!ran.is_empty(), "no card with mesh shaders and enhanced barriers");
}

/// What a list took of its memory: each command by its kind, from the list's opening on, on every card, for the report of a
/// lost one says it. A list is cut by it on Intel's alone.
#[test]
fn a_list_knows_its_weight_on_every_card() {
    use crate::barriers::weight;
    let (objects, buffers, mock) = (Objects::new(), Objects::new(), MockList::new());
    let (to, mesh): (ID3D12Resource, ID3D12PipelineState) = (buffers.get(0), objects.get(1));
    for noted in [false, true] {
        for rests in [false, true] {
            let mut r = mock.recorder(noted);
            r.rest = rests.then(|| objects.get(0));
            // SAFETY: the mock's.
            unsafe {
                r.CopyBufferRegion(&to, 0, &to, 256, 256);
                r.CopyResource(&to, &to);
                r.DrawInstanced(3, 1, 0, 0);
                r.SetGraphicsRoot32BitConstants(0, 1, (&raw const noted).cast(), 0);
                r.set_mesh_pipeline(&mesh);
                r.DispatchMesh(1, 1, 1);
                r.before_mesh_indirect();
                r.ExecuteIndirect(&objects.get(2), 1, &to, 0, None, 0);
            }
            r.weighs(weight::BUILD);
            let all = 2 * weight::COPY + weight::WORK + weight::BUILD + weight::MESH_PIPELINE + 2 * weight::mesh();
            assert_eq!((r.weight(), r.is_weighed()), (all, rests), "noted {noted}");
            closed(&r);
            // (Closed, as it is while the card has it.)
            assert_eq!(r.said(), format!("{}at least {all} units long, ", r.stood()), "noted {noted}, rests {rests}");
            r.opened();
            assert_eq!(r.weight(), 0);
            closed(&r);
            r.forget();
        }
    }
    drop(mock.taken());
}

/// A mesh dispatch takes the same room whoever says its sizes, the processor or the card; a compute dispatch read by the card stays a plain one.
#[test]
fn a_mesh_dispatch_the_card_reads_weighs_as_much_as_a_direct_one() {
    use crate::barriers::weight;
    let (objects, mock) = (Objects::new(), MockList::new());
    for noted in [false, true] {
        let mut r = mock.recorder(noted);
        r.rest = Some(objects.get(0));
        let since = |r: &Recorder, before: &mut u32| {
            let more = r.weight() - *before;
            *before = r.weight();
            more
        };
        let mut before = 0;
        // SAFETY: the mock's.
        unsafe {
            r.set_mesh_pipeline(&objects.get(1));
            assert_eq!(since(&r, &mut before), weight::MESH_PIPELINE);
            r.DispatchMesh(5, 1, 1);
            let direct = since(&r, &mut before);
            assert_eq!(direct, weight::mesh());
            r.before_mesh_indirect();
            r.ExecuteIndirect(&objects.get(2), 1, &objects.get(3), 0, None, 0);
            assert_eq!(since(&r, &mut before), direct, "noted {noted}");
            r.SetPipelineState(&objects.get(4));
            since(&r, &mut before);
            r.ExecuteIndirect(&objects.get(2), 1, &objects.get(3), 0, None, 0);
            assert_eq!(since(&r, &mut before), weight::WORK, "noted {noted}");
        }
        closed(&r);
        r.forget();
    }
    drop(mock.taken());
}

#[test]
fn the_weight_of_a_mesh_dispatch_can_be_what_it_was() {
    use crate::barriers::weight::{MESH, mesh_for};
    let says = [None, Some("4"), Some(" 8 "), Some("0"), Some("99"), Some("x")];
    assert_eq!(says.map(mesh_for), [MESH, 4, 8, MESH, MESH, MESH]);
}

/// The driver keeps room for all an indirect call may ask for: at least what was measured, in units of 256 bytes.
#[test]
fn a_call_that_may_ask_for_more_weighs_more() {
    use crate::barriers::weight::{MESH, WORK, further};
    assert_eq!([further(false, 0), further(false, 1), further(true, 1)], [0; 3]);
    assert!((WORK + further(false, 64)) * 256 >= 14_700);
    assert!((MESH + further(true, 64)) * 256 >= 3_120);
    assert!((MESH + further(true, 1024)) * 256 >= 32_768);
    assert_eq!(further(false, u32::MAX), u32::MAX - 1);
}
