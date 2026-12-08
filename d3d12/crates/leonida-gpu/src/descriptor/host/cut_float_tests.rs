//! Buffer views as the model makes them (its `buffer_srv_on` and `buffer_uav`): one whose elements run past its buffer
//! is cut to the buffer (`elements_inside`), and a typed shader view of a typeless format of 32-bit channels is made in
//! its float format (`typeless_as_float`). The tests of a making run alone in a child process of their own
//! (`crate::shadow::alone`), over a host copy of title memory of the test's (the event memory off) or over a fed heap of
//! the test's (on, `crate::heapfeed::fed_alone`).

use windows::core::{Interface, s};

use super::fed_grid_tests::{K64, PART, WIDTH, alone, descriptor, slots, srv, typed};
use super::*;

/// DXGI formats (`DXGI_FORMAT`).
const R32_FLOAT: u32 = 41;

/// A host copy of `PART` bytes of title memory of the test's, the event memory off (`crate::shadow::register`), and the
/// copy found by the title buffer of [`WIDTH`] bytes at `PART - WIDTH`: that buffer's address and the copy.
fn copy_of_title_memory() -> (u64, std::sync::Arc<crate::shadow::Shadow>) {
    let memory: &'static [u8] = vec![0u8; (PART + K64) as usize].leak();
    let start = (memory.as_ptr() as u64).next_multiple_of(K64);
    crate::shadow::register(start as usize, start, PART);
    let base = start + PART - WIDTH;
    (base, crate::shadow::find(base, WIDTH).expect("a host copy"))
}

/// The model's count of a view's elements inside its buffer: as it is when they all are, cut to the whole elements
/// inside when they run past its end, as it is when none is (the view is then refused, as before).
#[test]
fn elements_past_a_buffers_end_are_cut_to_it_and_a_view_with_none_inside_keeps_its_count() {
    assert_eq!(elements_inside(2, 10, 4, 64), 10, "all inside: as it is");
    assert_eq!(elements_inside(10, 10, 4, 64), 6, "cut to the 16 elements of 64 bytes");
    assert_eq!(elements_inside(0, 10, 12, 100), 8, "whole elements only");
    assert_eq!(elements_inside(16, 10, 4, 64), 10, "none inside: as it is");
    assert_eq!(elements_inside(20, 10, 4, 64), 10, "from past the end: as it is");
    assert_eq!(elements_inside(0, 10, 4, 1 << 40), 10, "more room than a count holds: as it is");
}

/// A typed shader view whose elements run past the end of its host copy (the console lets a view reach past its
/// buffer, the host refuses one) is made with its elements cut to the copy, as the model's: here 16 elements of 4
/// bytes past it. One that ends inside keeps its count. With the event memory off too: the model cuts every view so.
/// Red before: it was refused and left null.
#[test]
fn a_typed_view_past_its_copys_end_is_made_cut_to_the_copy() {
    if !alone("descriptor::host::cut_float_tests::a_typed_view_past_its_copys_end_is_made_cut_to_the_copy", false) {
        return;
    }
    let Some(host) = host() else {
        return; // no host GPU
    };
    let (base, copy) = copy_of_title_memory();
    let offset = copy.offset(base);
    let inside = ((copy.width() - offset) / 4) as u32;
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let by_hand = |count: u32| {
        // SAFETY: a live buffer and a slot of the test's.
        unsafe {
            host.device.CreateShaderResourceView(
                &copy.buffer,
                Some(&srv(DXGI_FORMAT_R32_FLOAT, offset / 4, count, D3D12_BUFFER_SRV_FLAG_NONE)),
                at(1),
            )
        };
        descriptor(at(1).ptr, step)
    };
    let made = make(&typed(false, base, R32_FLOAT, 0, inside + 16), at(0), None);
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == copy.buffer.as_raw()), "made on the copy: {made:?}");
    assert_eq!(descriptor(at(0).ptr, step), by_hand(inside), "cut to the copy's end");
    let made = make(&typed(false, base, R32_FLOAT, 0, 16), at(0), None);
    assert!(made.is_some(), "made");
    assert_eq!(descriptor(at(0).ptr, step), by_hand(16), "inside: as it is");
}

/// Over the fed heap, a typed shader view and a typed unordered view whose elements run past the copy's end are made
/// cut to it, as the model's (`buffer_srv_on`, `buffer_uav`). Red before: both were refused and left null.
#[test]
fn shader_and_unordered_views_past_the_fed_heaps_end_are_made_cut_to_it() {
    if !alone("descriptor::host::cut_float_tests::shader_and_unordered_views_past_the_fed_heaps_end_are_made_cut_to_it", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    let base = start + PART - WIDTH;
    let (first, inside) = ((PART - WIDTH) / 4, (WIDTH / 4) as u32);
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let made = make(&typed(false, base, R32_FLOAT, 0, inside + 16), at(0), None);
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == fed.buffer.as_raw()), "made on the copy: {made:?}");
    // SAFETY: a live buffer and a slot of the test's.
    unsafe {
        host.device.CreateShaderResourceView(
            &fed.buffer,
            Some(&srv(DXGI_FORMAT_R32_FLOAT, first, inside, D3D12_BUFFER_SRV_FLAG_NONE)),
            at(1),
        )
    };
    assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "the shader view cut to the copy's end");
    let made = make(&typed(true, base, R32_FLOAT, 0, inside + 16), at(0), None);
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == fed.buffer.as_raw()), "made on the copy: {made:?}");
    let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_FLOAT,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV { FirstElement: first, NumElements: inside, ..Default::default() },
        },
    };
    // SAFETY: a live buffer and a slot of the test's.
    unsafe { host.device.CreateUnorderedAccessView(&fed.buffer, None::<&ID3D12Resource>, Some(&uav), at(1)) };
    assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "the unordered view cut to the copy's end");
}

/// A structured unordered view made raw (`raw_window`: it begins on 16 bytes) whose dwords all lie in its copy keeps
/// them all: its cut counts dwords, as the model's (`buffer_uav`), not elements of its stride. Here 16 elements of 16
/// bytes from 64 bytes below a quarter of the fed heap's copy: 64 dwords, of which a count in elements of 16 bytes
/// would keep 16. (A shader view's element is read after its window, so its cut counts dwords either way.)
#[test]
fn a_structured_unordered_view_made_raw_inside_its_copy_keeps_all_its_dwords() {
    if !alone("descriptor::host::cut_float_tests::a_structured_unordered_view_made_raw_inside_its_copy_keeps_all_its_dwords", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    // SAFETY: a live buffer.
    let width = unsafe { fed.buffer.GetDesc() }.Width;
    let offset = width / 4 - 64;
    let base = start + offset;
    assert_eq!(fed.offset(base), offset);
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    // No format, 16 elements of 16 bytes.
    let mut view = typed(true, base, 0, 0, 16);
    if let View::Placed(_, _, desc) = &mut view {
        desc[5] = 16;
    }
    let made = make(&view, at(0), None);
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == fed.buffer.as_raw()), "made on the copy: {made:?}");
    let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV { FirstElement: offset / 4, NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
        },
    };
    // SAFETY: a live buffer and a slot of the test's.
    unsafe { host.device.CreateUnorderedAccessView(&fed.buffer, None::<&ID3D12Resource>, Some(&uav), at(1)) };
    assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "raw, all 64 dwords");
}

/// The model's float format of a typeless typed view: the float format of each typeless format of 32-bit channels
/// (R32G32B32A32, R32G32B32, R32G32, R32), and none for any other format (narrower typeless ones, typed ones, none).
#[test]
fn the_typeless_formats_of_32_bit_channels_have_a_float_view_and_no_other_format_has() {
    let float = |f: i32| typeless_as_float(DXGI_FORMAT(f)).map(|f| f.0);
    assert_eq!([1, 5, 15, 39].map(float), [Some(2), Some(6), Some(16), Some(41)]);
    for other in [0, 2, 3, 6, 9, 23, 27, 33, 41, 42, 53] {
        assert_eq!(float(other), None, "format {other}");
    }
}

/// A typed shader view of a typeless format of 32-bit channels is made in its float format, as the model's: the host
/// takes no typeless typed view, translated programs read every typed buffer as float, and a load of 32-bit channels
/// converts nothing, so the program reads the title's bits. With the event memory off too: the model makes every such
/// view so. Red before: each was refused and left null (it read zeros).
#[test]
fn typed_shader_views_of_typeless_32_bit_formats_are_made_as_float() {
    if !alone("descriptor::host::cut_float_tests::typed_shader_views_of_typeless_32_bit_formats_are_made_as_float", false) {
        return;
    }
    let Some(host) = host() else {
        return; // no host GPU
    };
    let (base, copy) = copy_of_title_memory();
    // (On an element of each: 258,048 bytes into the copy is a multiple of 16 and of 12.)
    let offset = copy.offset(base);
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    // Typeless, float, bytes of an element.
    for (typeless, float, bytes) in [(1, 2, 16), (5, 6, 12), (15, 16, 8), (39, 41, 4)] {
        let made = make(&typed(false, base, typeless, 0, 16), at(0), None);
        assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == copy.buffer.as_raw()), "format {typeless} made: {made:?}");
        // SAFETY: a live buffer and a slot of the test's.
        unsafe {
            host.device.CreateShaderResourceView(
                &copy.buffer,
                Some(&srv(DXGI_FORMAT(float), offset / bytes, 16, D3D12_BUFFER_SRV_FLAG_NONE)),
                at(1),
            )
        };
        assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "format {typeless} made as {float}");
    }
}

/// Bits a typeless buffer may hold that are not plain floats: small integers (float denormals), NaNs with payloads, a
/// signalling NaN, infinities, signed zero, and a few others.
const BITS: [u32; 24] = [
    0x0000_0001, 0x0000_0002, 0x0000_0005, 0x0000_00FF, 0x0000_1234, 0x007F_FFFF, 0x8000_0001, 0x807F_FFFF,
    0x7FC0_0001, 0x7F80_0001, 0xFF80_0001, 0x7FFF_FFFF, 0xFFFF_FFFF, 0x7F80_0000, 0xFF80_0000, 0x8000_0000,
    0x3F80_0000, 0x0080_0000, 0x0000_0000, 0xDEAD_BEEF, 0x1234_5678, 0x0000_FFFF, 0x0001_0000, 0x7FBF_FFFF,
];

/// End to end on the card: a dispatch that reads the same 96 bytes through the views of each typeless format of 32-bit
/// channels made as float (`typeless_as_float`) gets the stored bits back exactly, denormals and NaNs included, through
/// each of the four, as the float views' rule says (a load of 32-bit channels converts nothing). Over the fed heap,
/// whose card buffer a copy writes before the dispatch. The program is compiled by the system's compiler
/// (`crate::host::compile`, `cs_5_1`), not translated: what a translated program's load does is not tested here.
#[test]
fn a_dispatch_reads_every_bit_through_typeless_views_made_as_float() {
    const PROGRAM: &str = r#"
#define RS "DescriptorTable(SRV(t0, numDescriptors = 4)), DescriptorTable(UAV(u0))"
Buffer<float4> v0 : register(t0);
Buffer<float4> v1 : register(t1);
Buffer<float4> v2 : register(t2);
Buffer<float4> v3 : register(t3);
RWByteAddressBuffer result : register(u0);
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void main() {
    uint i;
    for (i = 0; i < 6; i++) result.Store4(i * 16, asuint(v0.Load(i)));
    for (i = 0; i < 8; i++) result.Store3(96 + i * 12, asuint(v1.Load(i).xyz));
    for (i = 0; i < 12; i++) result.Store2(192 + i * 8, asuint(v2.Load(i).xy));
    for (i = 0; i < 24; i++) result.Store(288 + i * 4, asuint(v3.Load(i).x));
}
"#;
    if !alone("descriptor::host::cut_float_tests::a_dispatch_reads_every_bit_through_typeless_views_made_as_float", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    // 49,152 bytes into the copy: on an element of 16, 12, 8 and 4 bytes.
    const AT: u64 = 49_152;
    let (upload, data) = host.shared_buffer(256).expect("an upload buffer");
    let (out, result) = host.shared_buffer(512).expect("a result buffer");
    // SAFETY: mapped buffers of 256 and 512 bytes.
    unsafe {
        data.cast::<[u32; 24]>().write(BITS);
        result.cast::<[u32; 96]>().write([0xA5A5_A5A5; 96]);
    }
    let list = host.new_list().expect("a host list");
    // SAFETY: live buffers, inside both.
    unsafe { list.list.CopyBufferRegion(&fed.buffer, AT, &upload, 0, 96) };
    list.close();
    host.execute(&[&list]);
    let (heap, cpu, gpu, step) = slots(true, 5);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    // R32G32B32A32, R32G32B32, R32G32 and R32 typeless: the 96 bytes each.
    for (i, (typeless, count)) in [(1u32, 6u32), (5, 8), (15, 12), (39, 24)].into_iter().enumerate() {
        let made = make(&typed(false, start + AT, typeless, 0, count), at(i), None);
        assert!(made.is_some(), "format {typeless} made");
    }
    let raw_out = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV { FirstElement: 0, NumElements: 128, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
        },
    };
    let code = crate::host::compile(PROGRAM, s!("main"), s!("cs_5_1")).expect("the program");
    // SAFETY: live objects; the code holds its root signature and lives through the pipeline's creation.
    unsafe {
        host.device.CreateUnorderedAccessView(&out, None::<&ID3D12Resource>, Some(&raw_out), at(4));
        let root: ID3D12RootSignature = host.device.CreateRootSignature(0, &code).expect("the root signature");
        let pipeline: ID3D12PipelineState = host
            .device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
            .expect("the pipeline");
        let list = host.new_list().expect("a host list");
        list.list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.list.SetComputeRootSignature(&root);
        list.list.SetPipelineState(&pipeline);
        list.list.SetComputeRootDescriptorTable(0, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu });
        list.list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu + 4 * step as u64 });
        list.list.Dispatch(1, 1, 1);
        list.close();
        host.execute(&[&list]);
        host.device.GetDeviceRemovedReason().expect("the device ran the dispatch");
    }
    // SAFETY: the mapped result, written by the dispatch that has run.
    let got = unsafe { result.cast::<[u32; 96]>().read_volatile() };
    let mut changed = Vec::new();
    for (view, name) in ["R32G32B32A32", "R32G32B32", "R32G32", "R32"].into_iter().enumerate() {
        for (i, &want) in BITS.iter().enumerate() {
            let have = got[view * 24 + i];
            if have != want {
                changed.push(format!("{name}[{i}] {want:#010x} -> {have:#010x}"));
            }
        }
    }
    assert!(changed.is_empty(), "bits changed through the float views: {changed:?}");
}

/// Only typed shader views of the typeless formats of 32-bit channels change: a typed view of another format keeps it
/// (R32G32B32A32_UINT), the narrower typeless formats (R16G16, R8G8B8A8) stay null as in the model, a typed unordered
/// view of a typeless format stays null (the model makes none in float), and a raw view stays raw. A guard, green before
/// and after; over the fed heap, whose copy unordered views can be made on.
#[test]
fn other_formats_keep_theirs_and_other_typeless_views_stay_null() {
    if !alone("descriptor::host::cut_float_tests::other_formats_keep_theirs_and_other_typeless_views_stay_null", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    let base = start + PART - WIDTH;
    let offset = PART - WIDTH;
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let by_hand = |format: i32, first: u64, count: u32, flags: D3D12_BUFFER_SRV_FLAGS| {
        // SAFETY: a live buffer and a slot of the test's.
        unsafe { host.device.CreateShaderResourceView(&fed.buffer, Some(&srv(DXGI_FORMAT(format), first, count, flags)), at(1)) };
        descriptor(at(1).ptr, step)
    };
    // R32G32B32A32_UINT (3): as it is.
    assert!(make(&typed(false, base, 3, 0, 16), at(0), None).is_some(), "R32G32B32A32_UINT made");
    assert_eq!(descriptor(at(0).ptr, step), by_hand(3, offset / 16, 16, D3D12_BUFFER_SRV_FLAG_NONE), "in its own format");
    // R16G16_TYPELESS (33), R8G8B8A8_TYPELESS (27): null.
    for narrower in [33, 27] {
        let made = make(&typed(false, base, narrower, 0, 16), at(0), None);
        assert!(made.is_none(), "format {narrower}: null, not {made:?}");
    }
    // R32_TYPELESS (39), unordered and typed: null.
    let made = make(&typed(true, base, 39, 0, 16), at(0), None);
    assert!(made.is_none(), "a typeless unordered view: null, not {made:?}");
    // R32_TYPELESS (39), raw: raw.
    let mut raw = typed(false, base, 39, 0, 64);
    if let View::Placed(_, _, desc) = &mut raw {
        desc[8] = 1;
    }
    assert!(make(&raw, at(0), None).is_some(), "the raw view made");
    assert_eq!(descriptor(at(0).ptr, step), by_hand(39, offset / 4, 64, D3D12_BUFFER_SRV_FLAG_RAW), "raw, as it is");
}
