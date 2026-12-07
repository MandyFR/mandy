//! Tests of the lists of view slots (`super`).

use super::{Lasts, Steady, buffer_steady, lasts_of, texture_steady};
use leonida_shader::ResourceType;

/// A read through a copy refreshed for the list stands until the list's refreshes are emptied; unordered access
/// through it is declared at every use. A copy the list only holds stands while the list does (its writes too where
/// they stay, the fed heap); a buffer object's stands until a write lock opens, its unordered access declared at every
/// use as any copy's whose writes do not stay.
#[test]
fn a_buffer_views_answer_follows_its_copy() {
    use ResourceType::{Cbv, Srv, Uav};
    for kind in [Srv, Cbv] {
        assert_eq!(buffer_steady(kind, false, false, false), Some(Steady::Read), "{kind:?}: a refreshed copy");
        assert_eq!(buffer_steady(kind, true, false, false), Some(Steady::Held { writes: false }), "{kind:?}: held");
        assert_eq!(buffer_steady(kind, true, false, true), Some(Steady::Held { writes: true }), "{kind:?}: the fed heap");
        assert_eq!(buffer_steady(kind, true, true, false), Some(Steady::Object), "{kind:?}: a buffer object's");
    }
    assert_eq!(buffer_steady(Uav, false, false, false), None, "declared at every use");
    assert_eq!(buffer_steady(Uav, true, false, false), None, "held, its writes declared at every use");
    assert_eq!(buffer_steady(Uav, true, true, false), None, "a buffer object's, its writes declared");
    assert_eq!(buffer_steady(Uav, true, false, true), Some(Steady::Held { writes: true }), "the fed heap's writes stay");
}

/// A texture's read stands until a texture of the list is written, unless the view is one the title placed, an
/// alias's copy or a view of a depth texture; with no host copy there is nothing that stands.
#[test]
fn a_texture_read_stands_but_for_placed_alias_and_depth() {
    assert!(texture_steady(true, false, false, false));
    assert!(!texture_steady(false, false, false, false), "no host copy");
    assert!(!texture_steady(true, true, false, false), "a view the title placed");
    assert!(!texture_steady(true, false, true, false), "an alias's copy");
    assert!(!texture_steady(true, false, false, true), "a depth texture");
}

/// How long each answer's work stands, and with no answer: until the counts move (owed at every read).
#[test]
fn each_answer_lasts_as_its_kind() {
    assert_eq!(Steady::Read.lasts(), Lasts::Counts);
    assert_eq!(Steady::Any.lasts(), Lasts::Counts);
    assert_eq!(Steady::Texture.lasts(), Lasts::Counts);
    assert_eq!(Steady::Held { writes: false }.lasts(), Lasts::List);
    assert_eq!(Steady::Held { writes: true }.lasts(), Lasts::List);
    assert_eq!(Steady::Object.lasts(), Lasts::Opening);
    assert_eq!(lasts_of(None), Lasts::Counts);
    assert_eq!(lasts_of(Some(Steady::Object)), Lasts::Opening);
    assert_eq!(lasts_of(Some(Steady::Held { writes: false })), Lasts::List);
}

/// A view of nothing (the title's null views) needs nothing now or later, whatever its kind, and the list records
/// nothing for it.
#[test]
fn a_view_of_nothing_is_ready_for_any_use() {
    let Some(host) = crate::host::host() else {
        return; // no host GPU
    };
    let list = host.new_list().expect("a host list");
    for (view, kind) in [
        (crate::descriptor::View::Shader(0, None), ResourceType::Srv),
        (crate::descriptor::View::Unordered(0, 0, None), ResourceType::Uav),
    ] {
        assert_eq!(super::readable_staged(&list, kind, &view, None), Some(Steady::Any), "{view:?}");
    }
    assert!(!list.has_recorded_work());
    list.close();
}

/// Bits set are found, bits not set are not, past the first word too; emptying clears every word set since.
#[test]
fn bits_are_set_found_and_emptied() {
    let mut bits = super::Bits::default();
    assert!(!bits.test(0) && !bits.test(1000));
    for n in [0, 63, 64, 1000] {
        bits.set(n);
    }
    assert!([0, 63, 64, 1000].iter().all(|&n| bits.test(n)));
    assert!(!bits.test(1) && !bits.test(65) && !bits.test(999));
    bits.clear();
    assert!(![0, 63, 64, 1000].iter().any(|&n| bits.test(n)));
    bits.set(5);
    assert!(bits.test(5));
}

/// An entry keeps its index and class through a walk; the walk puts what its word is, whether its work is owed and
/// how long its work stands in their bits, each read back as written, with nothing of the walk before left.
#[test]
fn a_walk_puts_the_words_kind_and_its_work_in_the_entry() {
    use super::{Entry, OWED, Own, entry_kind, walked};
    use crate::tablefill::{CBV, CLASS_SHIFT, INDEX, SRV, UAV};
    for (class, kind) in [(SRV, ResourceType::Srv), (UAV, ResourceType::Uav), (CBV, ResourceType::Cbv)] {
        let e = 1234 | class << CLASS_SHIFT;
        assert_eq!(entry_kind(e), kind);
        for own in [Own::None, Own::View, Own::Refused, Own::Place] {
            for lasts in [Lasts::Counts, Lasts::Opening, Lasts::List] {
                for owed in [false, true] {
                    // (Over an entry walked another way before.)
                    let before = walked(e, &Entry { word: 0, owed: !owed, lasts: Lasts::List, own: Own::Place });
                    let w = walked(before, &Entry { word: 0, owed, lasts, own });
                    assert_eq!(w & INDEX, 1234);
                    assert_eq!(entry_kind(w), kind);
                    assert_eq!((Own::of(w), Lasts::of(w), w & OWED != 0), (own, lasts, owed));
                }
            }
        }
    }
}

/// The owed entries are counted and are bits by their slot of the table, past 64 too.
#[test]
fn owed_entries_are_bits_by_slot() {
    use super::{Built, OWED};
    let mut b = Built { words: vec![0; 130], entries: vec![3, 70 | OWED, 129 | OWED, 5], ..Built::default() };
    b.owe();
    assert_eq!(b.owed, 2);
    assert!(b.owes(70) && b.owes(129));
    assert!(!b.owes(3) && !b.owes(5) && !b.owes(500));
    b.entries[1] &= !OWED;
    b.owe();
    assert_eq!(b.owed, 1);
    assert!(!b.owes(70));
}

/// A stage reads the entries it names and those picked beside them.
#[test]
fn a_stage_reads_what_it_names_and_picks() {
    let named = [Some(ResourceType::Srv), None, Some(ResourceType::Uav)];
    let reads = super::Reads { named: &named, bits: &[0b101], picks: &[1, 7] };
    assert!(reads.names(0) && !reads.names(1) && reads.names(2) && !reads.names(9));
    assert!(reads.has(0) && reads.has(1) && reads.has(2) && reads.has(7));
    assert!(!reads.has(3) && !reads.has(8));
}

/// The entries of a table that lie in its heap are the first so many: up to the heap's end, counting an entry that
/// begins before it.
#[test]
fn the_entries_in_the_heap_are_those_before_its_end() {
    let h = crate::descriptor::test_heap(0, 10, false);
    let heap = crate::descriptor::heap(h);
    let start = heap.handle(0).expect("slot 0");
    assert_eq!(heap.end(), start + 10 * 32);
    assert_eq!(super::entries_in(heap, start), 10);
    assert_eq!(super::entries_in(heap, start + 7 * 32), 3);
    assert_eq!(super::entries_in(heap, start + 9 * 32), 1);
    assert_eq!(super::entries_in(heap, start + 10 * 32), 0);
    // (Each of the first so many lies in the heap, the next does not.)
    let table = start + 4 * 32;
    let n = super::entries_in(heap, table);
    assert!((0..n).all(|k| heap.index(table + u64::from(k) * 32).is_some()));
    assert!(heap.index(table + u64::from(n) * 32).is_none());
}

/// What a list's bits say is ready: a buffer view read until the list's refreshes are emptied (and not for unordered
/// access), a held copy's while the list stands (its writes where they stay), a buffer object's until a write lock
/// opens, a texture's read until a texture of the list is written, a view of nothing for any use; all of it again at
/// another list (a reset) and at another serial, named or not.
#[test]
fn what_the_bits_say_is_ready_stands_until_its_event() {
    let Some(host) = crate::host::host() else {
        return; // no host GPU
    };
    use ResourceType::{Srv, Uav};
    let list = host.new_list().expect("a host list");
    let mut seen = super::Seen::default();
    seen.begin(&list, 1);
    seen.objects_now();
    seen.made_ready(&list, 1, Steady::Read);
    seen.made_ready(&list, 2, Steady::Held { writes: false });
    seen.made_ready(&list, 3, Steady::Held { writes: true });
    seen.made_ready(&list, 4, Steady::Object);
    seen.made_ready(&list, 5, Steady::Texture);
    seen.made_ready(&list, 6, Steady::Any);
    seen.named.set(1);
    let state = |seen: &mut super::Seen| {
        [
            seen.ready(&list, 1, Srv, false),
            seen.ready(&list, 1, Uav, false),
            seen.ready(&list, 2, Srv, false),
            seen.ready(&list, 2, Uav, false),
            seen.ready(&list, 3, Uav, false),
            seen.ready(&list, 4, Srv, false),
            seen.ready(&list, 5, Srv, true),
            seen.ready(&list, 5, Uav, true),
            seen.ready(&list, 6, Uav, false),
            seen.ready(&list, 6, Srv, true),
        ]
    };
    use Lasts::{Counts, List, Opening};
    let all = [Some(Counts), None, Some(List), None, Some(List), Some(Opening), Some(Counts), None, Some(Counts), Some(Counts)];
    assert_eq!(state(&mut seen), all);
    // The list's refreshes emptied (a step that writes title memory): the read and the view of nothing's buffer bits.
    list.defer(|| {});
    let counts = (seen.buffers_emptied, seen.textures_emptied, seen.objects_emptied);
    let mut after = all;
    after[0] = None;
    after[8] = None;
    assert_eq!(state(&mut seen), after);
    assert_eq!((seen.buffers_emptied, seen.textures_emptied, seen.objects_emptied), (counts.0 + 1, counts.1, counts.2));
    // A texture of the list written: the textures' bits.
    list.texture_written_for_test();
    after[6] = None;
    after[9] = None;
    assert_eq!(state(&mut seen), after);
    // A write lock opened on a buffer object: the objects' bits, at the next bind's look.
    crate::event_bufobj::lock_opened(&crate::event_bufobj::Object::new(0, 0, 0, 0, crate::event_bufobj::Heap::WcHeap, false));
    assert_eq!(state(&mut seen), after, "not before the bind's look");
    seen.objects_now();
    after[5] = None;
    assert_eq!(state(&mut seen), after);
    // Held copies stand while the list does; at another serial nothing stands, and nothing is named.
    assert!(seen.named.test(1));
    seen.begin(&list, 2);
    assert!(state(&mut seen).iter().all(Option::is_none));
    assert!(!seen.named.test(1));
    // At another list (a reset) the made-readable bits go, the named ones stay.
    seen.made_ready(&list, 2, Steady::Held { writes: false });
    seen.named.set(2);
    list.close();
    list.reset();
    seen.begin(&list, 2);
    assert_eq!(seen.ready(&list, 2, Srv, false), None);
    assert!(seen.named.test(2));
}

/// A list is another at each reset (its id), and counts a texture's move from another use to one that writes it,
/// not its first use in the list nor a move to a read.
#[test]
fn a_list_counts_the_writes_of_its_textures() {
    let Some(host) = crate::host::host() else {
        return; // no host GPU
    };
    // A texture of the title's (16x16, R8G8B8A8, unordered access allowed) in memory of the test's.
    let at = Box::leak(vec![0u8; 1 << 16].into_boxed_slice()).as_ptr() as u64;
    #[repr(C, align(8))]
    struct Words([u32; 14]);
    let words = Words([3, 0, 0, 0, 16, 0, 16, 1 | 1 << 16, 28, 1, 0, 0x105, 4, 0]);
    let iid = [0xbe, 0x42, 0x64, 0x69, 0x2e, 0xa7, 0x59, 0x40, 0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad];
    let mut texture: crate::object::This = std::ptr::null();
    let made = crate::resource::create_at_address(std::ptr::null(), at, words.0.as_ptr().cast(), 0, std::ptr::null(), &iid, &mut texture);
    assert_eq!(made, 0, "a texture");
    let list = host.new_list().expect("a host list");
    const READ: u32 = 0x40 | 0x80;
    const UNORDERED: u32 = 0x8;
    let writes = list.texture_writes();
    crate::list::uses(&list, texture, UNORDERED);
    assert_eq!(list.texture_writes() - writes, 0, "the list's first use");
    crate::list::uses(&list, texture, READ);
    assert_eq!(list.texture_writes() - writes, 0, "to a read");
    crate::list::uses(&list, texture, UNORDERED);
    assert_eq!(list.texture_writes() - writes, 1, "from a read to a write");
    crate::list::uses(&list, texture, UNORDERED);
    assert_eq!(list.texture_writes() - writes, 1, "no move");
    let id = list.id();
    list.close();
    list.reset();
    assert_ne!(list.id(), id, "another list after its reset");
    assert!(crate::host::writes_texture(0x4) && crate::host::writes_texture(0x400) && !crate::host::writes_texture(READ));
}

/// With the event memory on, a root slot takes what describes the table bound there: a fill noted on the thread is
/// a new transient table (whether a list stood there before is kept for a build from it); the same table bound again
/// with no fill stays what it was; another table with no fill is what the persistent tables say (here nothing). With
/// the event memory off the slots are not kept.
#[test]
fn a_root_slot_takes_what_describes_its_table() {
    use crate::tablefill::{Described, filled};
    let layout = Box::leak(vec![0u8; 24].into_boxed_slice()).as_ptr() as u64;
    let mut state = super::super::State::default();
    state.set_table(false, 2, 0x4000);
    assert!(state.table_slots[0].is_empty(), "the event memory off");
    crate::event_memory::ON_IN_TEST.set(true);
    filled(0x4000, layout);
    state.set_table(false, 2, 0x4000);
    let at = &state.table_slots[0][2];
    assert_eq!((at.table, at.described, at.built.prior), (0x4000, Described::Transient(layout), false));
    state.table_slots[0][2].built.made = true;
    state.set_table(false, 2, 0x4000);
    assert_eq!(state.table_slots[0][2].described, Described::Transient(layout), "bound again, no fill");
    assert!(state.table_slots[0][2].built.made, "its list stands");
    filled(0x4000, layout);
    state.set_table(false, 2, 0x4000);
    let at = &state.table_slots[0][2];
    assert!(at.built.prior && !at.built.made, "a new fill: the list before stood");
    state.set_table(false, 2, 0x4100);
    assert_eq!(state.table_slots[0][2].described, Described::None);
    filled(0x5000, layout);
    state.set_table(true, 0, 0x5000);
    assert_eq!(state.table_slots[1][0].described, Described::Transient(layout), "the compute side's own");
    crate::event_memory::ON_IN_TEST.set(false);
}

/// A list's single slots are taken sixteen at a time, each run held with its dynamic slots, and given back when the
/// list has run, with the views of its chunks and its null constants' slot.
#[test]
fn single_slots_are_taken_sixteen_at_a_time_and_given_back() {
    let Some(_) = crate::host::host() else {
        return; // no host GPU
    };
    let h = crate::descriptor::test_heap(0, 4, true);
    let Some(host) = crate::descriptor::heap(h).host() else {
        return;
    };
    let key = h as usize;
    let mut state = super::super::State::default();
    let taken: Vec<u32> = (0..17).filter_map(|_| state.single(key, host)).collect();
    assert_eq!(taken.len(), 17);
    let mut distinct = taken.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 17, "each slot once");
    assert!(taken.iter().all(|&i| i >= host.count()), "past the title's slots");
    assert_eq!(state.dynamic.iter().map(|d| d.3).collect::<Vec<_>>(), [16, 16], "two runs of sixteen");
    assert_eq!(taken[1], taken[0] + 1, "in order within a run");
    let null = state.null_constants(key, host).expect("a slot");
    assert_eq!(state.null_constants(key, host), Some(null), "one a list");
    state.tables_done();
    assert!(state.dynamic.is_empty() && state.singles.1.is_empty() && state.list_views.is_empty());
}

/// Lists put in a list's scratch memory lie in a chunk read through one raw view of the whole chunk at a single slot
/// of the list's (made once a chunk); their words are where `place` says; the null constants' slot is a raw view of
/// nothing.
#[test]
fn lists_lie_in_a_chunk_read_through_one_raw_view() {
    let Some(device) = crate::host::host() else {
        return; // no host GPU
    };
    let h = crate::descriptor::test_heap(0, 4, true);
    let Some(host) = crate::descriptor::heap(h).host() else {
        return;
    };
    let key = h as usize;
    let list = device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    let (chunk, offset) = state.put(&list, key, host, &[7, 8, 9]).expect("room");
    let (again, at) = state.put(&list, key, host, &[10]).expect("room");
    assert_eq!(again, chunk, "the same chunk");
    assert!(at >= offset + 12, "after the first");
    assert_eq!(state.list_views.len(), 1, "one view a chunk");
    let (_, _, to) = state.place(&list, key, host, 2).expect("room");
    // SAFETY: room for two words of the list's scratch memory, ours.
    unsafe { to.copy_from_nonoverlapping([11u32, 12].as_ptr(), 2) };
    // SAFETY: as above, read back.
    assert_eq!(unsafe { [to.read(), to.add(1).read()] }, [11, 12]);
    // The view of the chunk, against a raw view of the whole chunk made at another slot.
    let view = state.list_views[&(key, chunk)];
    let (buffer, ..) = list.scratch_view(4).expect("room");
    use windows::core::Interface;
    assert_eq!(buffer.as_raw() as usize, chunk, "the same chunk again");
    // SAFETY: a live buffer.
    let width = unsafe { buffer.GetDesc() }.Width;
    let (reference, null_reference) = (state.single(key, host).expect("a slot"), state.single(key, host).expect("a slot"));
    host.raw_at(reference, &buffer, 0, width);
    host.null_raw_at(null_reference);
    let null = state.null_constants(key, host).expect("a slot");
    let bytes = |slot: u32| host.slot_bytes_for_test(slot);
    if let (Some(v), Some(r), Some(n), Some(nr)) = (bytes(view), bytes(reference), bytes(null), bytes(null_reference)) {
        assert_eq!(v, r, "a raw view of the whole chunk");
        assert_eq!(n, nr, "a raw view of nothing");
        assert_ne!(v, n);
    }
    state.tables_done();
    list.close();
}
