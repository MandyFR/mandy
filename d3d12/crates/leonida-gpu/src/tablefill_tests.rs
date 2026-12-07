//! Tests of the tables as the title describes them (`super`), from layouts and table objects made here in the
//! title's shapes (no title data).

use super::{CBV, CLASS_SHIFT, Described, N, SRV, UAV, entries, filled, noted, persistent_tables, total, unfilled, writes, written};

/// Held by the tests that count fills with runs (`N::OddLayouts`, counted at once in the process's totals): one at a
/// time, so that each finds the count moved by its own fills alone.
static ODD_LAYOUTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A layout as the title lays one out: the table's slot count at +8, the run counts at +10 to +15 (shader resource
/// views +10 and +11, unordered access views +12 and +13, constant buffer views +15), and from +24 a word per entry
/// with the entry's index in bits 16 to 25. Kept for the test process (the readers keep its address).
fn layout(count: u16, runs: [u8; 6], ks: &[u32]) -> u64 {
    let mut bytes = vec![0u8; 24 + 4 * ks.len()];
    bytes[8..10].copy_from_slice(&count.to_le_bytes());
    bytes[10..16].copy_from_slice(&runs);
    for (i, k) in ks.iter().enumerate() {
        // (Bits outside the index set, as the title's words have them.)
        let word = k << 16 | 0xA5 | 1 << 30;
        bytes[24 + 4 * i..28 + 4 * i].copy_from_slice(&word.to_le_bytes());
    }
    Box::leak(bytes.into_boxed_slice()).as_ptr() as u64
}

/// A fill's note is taken by the bind of the table it filled, on its thread, once; a bind of another table takes
/// nothing, and a fill with no layout leaves nothing to take.
#[test]
fn a_noted_fill_is_taken_by_the_bind_of_its_table_once() {
    let l = layout(4, [0; 6], &[]);
    filled(0x5000, l);
    assert_eq!(noted(0x5020), None, "another table");
    assert_eq!(noted(0x5000), Some(l));
    assert_eq!(noted(0x5000), None, "taken");
    filled(0x6000, l);
    filled(0x7000, l);
    assert_eq!(noted(0x6000), None, "a later fill replaces the note");
    assert_eq!(noted(0x7000), Some(l));
    filled(0x8000, 0);
    assert_eq!(noted(0x8000), None, "no layout");
    // Another thread's fill is not this thread's note.
    std::thread::spawn(move || filled(0x9000, l)).join().unwrap();
    assert_eq!(noted(0x9000), None);
}

/// A transient table's entries are the layout's runs in order, by the counts its fill reads (+11, +13, +15: the
/// title's fill does not read +10 and +12), each its index with its class; its size the slot count.
#[test]
fn a_transient_layout_gives_its_runs_in_order() {
    let l = layout(10, [7, 2, 7, 1, 0, 1], &[3, 5, 7, 9]);
    let mut out = Vec::new();
    assert_eq!(entries(Described::Transient(l), &mut out), Some(10));
    assert_eq!(out, [3 | SRV << CLASS_SHIFT, 5 | SRV << CLASS_SHIFT, 7 | UAV << CLASS_SHIFT, 9 | CBV << CLASS_SHIFT]);
    out.clear();
    assert_eq!(entries(Described::None, &mut out), None);
    assert_eq!(entries(Described::Transient(0), &mut out), None);
    assert!(out.is_empty());
}

/// An entry at or past the table's size is left out, the others kept.
#[test]
fn an_entry_past_the_tables_size_is_left_out() {
    let l = layout(4, [0, 3, 0, 0, 0, 0], &[3, 4, 0x3FF]);
    let mut out = Vec::new();
    assert_eq!(entries(Described::Transient(l), &mut out), Some(4));
    assert_eq!(out, [3]);
}

/// A fill whose layout has +10 or +12 set is counted (its fill would read the wrong words); one without is not.
#[test]
fn a_fill_with_runs_its_fill_does_not_read_is_counted() {
    let _counting = ODD_LAYOUTS.lock().unwrap_or_else(|e| e.into_inner());
    let before = total(N::OddLayouts);
    filled(0x5000, layout(4, [0; 6], &[]));
    filled(0x5000, layout(4, [1, 0, 0, 0, 0, 0], &[]));
    filled(0x5000, layout(4, [0, 0, 1, 0, 0, 0], &[]));
    // (Other tests' fills have neither set.)
    assert_eq!(total(N::OddLayouts) - before, 2);
    let _ = noted(0x5000);
}

/// The persistent tables are read from the title's array once its byte says they are made: a table bound with no
/// fill is the one that begins at its address; a null object and an object with no layout are no table; the layout
/// pointer's two low bits are not its address. A persistent table's runs add +10 and +12. A write of the device's
/// moves the count of each table it meets, and of no other; the device's copy of view descriptors tells its writes
/// with the event memory on, and not off (nothing changes there) nor for samplers.
/// (One test: the tables are read once a process.)
#[test]
fn persistent_tables_are_read_once_made_and_count_the_writes_that_meet_them() {
    // Three objects: a table of 4 slots, none, a table of 2 slots; and an object whose layout is null. The first
    // table in memory of the test's (the device's copy writes it); the others at addresses well away from anything
    // a test maps (they are only compared).
    let a = Box::leak(vec![0u8; 4 * 32].into_boxed_slice()).as_mut_ptr() as u64;
    let b = 0x7ff0_0000_1000u64;
    let la = layout(4, [1, 1, 0, 1, 0, 1], &[0, 1, 2, 3]);
    let lb = layout(2, [0, 1, 0, 0, 0, 0], &[1]);
    // An object: 8 bytes, the layout pointer at +8 (its low bits the root index), the table at +0x10.
    let object = |layout: u64, table: u64| {
        let mut o = vec![0u64; 3];
        o[1] = layout;
        o[2] = table;
        Box::leak(o.into_boxed_slice()).as_ptr() as usize
    };
    let array: &'static mut [usize] =
        Box::leak(vec![object(la | 2, a), 0, object(lb | 1, b), object(0, 0x7ff0_0000_2000)].into_boxed_slice());
    let made: &'static mut u8 = Box::leak(Box::new(0u8));
    let made_at = std::ptr::from_mut(made) as usize;
    persistent_tables(array.as_ptr() as usize, array.len(), made_at, 8, 0x10);
    assert_eq!(unfilled(a), Described::None, "not made yet");
    // SAFETY: the byte above, which the readers read volatile.
    unsafe { (made_at as *mut u8).write_volatile(1) };
    assert_eq!(unfilled(a), Described::Persistent(0));
    assert_eq!(unfilled(b), Described::Persistent(2));
    assert_eq!(unfilled(a + 32), Described::None, "inside a table, not its start");
    assert_eq!(unfilled(0x7ff0_0000_2000), Described::None, "no layout");
    let mut out = Vec::new();
    assert_eq!(entries(Described::Persistent(0), &mut out), Some(4));
    assert_eq!(out, [SRV << CLASS_SHIFT, 1 | SRV << CLASS_SHIFT, 2 | UAV << CLASS_SHIFT, 3 | CBV << CLASS_SHIFT]);
    out.clear();
    assert_eq!(entries(Described::Persistent(1), &mut out), None, "a null object");
    let (wa, wb) = (writes(0), writes(2));
    written(a + 3 * 32, 32);
    assert_eq!((writes(0) - wa, writes(2) - wb), (1, 0), "the last slot of the first");
    written(a + 4 * 32, b - (a + 4 * 32));
    assert_eq!((writes(0) - wa, writes(2) - wb), (1, 0), "between the two");
    written(a + 3 * 32, b + 32 - (a + 3 * 32));
    assert_eq!((writes(0) - wa, writes(2) - wb), (2, 1), "both");
    written(b + 2 * 32, 32);
    assert_eq!((writes(0) - wa, writes(2) - wb), (2, 1), "past the last");
    // The device's copy of descriptors: view descriptors (kind 0) told with the event memory on.
    let source = Box::leak(vec![7u8; 32].into_boxed_slice()).as_ptr() as u64;
    let copy = |kind: u32| crate::descriptor::copy_simple(std::ptr::null(), 1, a + 32, source, kind);
    let wa = writes(0);
    copy(0);
    assert_eq!(writes(0) - wa, 0, "the event memory off: as before");
    crate::event_memory::ON_IN_TEST.set(true);
    copy(0);
    assert_eq!(writes(0) - wa, 1, "a view descriptor copied into the table");
    copy(1);
    assert_eq!(writes(0) - wa, 1, "a sampler's copy: no view table's");
    crate::event_memory::ON_IN_TEST.set(false);
    // SAFETY: the table's memory above.
    assert_eq!(unsafe { ((a + 32) as *const u8).read() }, 7, "the copy was made");
}

/// A report's counts are those since the last report with the same record, per frame, in every build (the report of
/// the card's time prints them without diagnostics); the check's counts are in its text in diagnostics builds only.
#[test]
fn a_report_gives_the_counts_since_the_last_per_frame() {
    let _counting = ODD_LAYOUTS.lock().unwrap_or_else(|e| e.into_inner());
    let seen = std::sync::Mutex::new([0; super::COUNTS]);
    let _ = super::since(&seen, 1.0);
    super::add(super::N::OddLayouts, 6);
    let v = super::since(&seen, 2.0);
    assert_eq!(v[super::N::OddLayouts as usize], 3.0, "6 over 2 frames");
    assert_eq!(super::since(&seen, 1.0)[super::N::OddLayouts as usize], 0.0, "none since the last report");
    assert_eq!(super::text(&v).contains("check:"), cfg!(feature = "diagnostics"));
}
