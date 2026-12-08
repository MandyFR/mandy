//! Buffer views as the model makes them (its `buffer_srv_on` and `buffer_uav`): one whose elements run past its buffer
//! is cut to the buffer (`elements_inside`), and a typed shader view of a typeless format of 32-bit channels is made in
//! its float format (`typeless_as_float`). The tests of a making run alone in a child process of their own
//! (`crate::shadow::alone`), over a host copy of title memory of the test's (the event memory off) or over a fed heap of
//! the test's (on, `crate::heapfeed::fed_alone`).

use windows::core::Interface;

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
