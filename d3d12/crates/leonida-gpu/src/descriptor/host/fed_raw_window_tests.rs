//! The raw and structured views of the fed graphics heap (`crate::heapfeed`) as the model makes them (its
//! `buffer_srv_on`, `buffer_uav` and `raw_window`): on a host without raw twins, a raw view of the heap's copy from the
//! 16 bytes at or below the view's first byte, with the bytes it begins early by (its shift) in the bias bits of the
//! slot's word in the view heap's table of strides, which translated programs add (`t<SLOT_SHIFTS>` there). Each test
//! alone in a child process of its own (`crate::shadow::alone`), with the event memory on over a fed heap of the test's
//! made by the run's path (`crate::heapfeed::fed_alone`), or off.

use windows::core::{Interface, s};

use super::*;

const K64: u64 = 64 << 10;
/// The fed part's bytes in these tests.
const PART: u64 = 4 * K64;
/// Where the title buffer the views are of lies in the fed part: 4 bytes past a 64 KiB line (and so past 16 bytes of
/// the copy, whose buffer begins on one), 8 bytes past an element of 12 bytes (65,540 = 12 * 5,461 + 8).
const BASE: u64 = K64 + 4;
/// The title buffer's bytes.
const WIDTH: u64 = 4096;
/// `DXGI_FORMAT_R32_TYPELESS`, a raw view's format.
const R32_TYPELESS: u32 = 39;

/// A placed buffer view of the title's of the title buffer of [`WIDTH`] bytes at `base`, from element `first`, `count`
/// elements: raw (`stride` 0), or structured of `stride` bytes; a shader view, or an unordered access view.
fn untyped(unordered: bool, base: u64, stride: u32, first: u32, count: u32) -> View {
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, WIDTH as u32);
    let (format, flags) = if stride == 0 { (R32_TYPELESS, 1) } else { (0, 0) };
    let mut desc = [0u32; 16];
    if unordered {
        // `D3D12_UNORDERED_ACCESS_VIEW_DESC`: format, a buffer, first element (two words), elements, stride, counter
        // offset (two words), flags.
        desc[..9].copy_from_slice(&[format, 1, first, 0, count, stride, 0, 0, flags]);
    } else {
        // `D3D12_SHADER_RESOURCE_VIEW_DESC`: format, a buffer, the default mapping, a pad, first element (two words),
        // elements, stride, flags.
        desc[..9].copy_from_slice(&[format, 1, 5768, 0, first, 0, count, stride, flags]);
    }
    (desc[10], desc[11]) = (base as u32, (base >> 32) as u32);
    View::Placed(unordered, resource, desc)
}

/// `n` CPU descriptor slots of the views' kind, not shader visible: the heap, the first slot's CPU handle and the step
/// between slots.
fn slots(n: u32) -> (ID3D12DescriptorHeap, usize, usize) {
    let host = host().expect("a host");
    // SAFETY: plain creation and queries of a live heap.
    unsafe {
        let heap: ID3D12DescriptorHeap = host
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: n,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
            .expect("a descriptor heap");
        let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr;
        let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        (heap, cpu, step)
    }
}

/// The bytes of the descriptor at CPU handle `at`.
fn descriptor(at: usize, step: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; step];
    assert!(crate::host::read_into(at as *const u8, &mut bytes), "the slot's bytes read");
    bytes
}

/// A raw shader view of `count` dwords from dword `first`.
fn raw_srv(first: u64, count: u32) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV { FirstElement: first, NumElements: count, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW },
        },
    }
}

/// Runs the test `name` (its path in the crate) alone in a child process with the event memory on (`on`) or off;
/// true in the child, which does the work.
fn alone(name: &str, on: bool) -> bool {
    if crate::shadow::alone::is_child(name) {
        return true;
    }
    crate::shadow::alone::run(name, &[(crate::event_memory::EVENT_MEMORY_ENV, if on { "1" } else { "0" })]);
    false
}

/// Whether the host has raw twins of its views (heaps of 2^22 views), known once its view heaps' size is picked.
fn twins() -> bool {
    probe_view_limit();
    leonida_shader::emit::raw_views() != 0
}

/// The word of slot `index` in `heap`'s table of strides (`SLOT_STRIDES`; on a host without raw twins also
/// `t<SLOT_SHIFTS>`, the shift in its bias bits).
fn stride_word(heap: &HostHeap, index: u32) -> u32 {
    let (_, _, data) = heap.strides.as_ref().expect("the view heap's table of strides");
    // SAFETY: inside the mapping of `SLOT_STRIDES_COUNT` dwords.
    unsafe { (*data as *const u32).add(index as usize).read_volatile() }
}

/// `view` made at a slot of the test's and, by hand, the raw view of the fed heap's copy from dword `first`, `count`
/// dwords: the slot shows it, on the copy's buffer, and the making gives `shift`.
fn made_as_raw(view: &View, fed: &crate::shadow::Shadow, first: u64, count: u32, shift: u32) {
    let host = host().expect("a host");
    let (_heap, cpu, step) = slots(2);
    let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
    let made = make(view, at(0), None);
    let Some((Some(kept), made_shift)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), fed.buffer.as_raw(), "made on the fed heap's copy, not on {kept:?}");
    assert_eq!(made_shift, shift, "the bytes the raw view begins before the title's");
    if matches!(view, View::Placed(true, ..)) {
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV { FirstElement: first, NumElements: count, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
            },
        };
        // SAFETY: a live buffer and a slot of the test's.
        unsafe { host.device.CreateUnorderedAccessView(&fed.buffer, None::<&ID3D12Resource>, Some(&uav), at(1)) };
    } else {
        // SAFETY: as above.
        unsafe { host.device.CreateShaderResourceView(&fed.buffer, Some(&raw_srv(first, count)), at(1)) };
    }
    assert_eq!(descriptor(at(0).ptr, step), descriptor(at(1).ptr, step), "the raw view made by hand there");
}

/// A raw view 12 bytes past 16 bytes of the fed heap's copy (two dwords into the title buffer at 65,540) is the raw
/// view of the copy's own buffer from the 16 bytes below (from 65,536: dword 16,384), with as many more dwords (103),
/// and a shift of 12, the model's `raw_window`. Red before: it was made on a copy of its own bytes (`view_home`), a
/// mirror of title memory that nothing brings up to date, with no shift.
#[test]
fn a_raw_view_off_16_bytes_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift() {
    if !alone("descriptor::host::fed_raw_window_tests::a_raw_view_off_16_bytes_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift", true) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return; // a host with raw twins keeps the copy of the view's own bytes (below)
    }
    made_as_raw(&untyped(false, start + BASE, 0, 2, 100), &fed, K64 / 4, 103, 12);
}

/// A structured view of 12-byte elements off 16 bytes and off its elements in the fed heap's copy (at 65,540, 8 past
/// an element) is the raw view of the copy from 65,536, with a shift of 4. Red before: made on a copy of its own bytes.
#[test]
fn a_structured_view_off_its_elements_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::a_structured_view_off_its_elements_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift",
        true,
    ) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return; // a host with raw twins keeps the copy of the view's own bytes
    }
    made_as_raw(&untyped(false, start + BASE, 12, 0, 50), &fed, K64 / 4, (4 + 600) / 4, 4);
}

/// A structured view of 8-byte elements on one of its elements but 8 bytes past 16 in the fed heap's copy (at 65,544)
/// is the raw view of the copy from 65,536, with a shift of 8: on a host without raw twins programs read it as raw
/// bytes through its own slot, and a raw read through a structured view gives zeros there. Red before: it stayed a
/// structured view of the copy, with no shift.
#[test]
fn a_structured_view_on_its_element_off_16_bytes_in_the_fed_heap_is_a_raw_view_with_its_shift() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::a_structured_view_on_its_element_off_16_bytes_in_the_fed_heap_is_a_raw_view_with_its_shift",
        true,
    ) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return;
    }
    made_as_raw(&untyped(false, start + BASE + 4, 8, 0, 50), &fed, K64 / 4, (8 + 400) / 4, 8);
}

/// An unordered raw view off 16 bytes in the fed heap's copy is the copy's raw unordered view from the 16 bytes
/// below, with its shift, as the model's `buffer_uav` makes it: what shaders write through it lands in the card
/// buffer at the view's place. Red before: made on a copy of its own bytes, whose writes reached the card buffer only
/// through title memory.
#[test]
fn an_unordered_raw_view_off_16_bytes_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::an_unordered_raw_view_off_16_bytes_in_the_fed_heap_is_a_raw_view_of_the_heaps_copy_with_its_shift",
        true,
    ) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return;
    }
    made_as_raw(&untyped(true, start + BASE, 0, 2, 100), &fed, K64 / 4, 103, 12);
}

/// On a host with raw twins (its view heaps of 2^22 views; told here), the raw and structured views of the fed heap
/// keep a copy of their own bytes, as before: there a table's raw reads take the slot's own view with no shift (the
/// lists are the same for every table, `stage::bound`), and the bias bits of a slot's word are its twin's. A guard: it
/// passed before the change, and fails if the raw window is taken on such a host.
#[test]
fn on_a_host_with_raw_twins_a_raw_view_off_16_bytes_in_the_fed_heap_keeps_a_copy_of_its_own_bytes() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::on_a_host_with_raw_twins_a_raw_view_off_16_bytes_in_the_fed_heap_keeps_a_copy_of_its_own_bytes",
        true,
    ) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    probe_view_limit();
    leonida_shader::emit::set_raw_views(RAW_TWINS);
    let base = start + BASE;
    let (_heap, cpu, _) = slots(1);
    let made = make(&untyped(false, base, 0, 2, 100), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base + 8, 400).expect("the view's own bytes' copy");
    let Some((Some(kept), shift)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), own.buffer.as_raw(), "made on the copy of its own bytes, as before");
    assert_eq!(shift, 0, "no shift");
}

/// With the event memory off nothing changes: a raw view off 16 bytes still gets a copy of its own bytes
/// (`view_home`, `crate::shadow::exact`), with no shift; no copy has grids then. A guard: it passed before the change,
/// and fails if the fed heap's answer is taken for any copy.
#[test]
fn with_the_event_memory_off_a_raw_view_off_16_bytes_gets_a_copy_of_its_own_bytes() {
    if !alone("descriptor::host::fed_raw_window_tests::with_the_event_memory_off_a_raw_view_off_16_bytes_gets_a_copy_of_its_own_bytes", false) {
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
    assert!(!crate::shadow::find(base, WIDTH).expect("a host copy").has_grids(), "no grids with the event memory off");
    let (_heap, cpu, _) = slots(1);
    let made = make(&untyped(false, base, 0, 2, 100), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu }, None);
    let own = crate::shadow::exact(base + 8, 400).expect("the view's own bytes' copy");
    let Some((Some(kept), shift)) = made else {
        panic!("not made on a buffer: {made:?}");
    };
    assert_eq!(kept.as_raw(), own.buffer.as_raw(), "made on the copy of its own bytes, as before");
    assert_eq!(shift, 0, "no shift");
}

/// A title slot made from its record for a draw ([`HostHeap::mirror`]: how a draw and the heap pass make the title's
/// slots a program picks from the heap by index) of a raw view 4 bytes past 16 in the fed heap's copy says the view's
/// shift, 4, in the bias bits of its word in the heap's table of strides, as a slot made in place or copied from a
/// list's own does. `note_buffer` writes that word first with no shift; the making writes it again with the shift.
/// Red with that second write dropped: the word said no shift, and a pick of the slot read 4 bytes early.
#[test]
fn a_title_slot_made_from_its_record_says_the_shift_of_a_raw_view_off_16_bytes_in_the_fed_heap() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::a_title_slot_made_from_its_record_says_the_shift_of_a_raw_view_off_16_bytes_in_the_fed_heap",
        true,
    ) {
        return;
    }
    let Some((start, _fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return; // there a slot's bias bits are its twin's (above)
    }
    let view = untyped(false, start + BASE, 0, 0, 8);
    let heap = HostHeap::new(false, 4).expect("a host view heap");
    let mut record = [0u32; 8];
    crate::descriptor::record(record.as_mut_ptr() as u64, view.clone());
    assert_eq!(heap.mirror(0, record.as_ptr() as u64, true), Some(view.clone()), "the record's view, made for a draw");
    assert_eq!(stride_word(&heap, 0), with_twin_bias(view_stride_word(&view), 4), "the slot's word says the shift");
}

/// A list's single slot ([`HostHeap::make_held`]: how a list names a view it stages no view of, `crate::draw`'s lists)
/// made from a raw view 4 bytes past 16 in the fed heap's copy shows the copy's buffer and says the view's shift, 4, in
/// the bias bits of its word in the heap's table of strides, which a list's raw reads through the slot add. Red with
/// the shift left out of that word: a list's raw read of the slot read 4 bytes early.
#[test]
fn a_lists_single_slot_says_the_shift_of_a_raw_view_off_16_bytes_in_the_fed_heap() {
    if !alone(
        "descriptor::host::fed_raw_window_tests::a_lists_single_slot_says_the_shift_of_a_raw_view_off_16_bytes_in_the_fed_heap",
        true,
    ) {
        return;
    }
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |_| ()) else {
        return; // no host GPU
    };
    if twins() {
        return;
    }
    let view = untyped(false, start + BASE, 0, 0, 8);
    let heap = HostHeap::new(false, 4).expect("a host view heap");
    let slot = heap.dynamic(1).expect("a dynamic slot");
    let kept = heap.make_held(slot, &view).expect("made on a buffer");
    assert_eq!(kept.as_raw(), fed.buffer.as_raw(), "made on the fed heap's copy");
    assert_eq!(stride_word(&heap, slot), with_twin_bias(view_stride_word(&view), 4), "the slot's word says the shift");
}

/// End to end on the card: a program that reads a raw view of the fed heap 4 bytes past 16 through the slot of a view
/// heap that shows it, adding the shift held in the bias bits of the slot's word in the heap's table of strides (what a
/// translated program does on a host without raw twins: `t<SLOT_SHIFTS>` is that table there), reads the card
/// buffer's bytes at the view's place (those the feed brought up and shaders wrote there), not title memory's: title
/// memory holds other bytes there. A slot made in place ([`HostHeap::make_at`]), one copied from a list's own
/// descriptors ([`HostHeap::make_listed`]), a list's single slot ([`HostHeap::make_held`]) and a title slot made from
/// its record for a draw ([`HostHeap::mirror`]) read the same. Red before: the view was made on a copy of its own bytes
/// (a mirror of title memory, never brought up to date here); with the raw window but a copied slot's word without its
/// shift, the copied slot read 4 bytes early, and so did the title slot with `mirror`'s write of the shift dropped.
#[test]
fn a_dispatch_reads_a_raw_view_off_16_bytes_in_the_fed_heap_where_the_card_holds_it() {
    const PROGRAM: &str = r#"
#define RS "DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), RootConstants(num32BitConstants=1, b0), SRV(t1)"
ByteAddressBuffer view : register(t0);
RWByteAddressBuffer result : register(u0);
ByteAddressBuffer strides : register(t1);
cbuffer Slot : register(b0) { uint slot; };
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void main() {
    uint shift = (strides.Load(slot * 4) >> 24) & 15;
    result.Store4(0, view.Load4(shift));
    result.Store4(16, view.Load4(16 + shift));
}
"#;
    if !alone(
        "descriptor::host::fed_raw_window_tests::a_dispatch_reads_a_raw_view_off_16_bytes_in_the_fed_heap_where_the_card_holds_it",
        true,
    ) {
        return;
    }
    // Title memory: its own words.
    let title = |i: usize| 0x3F00_0000u32 + i as u32;
    let Some((start, fed)) = crate::heapfeed::fed_alone(PART, |memory| {
        for (i, word) in memory.chunks_exact_mut(4).enumerate() {
            word.copy_from_slice(&title(i).to_le_bytes());
        }
    }) else {
        return; // no host GPU
    };
    if twins() {
        return;
    }
    let host = host().expect("a host");
    // The card's bytes from the 16 bytes below the view's place: the 4 bytes before the view, then its eight dwords.
    let card: [u32; 12] = std::array::from_fn(|i| 0x4000_0001 + i as u32);
    let (upload, data) = host.shared_buffer(256).expect("an upload buffer");
    let (out, result) = host.shared_buffer(256).expect("a result buffer");
    // SAFETY: a mapped buffer of 256 bytes.
    unsafe { data.cast::<[u32; 12]>().write(card) };
    // The first fill of the card buffer (title memory, queued when the copy was made) goes up ahead of this list, which
    // then writes the card's bytes over the view's place.
    let list = host.new_list().expect("a host list");
    // SAFETY: live buffers, inside both.
    unsafe { list.list.CopyBufferRegion(&fed.buffer, BASE - 4, &upload, 0, 48) };
    list.close();
    host.execute(&[&list]);
    let view = untyped(false, start + BASE, 0, 0, 8);
    let heap = HostHeap::new(false, 4).expect("a host view heap");
    let first = heap.dynamic(4).expect("four visible descriptor slots");
    // The result's slot.
    let out_at = first + 3;
    // In place, and from a list's own descriptors (the same recording and record: made, then copied).
    heap.make_at(first, &view);
    let mut record = [0u32; 8];
    crate::descriptor::record(record.as_mut_ptr() as u64, view.clone());
    assert!(heap.make_listed(1, [record[0], record[1], record[2]], first + 1).is_some(), "the view made from the list's own");
    flush_listed();
    // A list's single slot, and title slot 0 made from the record for a draw.
    let _held = heap.make_held(first + 2, &view).expect("the single slot made on a buffer");
    assert_eq!(heap.mirror(0, record.as_ptr() as u64, true), Some(view.clone()), "the title slot made from its record");
    let raw_out = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV { FirstElement: 0, NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
        },
    };
    let code = crate::host::compile(PROGRAM, s!("main"), s!("cs_5_1")).expect("the program");
    let strides = heap.strides_gpu().expect("the view heap's table of strides");
    let at = (BASE / 4) as usize;
    let title_there: [u32; 8] = std::array::from_fn(|i| title(at + i));
    for slot in [first, first + 1, first + 2, 0] {
        // SAFETY: live objects; the code holds its root signature and lives through the pipeline's creation; the
        // mapped result is written by the dispatch that has run.
        let got = unsafe {
            result.cast::<[u32; 8]>().write([0xDEAD_BEEF; 8]);
            host.device.CreateUnorderedAccessView(&out, None::<&ID3D12Resource>, Some(&raw_out), heap.cpu(out_at));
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
            list.list.SetDescriptorHeaps(&[Some(heap.heap.clone())]);
            list.list.SetComputeRootSignature(&root);
            list.list.SetPipelineState(&pipeline);
            list.list.SetComputeRootDescriptorTable(0, heap.gpu_handle(slot));
            list.list.SetComputeRootDescriptorTable(1, heap.gpu_handle(out_at));
            list.list.SetComputeRoot32BitConstants(2, 1, std::ptr::from_ref(&slot).cast(), 0);
            list.list.SetComputeRootShaderResourceView(3, strides);
            list.list.Dispatch(1, 1, 1);
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().expect("the device ran the dispatch");
            result.cast::<[u32; 8]>().read_volatile()
        };
        let want: [u32; 8] = std::array::from_fn(|i| card[1 + i]);
        assert_eq!(got, want, "slot {slot}: the card's bytes at the view's place (title memory there: {title_there:x?})");
    }
}
