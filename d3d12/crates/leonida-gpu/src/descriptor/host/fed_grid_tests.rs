//! The typed views of the fed graphics heap (`crate::heapfeed`) on the element's grid (`Shadow::on_element`), as the
//! model makes them: each test alone in a child process of its own (`crate::shadow::alone`), with the event memory on
//! over a fed heap of the test's made by the run's path (`crate::heapfeed::fed_alone`), or off.

use windows::core::{Interface, s};

use super::*;

pub(super) const K64: u64 = 64 << 10;
/// The fed part's bytes in these tests.
pub(super) const PART: u64 = 4 * K64;
/// Where the title buffer the views are of lies in the fed part: 4 bytes past a 64 KiB line, which is 8 bytes past a
/// 12-byte element of the copy (65,540 = 12 * 5,461 + 8) and 4 past an 8-byte one.
const BASE: u64 = K64 + 4;
/// The title buffer's bytes.
pub(super) const WIDTH: u64 = 4096;
/// DXGI formats (`DXGI_FORMAT`): 12-byte and 8-byte elements.
const R32G32B32_FLOAT: u32 = 6;
const R32G32_FLOAT: u32 = 16;

/// A placed typed buffer view of the title's: `format`, from element `first`, `count` elements, of the title buffer of
/// [`WIDTH`] bytes at `base`; a shader view, or an unordered access view.
pub(super) fn typed(unordered: bool, base: u64, format: u32, first: u32, count: u32) -> View {
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, WIDTH as u32);
    let mut desc = [0u32; 16];
    if unordered {
        // `D3D12_UNORDERED_ACCESS_VIEW_DESC`: format, a buffer, first element (two words), elements, stride, counter
        // offset (two words), flags.
        desc[..9].copy_from_slice(&[format, 1, first, 0, count, 0, 0, 0, 0]);
    } else {
        // `D3D12_SHADER_RESOURCE_VIEW_DESC`: format, a buffer, the default mapping, a pad, first element (two words),
        // elements, stride, flags.
        desc[..9].copy_from_slice(&[format, 1, 5768, 0, first, 0, count, 0, 0]);
    }
    (desc[10], desc[11]) = (base as u32, (base >> 32) as u32);
    View::Placed(unordered, resource, desc)
}

/// `n` CPU descriptor slots of the views' kind, shader visible or not: the heap, the first slot's CPU and GPU handles
/// (the GPU's 0 if not shader visible) and the step between slots.
pub(super) fn slots(visible: bool, n: u32) -> (ID3D12DescriptorHeap, usize, u64, usize) {
    let host = host().expect("a host");
    let flags = if visible { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE };
    // SAFETY: plain creation and queries of a live heap.
    unsafe {
        let heap: ID3D12DescriptorHeap = host
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: n,
                Flags: flags,
                NodeMask: 0,
            })
            .expect("a descriptor heap");
        let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr;
        let gpu = if visible { heap.GetGPUDescriptorHandleForHeapStart().ptr } else { 0 };
        let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        (heap, cpu, gpu, step)
    }
}

/// The bytes of the descriptor at CPU handle `at`.
pub(super) fn descriptor(at: usize, step: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; step];
    assert!(crate::host::read_into(at as *const u8, &mut bytes), "the slot's bytes read");
    bytes
}

/// A buffer shader view of `count` elements of `format` from element `first`, the rest as the title's.
pub(super) fn srv(format: DXGI_FORMAT, first: u64, count: u32, flags: D3D12_BUFFER_SRV_FLAGS) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV { FirstElement: first, NumElements: count, StructureByteStride: 0, Flags: flags },
        },
    }
}

/// Runs the test `name` (its path in the crate) alone in a child process with the event memory on (`on`) or off;
/// true in the child, which does the work.
pub(super) fn alone(name: &str, on: bool) -> bool {
    if crate::shadow::alone::is_child(name) {
        return true;
    }
    crate::shadow::alone::run(name, &[(crate::event_memory::EVENT_MEMORY_ENV, if on { "1" } else { "0" })]);
    false
}

/// A typed view of 12-byte elements off its copy's elements in the fed heap is made on the buffer of the same bytes on
/// the element's grid (`Shadow::on_element`), at the model's offset: the title buffer 65,540 bytes into the copy lies
/// `LEAD` + 65,540 bytes into its host heap, and the line below the copy's (the buffer from heap byte 65,536) has it
/// on an element (`LEAD` + 4 = 131,076 = 12 * 10,923), so the view is that buffer's from element 10,923 + its own
/// first. Red before: it was made on a copy of its own bytes (`view_home`), a mirror of title memory the feed never
/// brings up to date.
#[test]
fn a_typed_view_off_its_element_in_the_fed_heap_is_made_on_the_elements_grid() {
    if !alone("descriptor::host::fed_grid_tests::a_typed_view_off_its_element_in_the_fed_heap_is_made_on_the_elements_grid", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    let base = start + BASE;
    let (first, count) = (2u32, 100u32);
    let (_heap, cpu, _, step) = slots(false, 2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let made = make(&typed(false, base, R32G32B32_FLOAT, first, count), at(0), None);
    let (grid, offset, bytes) = fed.on_element(base, 12).expect("a buffer on the element's grid");
    let lead = crate::shadow::LEAD;
    assert_eq!((offset, bytes), (lead + 4, lead + PART - K64), "the buffer from the line below the copy's");
    let Some((Some(kept), shift)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), grid.as_raw(), "made on the grid's buffer, not on {kept:?}");
    assert_eq!(shift, 0, "no twin given");
    let first_there = offset / 12 + u64::from(first);
    assert_eq!(first_there, 10_925);
    // SAFETY: a live buffer and a slot of the test's.
    unsafe {
        host.device
            .CreateShaderResourceView(&grid, Some(&srv(DXGI_FORMAT_R32G32B32_FLOAT, first_there, count, D3D12_BUFFER_SRV_FLAG_NONE)), at(1))
    };
    assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "the view made by hand there");
}

/// A typed view off its element that no grid has on an element is null, the model's answer (its why
/// `OFF_ELEMENT_NO_ALIAS`): 8-byte elements 4 bytes past one of the copy's, which a buffer from any 64 KiB line keeps
/// (65,536 is a multiple of 8). Red before: made on a copy of its own bytes.
#[test]
fn a_typed_view_no_grid_has_on_an_element_in_the_fed_heap_is_null() {
    if !alone("descriptor::host::fed_grid_tests::a_typed_view_no_grid_has_on_an_element_in_the_fed_heap_is_null", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let base = start + BASE;
    assert!(fed.on_element(base, 8).is_none(), "no line has it on an element");
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(false, base, R32G32_FLOAT, 0, 16), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_none(), "null, not made on {made:?}");
}

/// An unordered typed view off its element in the fed heap is null, the model's answer (`buffer_uav`, its why
/// `OFF_ELEMENT`: no unordered view is made on a grid). Red before: made on a copy of its own bytes, whose writes the
/// card buffer never saw.
#[test]
fn an_unordered_typed_view_off_its_element_in_the_fed_heap_is_null() {
    if !alone("descriptor::host::fed_grid_tests::an_unordered_typed_view_off_its_element_in_the_fed_heap_is_null", true) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(true, start + BASE, R32G32_FLOAT, 0, 16), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_none(), "null, not made on {made:?}");
}

/// Where the heap has raw twins (heaps of 2^22 views; the handle is given here), the twin of a typed view made on the
/// grid is a raw view of the grid's buffer from the 16 bytes at or below the view's first byte, which it begins early
/// by (its bias, `twin_bias`): the view's bytes from 131,076 of that buffer, the twin's from 131,072, 4 early. Red
/// before: the twin was of the view's own copy.
#[test]
fn the_twin_of_a_typed_view_on_the_grid_is_of_the_grids_buffer() {
    if !alone("descriptor::host::fed_grid_tests::the_twin_of_a_typed_view_on_the_grid_is_of_the_grids_buffer", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    let base = start + BASE;
    let (_heap, cpu, _, step) = slots(false, 3);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let made = make(&typed(false, base, R32G32B32_FLOAT, 0, 100), at(0), Some(at(1)));
    let (grid, offset, _) = fed.on_element(base, 12).expect("a buffer on the element's grid");
    let Some((Some(kept), shift)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), grid.as_raw(), "made on the grid's buffer");
    assert_eq!(shift, 4, "the twin's bias: the view begins 4 bytes past the twin");
    // The view's dwords from 131,072 to its end (131,076 + 1,200), raw.
    let (from, end) = ((offset & !15) / 4, (offset + 1200) / 4);
    // SAFETY: a live buffer and a slot of the test's.
    unsafe {
        host.device
            .CreateShaderResourceView(&grid, Some(&srv(DXGI_FORMAT_R32_TYPELESS, from, (end - from) as u32, D3D12_BUFFER_SRV_FLAG_RAW)), at(2))
    };
    assert_eq!(descriptor(at(1).ptr, step), descriptor(at(2).ptr, step), "the twin, a raw view of the grid's buffer");
}

/// End to end on the card: a dispatch that reads a typed view of 12-byte elements off its copy's elements in the fed
/// heap reads the card buffer's bytes at the view's place (those the feed brought up and shaders wrote there), not
/// title memory's: title memory holds other bytes there. Red before: the view was made on a copy of its own bytes (a
/// mirror of title memory, never brought up to date here), so it read neither.
#[test]
fn a_dispatch_reads_a_typed_view_off_its_element_in_the_fed_heap_where_the_card_holds_it() {
    const PROGRAM: &str = r#"
#define RS "DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0))"
Buffer<float4> view : register(t0);
RWByteAddressBuffer result : register(u0);
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void main() {
    result.Store3(0, asuint(view.Load(0).xyz));
    result.Store3(12, asuint(view.Load(1).xyz));
}
"#;
    if !alone(
        "descriptor::host::fed_grid_tests::a_dispatch_reads_a_typed_view_off_its_element_in_the_fed_heap_where_the_card_holds_it",
        true,
    ) {
        return;
    }
    // Title memory: 0.5 and a little more in every dword (floats of their own, never denormal).
    let title = |i: usize| 0x3F00_0000u32 + i as u32;
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |memory| {
        for (i, word) in memory.chunks_exact_mut(4).enumerate() {
            word.copy_from_slice(&title(i).to_le_bytes());
        }
    }) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    // The card's bytes at the view's place: two elements of three floats, 2.0 and a little more.
    let card: [u32; 6] = std::array::from_fn(|i| 0x4000_0001 + i as u32);
    let (upload, data) = host.shared_buffer(256).expect("an upload buffer");
    let (out, result) = host.shared_buffer(256).expect("a result buffer");
    // SAFETY: mapped buffers of 256 bytes.
    unsafe {
        data.cast::<[u32; 6]>().write(card);
        result.cast::<[u32; 8]>().write([0xDEAD_BEEF; 8]);
    }
    // The first fill of the card buffer (title memory, queued when the copy was made) goes up ahead of this list, which
    // then writes the card's bytes over the view's place.
    let list = host.new_list().expect("a host list");
    // SAFETY: live buffers, inside both.
    unsafe { list.list.CopyBufferRegion(&fed.buffer, BASE, &upload, 0, 24) };
    list.close();
    host.execute(&[&list]);
    let (heap, cpu, gpu, step) = slots(true, 2);
    let made = make(&typed(false, start + BASE, R32G32B32_FLOAT, 0, 2), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_some(), "the view made");
    let raw_out = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV { FirstElement: 0, NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
        },
    };
    let code = crate::host::compile(PROGRAM, s!("main"), s!("cs_5_1")).expect("the program");
    // SAFETY: live objects; the code holds its root signature and lives through the pipeline's creation.
    unsafe {
        host.device.CreateUnorderedAccessView(&out, None::<&ID3D12Resource>, Some(&raw_out), D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: cpu + step,
        });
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
        list.list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu + step as u64 });
        list.list.Dispatch(1, 1, 1);
        list.close();
        host.execute(&[&list]);
        host.device.GetDeviceRemovedReason().expect("the device ran the dispatch");
    }
    // SAFETY: the mapped result, written by the dispatch that has run.
    let got = unsafe { result.cast::<[u32; 6]>().read_volatile() };
    let at = (BASE / 4) as usize;
    let title_there: [u32; 6] = std::array::from_fn(|i| title(at + i));
    assert_eq!(got, card, "the card's bytes at the view's place (title memory there: {title_there:x?})");
}

/// With the event memory off nothing changes: a typed view off its copy's elements still gets a copy of its own bytes
/// (`view_home`, `crate::shadow::exact`), as before; no copy has grids then. A guard: it passed before the change, and
/// fails if the fed heap's answer is taken for any copy (the copy's grids not asked).
#[test]
fn with_the_event_memory_off_a_typed_view_off_its_element_gets_a_copy_of_its_own_bytes() {
    if !alone("descriptor::host::fed_grid_tests::with_the_event_memory_off_a_typed_view_off_its_element_gets_a_copy_of_its_own_bytes", false) {
        return;
    }
    assert!(!crate::event_memory::on());
    if host().is_none() {
        return; // no host GPU
    }
    let memory: &'static [u8] = vec![0u8; (PART + K64) as usize].leak();
    let start = (memory.as_ptr() as u64).next_multiple_of(K64);
    crate::shadow::register(start as usize, start, PART);
    let base = start + BASE;
    let copy = crate::shadow::find(base, WIDTH).expect("a host copy");
    assert!(!copy.has_grids(), "no grids with the event memory off");
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(false, base, R32G32B32_FLOAT, 2, 100), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base + 24, 1200).expect("the view's own bytes' copy");
    let Some((Some(kept), _)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), own.buffer.as_raw(), "made on the copy of its own bytes, as before");
}

/// A typed view on the grid from a line above the copy's start is checked against that grid's buffer, which ends where
/// the copy does and so is shorter than the copy's (the line the buffer starts at is past the copy's first): a view that
/// ends at the copy's end is made on it, and one an element longer is cut to it (`elements_inside`, the model's), not
/// made past the buffer's end (which the host answers by removing the device, `buffer_view_ok`). The view 3 lines and 4
/// bytes into the copy (8 bytes past one of its 12-byte elements) is on an element of the buffer from the line above
/// the copy's start (`LEAD` + 4 bytes into it).
#[test]
fn a_view_on_a_grid_above_the_copys_start_past_the_copys_end_is_cut_to_the_grids_buffer() {
    if !alone("descriptor::host::fed_grid_tests::a_view_on_a_grid_above_the_copys_start_past_the_copys_end_is_cut_to_the_grids_buffer", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let host = host().expect("a host");
    let base = start + 3 * K64 + 4;
    let (grid, at, bytes) = fed.on_element(base, 12).expect("a buffer on the element's grid");
    let lead = crate::shadow::LEAD;
    assert_eq!((at, bytes), (lead + 4, PART - K64), "the buffer from the line above the copy's start");
    let fits = ((bytes - at) / 12) as u32;
    let (_heap, cpu, _, step) = slots(false, 3);
    let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let made = make(&typed(false, base, R32G32B32_FLOAT, 0, fits), slot(0), None);
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == grid.as_raw()), "to the copy's end: made on the grid, {made:?}");
    let past = make(&typed(false, base, R32G32B32_FLOAT, 0, fits + 1), slot(1), None);
    assert!(matches!(&past, Some((Some(k), _)) if k.as_raw() == grid.as_raw()), "past it: made on the grid, {past:?}");
    // SAFETY: a live buffer and a slot of the test's.
    unsafe {
        host.device
            .CreateShaderResourceView(&grid, Some(&srv(DXGI_FORMAT_R32G32B32_FLOAT, at / 12, fits, D3D12_BUFFER_SRV_FLAG_NONE)), slot(2))
    };
    assert_eq!(descriptor(slot(0).ptr, step), descriptor(slot(2).ptr, step), "to the copy's end");
    assert_eq!(descriptor(slot(1).ptr, step), descriptor(slot(2).ptr, step), "past it: cut to the grid's buffer");
}

/// A raw view off 16 bytes in the fed heap keeps its copy of its own bytes (`view_home`): the fed heap's answer is for
/// typed views only: it fails where the gate lets raw views through (made on the fed heap's copy).
#[test]
fn a_raw_view_off_16_bytes_in_the_fed_heap_still_gets_a_copy_of_its_own_bytes() {
    if !alone("descriptor::host::fed_grid_tests::a_raw_view_off_16_bytes_in_the_fed_heap_still_gets_a_copy_of_its_own_bytes", true) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let base = start + BASE;
    // R32_TYPELESS (39), 64 dwords, raw.
    let mut view = typed(false, base, 39, 0, 64);
    if let View::Placed(_, _, desc) = &mut view {
        desc[8] = 1;
    }
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&view, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base, 256).expect("the view's own bytes' copy");
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == own.buffer.as_raw()), "made on its own bytes' copy, {made:?}");
}

/// A structured view of 12-byte elements off 16 bytes and off its stride in the fed heap keeps its copy of its own bytes
/// (`view_home`): the fed heap's answer is for typed views only: it fails where the gate lets structured views through.
#[test]
fn a_structured_view_off_its_stride_in_the_fed_heap_still_gets_a_copy_of_its_own_bytes() {
    if !alone("descriptor::host::fed_grid_tests::a_structured_view_off_its_stride_in_the_fed_heap_still_gets_a_copy_of_its_own_bytes", true) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let base = start + BASE;
    // No format, 16 elements of 12 bytes.
    let mut view = typed(false, base, 0, 0, 16);
    if let View::Placed(_, _, desc) = &mut view {
        desc[7] = 12;
    }
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&view, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base, 192).expect("the view's own bytes' copy");
    assert!(matches!(&made, Some((Some(k), _)) if k.as_raw() == own.buffer.as_raw()), "made on its own bytes' copy, {made:?}");
}

/// A structured view off 16 bytes and off its stride in the fed heap that `view_home` leaves on the fed heap's copy
/// (`LEONIDA_VIEW_BYTES=0` here; also where no copy of its own bytes is made) is null, as before the grid: the grid is
/// for typed views, as the model's, which makes every untyped view that begins on 4 bytes raw from the 16 bytes at or
/// below (its `raw_window`) and so takes the grid for none. Red before: it was made structured on the buffer from the
/// line below the copy's, which has its first byte on one of its 12-byte elements.
#[test]
fn a_structured_view_off_its_stride_on_the_fed_heaps_copy_is_null_not_made_on_a_grid() {
    const NAME: &str = "descriptor::host::fed_grid_tests::a_structured_view_off_its_stride_on_the_fed_heaps_copy_is_null_not_made_on_a_grid";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1"), ("LEONIDA_VIEW_BYTES", "0")]);
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let base = start + BASE;
    assert!(fed.on_element(base, 12).is_some(), "a grid has its first byte on an element");
    // No format, 16 elements of 12 bytes.
    let mut view = typed(false, base, 0, 0, 16);
    if let View::Placed(_, _, desc) = &mut view {
        desc[7] = 12;
    }
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&view, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_none(), "null, not made on {made:?}");
}

/// With the event memory on but the heap not fed (no view of the runtime's shows all of it, the model's condition of
/// feeding it, `crate::heapfeed::feeding`), the title buffer over it has a copy of its own, with no grids: a typed view
/// off that copy's elements takes no grid and is made on a copy of its own bytes, ours' old path, as with the event
/// memory off (the model, which has no such copies, leaves it null), and nothing is counted for the frame line. (It
/// fails where the heap is fed whatever the views show.)
#[test]
fn with_the_heap_not_fed_a_typed_view_off_its_element_takes_no_grid() {
    if !alone("descriptor::host::fed_grid_tests::with_the_heap_not_fed_a_typed_view_off_its_element_takes_no_grid", true) {
        return;
    }
    let Some((start, _copy)) = crate::heapfeed::unfed_alone(PART) else {
        return; // no host GPU
    };
    let base = start + BASE;
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(false, base, R32G32B32_FLOAT, 2, 100), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base + 24, 1200).expect("the view's own bytes' copy");
    let Some((Some(kept), _)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), own.buffer.as_raw(), "made on the copy of its own bytes, as before the grid");
    assert_eq!(crate::shadow::take_grid_views(), [0; 3], "none of the fed heap's");
}

/// The tests' fed heap's copy of `crate::heapfeed::fed_for_test` has the run's shape (`make_card`): its buffer
/// `crate::shadow::LEAD` up a heap of its own, so the buffers `on_element` places from the other lines lie in that heap.
/// A view 4 bytes into a copy of one line is on an element of the buffer from the heap's first byte (`LEAD` + 4 =
/// 12 * 10,923), which runs to the copy's end. Red before: the copy lay at the heap's first byte in a heap of its own
/// bytes, so no such buffer could be placed.
#[test]
fn the_tests_fed_heaps_copy_lies_lead_up_its_heap_as_in_a_run() {
    if !alone("descriptor::host::fed_grid_tests::the_tests_fed_heaps_copy_lies_lead_up_its_heap_as_in_a_run", false) {
        return;
    }
    let memory: &'static [u8] = vec![0u8; (2 * K64) as usize].leak();
    let start = (memory.as_ptr() as u64).next_multiple_of(K64);
    let Some((fed, _range)) = crate::heapfeed::fed_for_test(start, K64) else {
        return; // no host GPU
    };
    assert!(fed.has_grids());
    let (grid, at, bytes) = fed.on_element(start + 4, 12).expect("a buffer on the element's grid");
    let lead = crate::shadow::LEAD;
    assert_eq!((at, bytes), (lead + 4, lead + K64), "the buffer from the heap's first byte to the copy's end");
    // SAFETY: a live buffer.
    assert_eq!(unsafe { grid.GetDesc() }.Width, bytes);
}

/// The fed heap's typed views off the copy's elements are counted for the frame line (`crate::shadow::exact_line`):
/// a shader view made on the element's grid, one left null for want of a grid (8-byte elements 4 bytes past one of
/// the copy's), an unordered one left null; a view on an element of the copy itself is none of them. Taken, the counts
/// start again from none. Red before: nothing counted them.
#[test]
fn the_fed_heaps_typed_views_off_their_element_are_counted_for_the_frame_line() {
    if !alone("descriptor::host::fed_grid_tests::the_fed_heaps_typed_views_off_their_element_are_counted_for_the_frame_line", true) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let base = start + BASE;
    let (_heap, cpu, _, step) = slots(false, 4);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    assert!(make(&typed(false, base, R32G32B32_FLOAT, 0, 16), at(0), None).is_some(), "made on the grid");
    assert!(make(&typed(false, base, R32G32_FLOAT, 0, 16), at(1), None).is_none(), "no grid: null");
    assert!(make(&typed(true, base, R32G32_FLOAT, 0, 16), at(2), None).is_none(), "unordered: null");
    // 65,544 bytes into the copy: on one of its 12-byte elements.
    assert!(make(&typed(false, base + 4, R32G32B32_FLOAT, 0, 16), at(3), None).is_some(), "made on the copy");
    assert_eq!(crate::shadow::take_grid_views(), [1, 1, 1], "made on a grid, null for want of one, unordered null");
    assert_eq!(crate::shadow::take_grid_views(), [0; 3], "taken");
}

/// The frame line (`crate::shadow::exact_line`) says the fed heap's typed views off their element when no view asked
/// for a copy of its own bytes, as with the event memory on, where the fed heap's typed views ask for none: here one
/// made on the element's grid. (It fails where the line is said only when copies of their own bytes were asked for.)
#[test]
fn the_frame_line_says_the_fed_heaps_views_when_none_asked_for_its_own_bytes() {
    if !alone("descriptor::host::fed_grid_tests::the_frame_line_says_the_fed_heaps_views_when_none_asked_for_its_own_bytes", true) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(false, start + BASE, R32G32B32_FLOAT, 0, 16), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_some(), "made on the grid");
    let output = tempfile::NamedTempFile::new().expect("a file for the lines");
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(output.reopen().expect("the file again"))
        .finish();
    tracing::subscriber::with_default(subscriber, || crate::shadow::exact_line(1.0));
    let said = std::fs::read_to_string(output.path()).expect("the lines");
    assert!(
        said.contains("1.0 made on the element's grid, 0.0 left null for want of a grid, 0.0 unordered left null"),
        "the fed heap's views said: {said:?}"
    );
    assert!(said.contains(" 0.0 asked for per frame"), "no copy of its own bytes asked for: {said:?}");
}

/// With the event memory off and no copies of a view's own bytes (`LEONIDA_VIEW_BYTES=0`), a typed view off its copy's
/// elements is null, as before, and is not counted for the frame line as one of the fed heap's: its copy has no grids.
/// (It fails where every typed view off its element is counted, the copy's grids not asked.)
#[test]
fn with_the_event_memory_off_a_typed_view_left_null_off_its_element_is_not_counted_as_the_fed_heaps() {
    const NAME: &str =
        "descriptor::host::fed_grid_tests::with_the_event_memory_off_a_typed_view_left_null_off_its_element_is_not_counted_as_the_fed_heaps";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "0"), ("LEONIDA_VIEW_BYTES", "0")]);
    }
    assert!(!crate::event_memory::on());
    if host().is_none() {
        return; // no host GPU
    }
    let memory: &'static [u8] = vec![0u8; (PART + K64) as usize].leak();
    let start = (memory.as_ptr() as u64).next_multiple_of(K64);
    crate::shadow::register(start as usize, start, PART);
    let base = start + BASE;
    let copy = crate::shadow::find(base, WIDTH).expect("a host copy");
    assert!(!copy.has_grids(), "no grids with the event memory off");
    assert_ne!(copy.offset(base) % 12, 0, "off the copy's 12-byte elements");
    let (_heap, cpu, _, _) = slots(false, 1);
    let made = make(&typed(false, base, R32G32B32_FLOAT, 0, 16), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    assert!(made.is_none(), "null, as before, not made on {made:?}");
    assert_eq!(crate::shadow::take_grid_views(), [0; 3], "none of the fed heap's");
}

/// In diagnostics builds, the heap's pass counts the slots that show another host buffer than the copy it brings up
/// to date for them (`crate::draw::HEAP_VIEWS_ELSEWHERE`, `HostHeap::shows`): a slot of a typed view made on the fed
/// heap's grid shows that copy's bytes, on a buffer of its own, and is not counted; one made on a copy of the view's own
/// bytes shows another buffer. Red before: the grid's slot counted as showing another buffer.
#[cfg(feature = "diagnostics")]
#[test]
fn a_slot_made_on_the_fed_heaps_grid_shows_the_fed_heaps_copy() {
    if !alone("descriptor::host::fed_grid_tests::a_slot_made_on_the_fed_heaps_grid_shows_the_fed_heaps_copy", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    let heap = HostHeap::new_with(false, 8, false).expect("a view heap");
    let slot = heap.dynamic(2).expect("two dynamic slots");
    let base = start + BASE;
    heap.make_at(slot, &typed(false, base, R32G32B32_FLOAT, 0, 16));
    assert_eq!(heap.shows(slot, &fed), Some(true), "the grid's buffer shows the fed heap's copy");
    // R32_TYPELESS (39), 64 dwords, raw, off 16 bytes: on a copy of its own bytes.
    let mut raw = typed(false, base, 39, 0, 64);
    if let View::Placed(_, _, desc) = &mut raw {
        desc[8] = 1;
    }
    heap.make_at(slot + 1, &raw);
    assert_eq!(heap.shows(slot + 1, &fed), Some(false), "a copy of its own bytes is another buffer");
}
