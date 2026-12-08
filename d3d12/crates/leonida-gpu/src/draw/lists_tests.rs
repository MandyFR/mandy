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

/// A texture of the title's (16x16, R8G8B8A8, unordered access allowed) in memory of the test's.
fn title_texture() -> crate::object::This {
    let at = Box::leak(vec![0u8; 1 << 16].into_boxed_slice()).as_ptr() as u64;
    #[repr(C, align(8))]
    struct Words([u32; 14]);
    let words = Words([3, 0, 0, 0, 16, 0, 16, 1 | 1 << 16, 28, 1, 0, 0x105, 4, 0]);
    let iid = [0xbe, 0x42, 0x64, 0x69, 0x2e, 0xa7, 0x59, 0x40, 0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad];
    let mut texture: crate::object::This = std::ptr::null();
    let made = crate::resource::create_at_address(std::ptr::null(), at, words.0.as_ptr().cast(), 0, std::ptr::null(), &iid, &mut texture);
    assert_eq!(made, 0, "a texture");
    texture
}

/// A use of a staged texture view reads the host side its staged view kept (`TextureUse::side`), not one asked
/// again: its host copy is what the list moves and what says the read stands. A side kept with no copy moves nothing
/// and stands not, though the texture has a copy now; the side as a use finds it moves the copy and stands.
#[test]
fn a_staged_texture_views_use_reads_the_side_it_kept() {
    use crate::descriptor::host::TextureSide;
    let Some(host) = crate::host::host() else {
        return; // no host GPU
    };
    let texture = title_texture();
    let list = host.new_list().expect("a host list");
    const READ: u32 = 0x40 | 0x80;
    let read = crate::descriptor::View::Shader(texture as usize, None);
    let write = crate::descriptor::View::Unordered(texture as usize, 0, None);
    let found = TextureSide::of(&read, false);
    assert!(found.copy.is_some(), "a host copy");
    let none = TextureSide::default();
    crate::list::uses(&list, texture, READ);
    let writes = list.texture_writes();
    super::super::texture_readable(&list, ResourceType::Uav, &write, false, true, Some(&none));
    assert_eq!(list.texture_writes(), writes, "a side with no copy: nothing moved");
    let stands = super::super::texture_readable(&list, ResourceType::Srv, &read, false, true, Some(&none)).1;
    assert!(!stands, "a side with no copy: the read stands not");
    let found_write = TextureSide::of(&write, false);
    super::super::texture_readable(&list, ResourceType::Uav, &write, false, true, Some(&found_write));
    assert_eq!(list.texture_writes(), writes + 1, "the kept copy moved to a write");
    let stands = super::super::texture_readable(&list, ResourceType::Srv, &read, false, true, Some(&found)).1;
    assert!(stands, "the kept copy: the read stands until a texture of the list is written");
    list.close();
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

/// A structured buffer view of 8-byte elements, placed in memory of the test's on 64 KiB kept for the run (title memory
/// past 1 TiB, as the host's: a record of it is a table entry).
fn placed_buffer_view() -> crate::descriptor::View {
    let memory: &'static [u8] = vec![0u8; 3 << 16].leak();
    let at = (memory.as_ptr() as u64).next_multiple_of(64 << 10);
    let mut resource = [0u32; 14];
    resource[0] = 1;
    resource[4] = 4096;
    let mut desc = [0u32; 16];
    desc[..9].copy_from_slice(&[0, 1, 5768, 0, 1, 0, 64, 8, 0]);
    (desc[10], desc[11]) = (at as u32, (at >> 32) as u32);
    crate::descriptor::View::Placed(false, resource, desc)
}

/// A table of `n` slots of records in memory of the test's (32 bytes each, as a view heap's), kept for the run.
fn records(n: usize) -> u64 {
    Box::leak(vec![0u8; 32 * n].into_boxed_slice()).as_ptr() as u64
}

/// An entry past the heap's end names the null slot: nothing owed, standing while the list does; its read is none.
#[test]
fn an_entry_past_the_heap_names_the_null_slot() {
    let Some(device) = crate::host::host() else {
        return; // no host GPU
    };
    let Some(host) = crate::descriptor::host::staged_test_heap() else {
        return;
    };
    let list = device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    let e = state.list_entry(&list, None, host, 1, true, 0, ResourceType::Srv, true, None).expect("an entry");
    assert_eq!((e.word, e.owed, e.lasts, e.own), (host.title_null(), false, Lasts::List, super::Own::None));
    assert_eq!(state.read_entry(&list, None, e.word, 0, ResourceType::Srv), Some(Lasts::List));
    list.close();
}

/// A record staged here is taken at the list's first entry of it, its word the staged slot, named by the list; the
/// next entry of it names the same slot with one load, its memory's work standing (a refresh stands until the list's
/// refreshes are emptied); a read of the entry then has nothing owed. The same record where the heap is not the staged
/// one gets a single slot of the list's own whose resource the list holds, and a walk again keeps it. (The very first
/// take of a view whose host copy is made while it is made, a window of memory here, is used once and made again at
/// the next: the making of the copy is a change that meets it, the model's `MetWhileMade`; the test takes it once
/// before.)
#[test]
fn a_staged_record_is_taken_once_then_named_with_one_load() {
    let _one = crate::descriptor::stage::tests::ONE_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = crate::host::host() else {
        return; // no host GPU
    };
    let Some(host) = crate::descriptor::host::staged_test_heap() else {
        return;
    };
    crate::event_memory::ON_IN_TEST.set(true);
    let table = records(1);
    crate::descriptor::record_for_test(table, placed_buffer_view());
    assert!(crate::descriptor::staged_record(table).is_some(), "a record of eight words");
    let list = device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    let live = state.live.begin();
    state.seen.begin(&list, live);
    let kind = ResourceType::Srv;
    let _settle = state.list_entry(&list, Some(0), host, 1, true, table, kind, true, None).expect("an entry");
    let moved = crate::descriptor::stage::moved();
    let first = state.list_entry(&list, Some(0), host, 1, true, table, kind, true, None).expect("an entry");
    let n = crate::descriptor::stage::numbered(first.word).expect("a staged slot");
    assert_eq!(first.own, super::Own::None);
    assert!(state.seen.named.test(n), "named by the list");
    assert!(!first.owed, "a refresh stands");
    assert_eq!(first.lasts, Lasts::Counts);
    let again = state.list_entry(&list, Some(0), host, 1, true, table, kind, true, None).expect("an entry");
    assert_eq!((again.word, again.owed), (first.word, false), "the same slot, nothing owed");
    assert_eq!(state.read_entry(&list, Some(0), first.word, table, kind), Some(Lasts::Counts));
    assert_eq!(crate::descriptor::stage::moved(), moved, "nothing moved since");
    // The heap is not the staged one here: a single slot of the list's own.
    let held = state.held.len();
    let single = state.list_entry(&list, Some(0), host, 1, false, table, kind, true, None).expect("an entry");
    assert_eq!(single.own, super::Own::View);
    assert!(crate::descriptor::stage::numbered(single.word).is_none(), "not a staged slot");
    assert_eq!(state.held.len(), held + 1, "its resource held by the list");
    let kept = state.list_entry(&list, Some(0), host, 1, false, table, kind, true, Some((super::Own::View, single.word)));
    assert_eq!(kept.map(|e| e.word), Some(single.word), "a walk again keeps the slot");
    assert_eq!(state.held.len(), held + 1, "nothing made again");
    state.tables_done();
    crate::event_memory::ON_IN_TEST.set(false);
    list.close();
}

/// A table's null constant view reads zeros through the list's slot of nothing; a constant view's bytes are read
/// through a raw view of them at a single slot of the list's own, filled when the list is submitted; both are the
/// list's own place, standing while it does, and a walk again keeps the place.
#[test]
fn a_tables_constants_are_read_at_a_place_of_the_lists_own() {
    let Some(device) = crate::host::host() else {
        return; // no host GPU
    };
    let h = crate::descriptor::test_heap(0, 4, true);
    let Some(host) = crate::descriptor::heap(h).host() else {
        return;
    };
    let key = h as usize;
    let table = records(2);
    let constants: &'static [u8] = vec![5u8; 256].leak();
    crate::descriptor::record_for_test(table, crate::descriptor::View::Constant(0, 0));
    crate::descriptor::record_for_test(table + 32, crate::descriptor::View::Constant(constants.as_ptr() as u64, 64));
    let list = device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    let kind = ResourceType::Cbv;
    let null = state.list_entry(&list, Some(0), host, key, false, table, kind, true, None).expect("an entry");
    assert_eq!(Some(null.word), state.null_constants(key, host), "the slot of nothing");
    assert_eq!((null.own, null.lasts, null.owed), (super::Own::Place, Lasts::List, false));
    assert!(!list.has_recorded_work());
    let bytes = state.list_entry(&list, Some(1), host, key, false, table + 32, kind, true, None).expect("an entry");
    assert_eq!((bytes.own, bytes.lasts, bytes.owed), (super::Own::Place, Lasts::List, false));
    assert!(bytes.word >= host.count() && bytes.word != null.word, "a single slot of the list's own");
    assert!(list.has_recorded_work(), "the bytes filled at the submission");
    let kept = state.list_entry(&list, Some(1), host, key, false, table + 32, kind, true, Some((super::Own::Place, bytes.word)));
    assert_eq!(kept.map(|e| e.word), Some(bytes.word));
    assert_eq!(state.read_entry(&list, Some(1), bytes.word, table + 32, kind), Some(Lasts::List));
    state.tables_done();
    list.close();
}

/// A table's constants are read in the heap view exactly where the model reads them there. The model's test is
/// `heapfeed::holds`, then its `Memo::find` (whose answer for bytes the fed heap holds is `heapfeed::copy_holding`,
/// with no lookup; else `shadow::find`), then `Shadow::fed`, then an offset in the heap view; ours' finds the copy by
/// `copy_holding` alone. Before the fed heap's copy is made (if no test of the run made it first) and after, at its
/// start, inside it, at its last 16 bytes, across its end, before it and off 16 bytes: ours' reads the constants in the
/// heap view at their offset (`Constants::InHeap`) exactly where the model's test finds the fed copy and an offset.
#[test]
fn a_tables_constants_are_read_in_the_heap_view_where_the_models_test_finds_them() {
    use crate::heapfeed;
    const K64: u64 = 1 << 16;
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
    let single = state.single(key, host).expect("a single slot");
    let model = |address: u64, size: u32| {
        let len = u64::from(size);
        heapfeed::holds(address, len)
            && heapfeed::copy_holding(address, len)
                .cloned()
                .or_else(|| crate::shadow::find(address, len))
                .is_some_and(|copy| copy.fed())
            && host.heap_view(address, size).is_some()
    };
    let ours = |address: u64, size: u32| match super::table_constants(&list, host, address, size, (key, single)) {
        Some(super::Constants::InHeap(units)) => Some(units),
        _ => None,
    };
    let places = |start: u64| [(start, 16), (start + 0x120, 64), (start + K64 - 16, 16), (start + K64 - 16, 32), (start - 16, 16), (start + 8, 16)];
    // Title memory of the test's: the fed part 64 KiB of it, with bytes before and after.
    let memory = vec![7u8; 4 * K64 as usize].leak();
    let start = (memory.as_ptr() as u64).next_multiple_of(K64) + K64;
    if heapfeed::card_buffer().is_none() {
        let _range = heapfeed::RangeForTest::new(start, start + K64);
        for (address, size) in places(start) {
            assert!(!model(address, size), "no fed copy yet: the model's test finds none at {:#x}", address - start);
            assert_eq!(ours(address, size), None, "no fed copy yet: ours' reads none in the heap view");
        }
    }
    let Some((fed, _range)) = heapfeed::fed_for_test(start, K64) else {
        return; // no card buffer
    };
    let start = fed.span().0;
    let found: Vec<_> = places(start).into_iter().map(|(address, size)| (model(address, size), ours(address, size))).collect();
    let want = [Some(0), Some(0x12), Some(((K64 - 16) / 16) as u32), None, None, None];
    for (((model, ours), want), (address, size)) in found.iter().zip(want).zip(places(start)) {
        assert_eq!(*ours, want, "ours' answer at {:#x}+{size}", address - start);
        assert_eq!(*model, want.is_some(), "the model's test at {:#x}+{size}", address - start);
    }
    state.tables_done();
    list.close();
}

/// The places a shader moves halves through whose view has an unsigned twin: each entry once, its view and its twin;
/// none for a view of 32-bit floats, nor past the heap.
#[test]
fn the_twins_of_half_views_are_found_once_an_entry() {
    let _one = crate::descriptor::stage::tests::ONE_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let h = crate::descriptor::test_heap(0, 3, false);
    let heap = crate::descriptor::heap(h);
    let table = heap.handle(0).expect("slot 0");
    // A buffer view of R16G16B16A16_FLOAT (10) at entry 1, of R32_FLOAT (41) at entry 2.
    let view = |format: u32| crate::descriptor::View::Shader(0, Some([format, 1, 5768, 0, 0, 0, 0, 0, 0, 0]));
    crate::descriptor::record_for_test(table + 32, view(10));
    crate::descriptor::record_for_test(table + 64, view(41));
    let mut live = crate::descriptor::stage::Live::default();
    live.begin();
    let twins = super::half_twins(heap, &live, table, &[8, 9, 16, 24]);
    assert_eq!(twins.len(), 1);
    let (k, shown, twin) = &twins[0];
    assert_eq!(*k, 1);
    assert_eq!(shown, &view(10));
    assert_eq!(Some(twin.clone()), crate::descriptor::host::half_view(&view(10)));
    live.end();
}

/// A stand-in for a translated program that reads a view table through its list (`leonida_shader::emit`'s contract:
/// the table's user-data dword, shifted right by 5 and with the entry added, is the word of `t<SLOT_TABLES>` that holds
/// the entry's host slot; a table's constants are raw bytes at the slot their word names): it reads two words of
/// entry 2's raw buffer view, two of entry 3's constants, and writes them with the two words to its root UAV of title
/// root parameter 2. The translator's own reads are checked in `leonida-shader` (`lists_tests`); this checks what the
/// binds give such a program.
const LISTED_PROGRAM: &str = r#"
cbuffer User : register(b0, space0) { uint table_dword; };
ByteAddressBuffer lists : register(t249, space1);
RWByteAddressBuffer result : register(u2, space1);
[numthreads(1, 1, 1)]
void main() {
    uint first = table_dword >> 5;
    uint view_word = lists.Load((first + 2) * 4);
    uint constant_word = lists.Load((first + 3) * 4);
    ByteAddressBuffer data = ResourceDescriptorHeap[view_word];
    ByteAddressBuffer constants = ResourceDescriptorHeap[constant_word];
    result.Store4(0, uint4(data.Load(0), data.Load(4), constants.Load(0), constants.Load(4)));
    result.Store2(16, uint2(view_word, constant_word));
}
"#;

/// Compiles `source`'s `main` for compute, shader model 6.6, with the Windows SDK's dxc, if there is one.
fn dxc(source: &str) -> Option<Vec<u8>> {
    let kits = std::fs::read_dir("C:/Program Files (x86)/Windows Kits/10/bin").ok()?;
    let exe = kits.flatten().map(|e| e.path().join("x64/dxc.exe")).filter(|p| p.exists()).max()?;
    let dir = tempfile::tempdir().ok()?;
    let (from, to) = (dir.path().join("a.hlsl"), dir.path().join("a.dxil"));
    std::fs::write(&from, source).ok()?;
    let out = std::process::Command::new(exe).args(["-T", "cs_6_6", "-E", "main", "-Fo"]).arg(&to).arg(&from).output().ok()?;
    if !out.status.success() {
        eprintln!("dxc: {}", String::from_utf8_lossy(&out.stderr));
        return None;
    }
    std::fs::read(&to).ok()
}

/// Memory of the test's on 64 KiB, `bytes` of it, kept for the run (title memory).
fn title_memory(bytes: usize) -> u64 {
    let memory: &'static [u8] = vec![0u8; bytes + (64 << 10)].leak();
    (memory.as_ptr() as u64).next_multiple_of(64 << 10)
}

/// End to end, with the event memory on: a dispatch whose program reads a table's buffer view and constants through
/// its list (`LISTED_PROGRAM`), bound by `State::bind` on a view heap of the title's with the staged region, reads the
/// title's bytes through them: the view's staged slot and the constants' single slot are what its list names, at the
/// user-data dword the bind gives. The list is built at the first bind from the thread's fill of the table, stands at
/// a later one (nothing rebuilt, where it lies), and is taken again once the view's slot may have moved (a change of
/// its memory told), naming the view made again. Alone in a child process with `LEONIDA_EVENT_MEMORY=1` (the region is the first view
/// heap's); skipped without a host GPU, on a host with raw twins (not bound there) and without dxc.
#[test]
fn a_dispatch_reads_a_tables_view_and_constants_through_its_list() {
    use leonida_shader::emit::{HostShader, SLOT_SHIFTS, SLOT_TABLES, UserData};
    use leonida_shader::{RootType, UsedResource};
    const NAME: &str = "draw::lists::tests::a_dispatch_reads_a_tables_view_and_constants_through_its_list";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    assert!(crate::event_memory::on());
    let Some(device) = crate::host::host() else {
        return; // no host GPU
    };
    if !super::bound() {
        eprintln!("a host with raw twins: the lists are not bound, skipped");
        return;
    }
    let Some(dxil) = dxc(LISTED_PROGRAM) else {
        eprintln!("no dxc to compile the stand-in: skipped");
        return;
    };
    // The title's view heap; its host heap is the process's first, which carves the staged region.
    let h = crate::descriptor::test_heap(0, 16, true);
    let heap = crate::descriptor::heap(h);
    let host = heap.host().expect("a host view heap");
    assert!(crate::descriptor::stage::region_in(&host.heap), "the staged region in the view heap");
    // Title memory: the words entry 2's raw view reads, the constants of entry 3, the place the dispatch writes.
    let data = title_memory(4096);
    let constants = title_memory(256);
    let out = title_memory(256);
    // SAFETY: the memory above, ours.
    unsafe {
        (data as *mut [u32; 2]).write([0x1111_2222, 0x3333_4444]);
        (constants as *mut [u32; 4]).write([0x5555_6666, 0x7777_8888, 9, 10]);
    }
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, 4096);
    let mut desc = [0u32; 16];
    // R32_TYPELESS, a buffer, the default mapping, from element 0, 1,024 dwords, raw.
    desc[..9].copy_from_slice(&[39, 1, 5768, 0, 0, 0, 1024, 0, 1]);
    (desc[10], desc[11]) = (data as u32, (data >> 32) as u32);
    let table = heap.handle(0).expect("slot 0");
    crate::descriptor::record_for_test(table + 2 * 32, crate::descriptor::View::Placed(false, resource, desc));
    crate::descriptor::record_for_test(table + 3 * 32, crate::descriptor::View::Constant(constants, 16));
    // The table's layout as the title's fill has it: four slots, a shader resource view at 2, a constant view at 3.
    let layout = {
        let mut bytes = vec![0u8; 32];
        bytes[8] = 4;
        bytes[11] = 1;
        bytes[15] = 1;
        bytes[24..28].copy_from_slice(&(2u32 << 16).to_le_bytes());
        bytes[28..32].copy_from_slice(&(3u32 << 16).to_le_bytes());
        Box::leak(bytes.into_boxed_slice()).as_ptr() as u64
    };
    let shader = crate::pipeline::Shader::translated_for_test_with(
        "compute",
        HostShader {
            stage: leonida_shader::HwStage::Cs,
            dxil,
            user_data: vec![UserData { index: 0, slot: 1, root: RootType::Table, dword: 0 }],
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![SLOT_TABLES, SLOT_SHIFTS],
            root_uavs: vec![2],
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            slot_views: Vec::new(),
            constant_reads: Vec::new(),
            mesh_out: None,
            ray_queries: Default::default(),
        },
        [(ResourceType::Srv, 16), (ResourceType::Cbv, 24)]
            .map(|(kind, dword)| UsedResource {
                kind,
                root: RootType::Table,
                table_offset_dwords: dword,
                lower_bound: 0,
                stride: 0,
                dwords: 8,
                user_data: 0,
                slot: 1,
            })
            .to_vec(),
        true,
    );
    let p = crate::pipeline::host::HostPipeline::new(&[shader], None).expect("a host pipeline");
    assert!(p.stages[0].plan.lists, "a stage that reads its tables through lists");
    let list = device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[h]);
    crate::tablefill::filled(table, layout);
    state.set_table(true, 1, table);
    state.set_view(true, 2, out, 256);
    assert!(state.bind(&list, &p, true), "the first bind: the list built");
    assert!(state.table_slots[1][1].built.made);
    // (The view's first take, its host copy made while it was made, is used once and taken again at the next bind:
    // the making of the copy met it, the model's `MetWhileMade`.)
    assert!(state.bind(&list, &p, true), "the list taken again once");
    let built = &state.table_slots[1][1].built;
    let (words, offset) = (built.words.clone(), built.offset);
    assert!(state.bind(&list, &p, true), "a second bind");
    let built = &state.table_slots[1][1].built;
    assert_eq!((&built.words, built.offset), (&words, offset), "the list stands where it lies");
    // The view's memory changed (a change told): its slot may have moved, the list is taken again at the next bind.
    crate::descriptor::stage::changed(data, data + 4096);
    assert!(state.bind(&list, &p, true), "a third bind");
    let words_after = state.table_slots[1][1].built.words.clone();
    assert_ne!(words_after[2], words[2], "the view made again at another slot");
    assert_eq!(words_after[3], words[3], "the constants' place kept");
    // SAFETY: an open list with the pipeline and roots bound.
    unsafe { list.list.Dispatch(1, 1, 1) };
    list.close();
    device.execute(&[&list]);
    // SAFETY: the memory the dispatch's writes went back to.
    let got = unsafe { (out as *const [u32; 6]).read_volatile() };
    assert_eq!(&got[..4], &[0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888], "read through the list: {got:x?}");
    assert_eq!(got[4], words_after[2], "the view's word, a staged slot");
    assert!(crate::descriptor::stage::numbered(got[4]).is_some());
    assert_eq!(got[5], words_after[3], "the constants' word, a single slot of the list's own");
    assert!(got[5] >= host.count() && crate::descriptor::stage::numbered(got[5]).is_none());
    state.tables_done();
}

/// A placed raw buffer view of the 4,096 bytes of title memory at `data`: R32_TYPELESS, a buffer, the default
/// mapping, from element 0, 1,024 dwords, raw.
fn raw_view_of(data: u64) -> crate::descriptor::View {
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, 4096);
    let mut desc = [0u32; 16];
    desc[..9].copy_from_slice(&[39, 1, 5768, 0, 0, 0, 1024, 0, 1]);
    (desc[10], desc[11]) = (data as u32, (data >> 32) as u32);
    crate::descriptor::View::Placed(false, resource, desc)
}

/// A table's layout as the title's fill has it: `count` slots, shader resource views at the entries `srvs`, a constant
/// view at entry 3. Kept for the run (the readers keep its address).
fn listed_layout(count: u8, srvs: &[u32]) -> u64 {
    layout_with(count, srvs, &[3])
}

/// The same, with constant views at the entries `constants`.
fn layout_with(count: u8, srvs: &[u32], constants: &[u32]) -> u64 {
    let mut bytes = vec![0u8; 24 + 4 * (srvs.len() + constants.len())];
    bytes[8] = count;
    bytes[11] = srvs.len() as u8;
    bytes[15] = constants.len() as u8;
    for (i, &k) in srvs.iter().chain(constants).enumerate() {
        bytes[24 + 4 * i..28 + 4 * i].copy_from_slice(&(k << 16).to_le_bytes());
    }
    Box::leak(bytes.into_boxed_slice()).as_ptr() as u64
}

/// What the dispatch tests share (`LISTED_PROGRAM`), with the event memory on: the title's view heap of 16 slots,
/// whose host heap is the process's first and carves the staged region; title memory with the words entry 2's raw view
/// reads and entry 3's constants; the place the dispatch writes; the table at slot 0 with those two records, and its
/// layout; the stand-in compiled. None (the test skipped) without a host GPU, on a host with raw twins (the lists are
/// not bound there) and without dxc.
struct Scene {
    device: &'static crate::host::Host,
    h: crate::object::This,
    host: &'static crate::descriptor::host::HostHeap,
    data: u64,
    out: u64,
    table: u64,
    layout: u64,
    dxil: Vec<u8>,
}

fn scene() -> Option<Scene> {
    assert!(crate::event_memory::on());
    let device = crate::host::host()?;
    if !super::bound() {
        eprintln!("a host with raw twins: the lists are not bound, skipped");
        return None;
    }
    let Some(dxil) = dxc(LISTED_PROGRAM) else {
        eprintln!("no dxc to compile the stand-in: skipped");
        return None;
    };
    let h = crate::descriptor::test_heap(0, 16, true);
    let heap = crate::descriptor::heap(h);
    let host = heap.host().expect("a host view heap");
    assert!(crate::descriptor::stage::region_in(&host.heap), "the staged region in the view heap");
    let data = title_memory(4096);
    let constants = title_memory(256);
    let out = title_memory(256);
    // SAFETY: the memory above, ours.
    unsafe {
        (data as *mut [u32; 2]).write([0x1111_2222, 0x3333_4444]);
        (constants as *mut [u32; 4]).write([0x5555_6666, 0x7777_8888, 9, 10]);
    }
    let table = heap.handle(0).expect("slot 0");
    crate::descriptor::record_for_test(table + 2 * 32, raw_view_of(data));
    crate::descriptor::record_for_test(table + 3 * 32, crate::descriptor::View::Constant(constants, 16));
    let layout = listed_layout(4, &[2]);
    Some(Scene { device, h, host, data, out, table, layout, dxil })
}

/// A pipeline of the stand-in whose stage reads the tables at the root parameters `tables` (the user-data dword of
/// each in order) and, of the table at a root parameter, the entries `used` (its kind and dword in the table).
fn listed_pipeline(dxil: &[u8], tables: &[u8], used: &[(u8, ResourceType, u32)]) -> crate::pipeline::host::HostPipeline {
    use leonida_shader::emit::{HostShader, SLOT_SHIFTS, SLOT_TABLES, UserData};
    use leonida_shader::{RootType, UsedResource};
    let user_data = tables
        .iter()
        .enumerate()
        .map(|(i, &slot)| UserData { index: i as u32, slot, root: RootType::Table, dword: 0 })
        .collect();
    let shader = crate::pipeline::Shader::translated_for_test_with(
        "compute",
        HostShader {
            stage: leonida_shader::HwStage::Cs,
            dxil: dxil.to_vec(),
            user_data,
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![SLOT_TABLES, SLOT_SHIFTS],
            root_uavs: vec![2],
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            slot_views: Vec::new(),
            constant_reads: Vec::new(),
            mesh_out: None,
            ray_queries: Default::default(),
        },
        used.iter()
            .map(|&(slot, kind, dword)| UsedResource {
                kind,
                root: RootType::Table,
                table_offset_dwords: dword,
                lower_bound: 0,
                stride: 0,
                dwords: 8,
                user_data: tables.iter().position(|&s| s == slot).unwrap_or(0) as u8,
                slot,
            })
            .collect(),
        true,
    );
    let p = crate::pipeline::host::HostPipeline::new(&[shader], None).expect("a host pipeline");
    assert!(p.stages[0].plan.lists, "a stage that reads its tables through lists");
    p
}

/// The stand-in's stage: it reads the table at root parameter 1, entries 2 and 3.
fn listed_stand_in(dxil: &[u8]) -> crate::pipeline::host::HostPipeline {
    listed_pipeline(dxil, &[1], &[(1, ResourceType::Srv, 16), (1, ResourceType::Cbv, 24)])
}

/// Runs the dispatch bound on `list` and returns what it wrote at `out`: entry 2's two words, entry 3's two, then the
/// two list words it read them through.
fn dispatched(device: &crate::host::Host, list: &crate::host::HostList, out: u64) -> [u32; 6] {
    // SAFETY: an open list with the pipeline and roots bound.
    unsafe { list.list.Dispatch(1, 1, 1) };
    list.close();
    device.execute(&[list]);
    // SAFETY: the memory the dispatch's writes went back to.
    unsafe { (out as *const [u32; 6]).read_volatile() }
}

/// A dispatch recorded right after the first bind of its table reads the title's bytes: the bind that builds a list
/// makes the entries its stage reads readable then, not at a later bind.
#[test]
fn a_dispatch_right_after_the_first_bind_reads_the_titles_bytes() {
    const NAME: &str = "draw::lists::tests::a_dispatch_right_after_the_first_bind_reads_the_titles_bytes";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    let p = listed_stand_in(&s.dxil);
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    crate::tablefill::filled(s.table, s.layout);
    state.set_table(true, 1, s.table);
    state.set_view(true, 2, s.out, 256);
    assert!(state.bind(&list, &p, true), "the first bind: the list built");
    let got = dispatched(s.device, &list, s.out);
    assert_eq!(&got[..4], &[0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888], "read through the list: {got:x?}");
    state.tables_done();
}

/// A draw or dispatch whose stage reads a table nothing described (no fill noted on the thread, no persistent table)
/// is dropped: its bind fails, counted.
#[test]
fn a_dispatch_whose_table_nothing_describes_is_dropped() {
    const NAME: &str = "draw::lists::tests::a_dispatch_whose_table_nothing_describes_is_dropped";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    let p = listed_stand_in(&s.dxil);
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    state.set_table(true, 1, s.table);
    state.set_view(true, 2, s.out, 256);
    let dropped = crate::tablefill::total(crate::tablefill::N::Dropped);
    let fails = |f: super::Fail| super::FAILS[f as usize].load(std::sync::atomic::Ordering::Relaxed);
    let (fails_dropped, fails_undescribed) = (fails(super::Fail::Dropped), fails(super::Fail::Undescribed));
    assert!(!state.bind(&list, &p, true), "dropped");
    assert_eq!(crate::tablefill::total(crate::tablefill::N::Dropped), dropped + 1, "counted");
    assert_eq!(fails(super::Fail::Dropped), fails_dropped + 1, "counted for the frame line");
    assert_eq!(fails(super::Fail::Undescribed), fails_undescribed + 1, "what it met, counted for the frame line");
    list.close();
    state.tables_done();
}

/// A stage that names an entry past its table's size reads a list of its own, made at the bind: the table's words, then
/// the null slot up to the entry it reads. The table's list stays as it is.
#[test]
fn a_stage_reading_past_its_table_reads_the_null_slot_in_a_list_of_its_own() {
    const NAME: &str = "draw::lists::tests::a_stage_reading_past_its_table_reads_the_null_slot_in_a_list_of_its_own";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    // Entries 2 and 3 as before, and entry 5 of a table of four.
    let p = listed_pipeline(&s.dxil, &[1], &[(1, ResourceType::Srv, 16), (1, ResourceType::Cbv, 24), (1, ResourceType::Srv, 40)]);
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    crate::tablefill::filled(s.table, s.layout);
    state.set_table(true, 1, s.table);
    state.set_view(true, 2, s.out, 256);
    assert!(state.bind(&list, &p, true));
    let built = &state.table_slots[1][1].built;
    assert_eq!(built.words.len(), 4, "the table's list");
    let own = &state.lists_scratch.words;
    assert_eq!(own.len(), 6, "up to the entry read");
    assert_eq!(&own[..4], &built.words[..], "the table's words");
    assert_eq!(&own[4..], &[s.host.title_null(); 2], "the null slot past its end");
    let made = &state.lists_scratch.made;
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].0, 1);
    assert_ne!(u64::from(made[0].1), built.offset * 8, "not the table's list");
    list.close();
    state.tables_done();
}

/// The lists a stage reads lie in one scratch chunk: a table's list standing in a chunk the list's scratch memory has
/// gone on from is copied forward into the chunk of the other's, and lies there from then on.
#[test]
fn lists_in_two_chunks_are_read_from_one() {
    const NAME: &str = "draw::lists::tests::lists_in_two_chunks_are_read_from_one";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    let one = listed_stand_in(&s.dxil);
    let two = listed_pipeline(&s.dxil, &[1, 4], &[(1, ResourceType::Srv, 16), (1, ResourceType::Cbv, 24), (4, ResourceType::Srv, 16), (4, ResourceType::Cbv, 24)]);
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    crate::tablefill::filled(s.table, s.layout);
    state.set_table(true, 1, s.table);
    state.set_view(true, 2, s.out, 256);
    // (Taken again once at the second bind, as the first take's copy was made while it was made; standing after.)
    assert!(state.bind(&list, &one, true) && state.bind(&list, &one, true));
    let first = state.table_slots[1][1].built.chunk;
    // The list's scratch memory goes on to another chunk; the second table's list is put there.
    let (whole, ..) = list.scratch_view(4 << 20).expect("a chunk");
    use windows::core::Interface;
    assert_ne!(whole.as_raw() as usize, first, "another chunk");
    let other = crate::descriptor::heap(s.h).handle(8).expect("slot 8");
    crate::descriptor::record_for_test(other + 2 * 32, raw_view_of(s.data));
    crate::descriptor::record_for_test(other + 3 * 32, crate::descriptor::View::Constant(s.data + 256, 16));
    crate::tablefill::filled(other, s.layout);
    state.set_table(true, 4, other);
    assert!(state.bind(&list, &two, true), "both lists in one chunk");
    let (a, b) = (&state.table_slots[1][1].built, &state.table_slots[1][4].built);
    assert_eq!(a.chunk, b.chunk, "one chunk");
    assert_ne!(a.chunk, first, "the first table's list copied forward");
    list.close();
    state.tables_done();
}

/// A fill at the same root slot, of the same layout, builds its table's list from the list of the fill before: the
/// word of an entry whose record is the same is carried, and an entry whose record changed is found anew.
#[test]
fn a_fill_at_the_same_root_slot_carries_the_words_of_records_that_stay() {
    const NAME: &str = "draw::lists::tests::a_fill_at_the_same_root_slot_carries_the_words_of_records_that_stay";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    // Shader resource views at entries 1 and 2, the constants at 3.
    let layout = listed_layout(4, &[1, 2]);
    let p = listed_pipeline(&s.dxil, &[1], &[(1, ResourceType::Srv, 8), (1, ResourceType::Srv, 16), (1, ResourceType::Cbv, 24)]);
    let other_data = title_memory(4096);
    crate::descriptor::record_for_test(s.table + 32, raw_view_of(other_data));
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    crate::tablefill::filled(s.table, layout);
    state.set_table(true, 1, s.table);
    state.set_view(true, 2, s.out, 256);
    // (Taken again once at the second bind, as the first takes' copies were made while they were made.)
    assert!(state.bind(&list, &p, true) && state.bind(&list, &p, true));
    let before = state.table_slots[1][1].built.words.clone();
    // The next fill at the slot: entry 1's record copied as the title's fill copies it, entry 2 another view.
    let next = crate::descriptor::heap(s.h).handle(8).expect("slot 8");
    // SAFETY: two records of the test's view heap, 32 bytes each.
    unsafe { std::ptr::copy_nonoverlapping((s.table + 32) as *const u8, (next + 32) as *mut u8, 32) };
    crate::descriptor::record_for_test(next + 2 * 32, raw_view_of(title_memory(4096)));
    crate::descriptor::record_for_test(next + 3 * 32, crate::descriptor::View::Constant(s.data + 256, 16));
    crate::tablefill::filled(next, layout);
    state.set_table(true, 1, next);
    let total = crate::tablefill::total;
    let (carries, carried) = (total(crate::tablefill::N::Carries), total(crate::tablefill::N::Carried));
    assert!(state.bind(&list, &p, true));
    let after = &state.table_slots[1][1].built.words;
    assert_eq!(after[1], before[1], "the same record: its word carried");
    assert_ne!(after[2], before[2], "another record: found anew");
    // (Counted where a report is printed: diagnostics builds.)
    if cfg!(feature = "diagnostics") {
        assert_eq!(total(crate::tablefill::N::Carries) - carries, 1, "one list built from the list before");
        assert_eq!(total(crate::tablefill::N::Carried) - carried, 1, "one word carried: entry 1's");
    }
    list.close();
    state.tables_done();
}

/// A fill at the same root slot, of the same layout, whose records are all the ones of the fill before: its list is
/// the list before, every word carried, and stands where that one lies (nothing written again).
#[test]
fn a_fill_whose_records_all_stay_keeps_the_list_before_where_it_lies() {
    const NAME: &str = "draw::lists::tests::a_fill_whose_records_all_stay_keeps_the_list_before_where_it_lies";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[(crate::event_memory::EVENT_MEMORY_ENV, "1")]);
    }
    let Some(s) = scene() else {
        return;
    };
    // Shader resource views at entries 1 and 2, no constants (a constant view's bytes are taken anew at each build).
    let layout = layout_with(4, &[1, 2], &[]);
    let p = listed_pipeline(&s.dxil, &[1], &[(1, ResourceType::Srv, 8), (1, ResourceType::Srv, 16)]);
    let first = crate::descriptor::heap(s.h).handle(4).expect("slot 4");
    crate::descriptor::record_for_test(first + 32, raw_view_of(title_memory(4096)));
    crate::descriptor::record_for_test(first + 2 * 32, raw_view_of(s.data));
    let list = s.device.new_list().expect("a host list");
    let mut state = super::super::State::default();
    state.set_heaps(&[s.h]);
    crate::tablefill::filled(first, layout);
    state.set_table(true, 1, first);
    state.set_view(true, 2, s.out, 256);
    // (Taken again once at the second bind, as the first takes' copies were made while they were made.)
    assert!(state.bind(&list, &p, true) && state.bind(&list, &p, true));
    let placed = |state: &super::super::State| {
        let built = &state.table_slots[1][1].built;
        (built.words.clone(), built.chunk, built.offset)
    };
    let before = placed(&state);
    // The next fill at the slot: both records copied as the title's fill copies them.
    let next = crate::descriptor::heap(s.h).handle(12).expect("slot 12");
    // SAFETY: two records of the test's view heap, 32 bytes each.
    unsafe { std::ptr::copy_nonoverlapping((first + 32) as *const u8, (next + 32) as *mut u8, 64) };
    crate::tablefill::filled(next, layout);
    state.set_table(true, 1, next);
    assert!(state.bind(&list, &p, true));
    assert_eq!(placed(&state), before, "the same words, where they lay");
    list.close();
    state.tables_done();
}

/// The frame line of what the binds of lists failed on takes the counts it says: they start again from zero. Alone in
/// a child process (the counts are the process's).
#[test]
fn the_fails_line_takes_the_counts_it_says() {
    const NAME: &str = "draw::lists::tests::the_fails_line_takes_the_counts_it_says";
    if !crate::shadow::alone::is_child(NAME) {
        return crate::shadow::alone::run(NAME, &[]);
    }
    let counts = || super::FAILS.each_ref().map(|c| c.load(std::sync::atomic::Ordering::Relaxed));
    super::failed(super::Fail::Dropped);
    super::failed(super::Fail::NoScratch);
    assert_eq!(counts(), [1, 0, 0, 1]);
    super::fails_line(1.0);
    assert_eq!(counts(), [0; 4], "taken by the line");
}

/// What the binds of lists failed on has a frame line only when something failed, with each count.
#[test]
fn the_fails_line_says_each_count_and_nothing_without_one() {
    assert_eq!(super::fails_text([0; 4], 60.0), None);
    let text = super::fails_text([3, 1, 2, 4], 60.0).expect("a line");
    assert!(
        text.contains("over 60 frames: 3 draws or dispatches dropped; met 1 tables nothing described, 2 single slots not taken")
            && text.contains("4 lists with no scratch memory"),
        "{text}"
    );
}
