use std::sync::Mutex;

use super::*;
use crate::list::{ALLOCATOR_IIDS, LIST_IIDS, List, create_allocator, new_list, notes};
use crate::object::Object;

/// What the calls of the list under test were made with, in the order they were made, whoever made them.
static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The thread a call is made on, as far as the call can tell: the task it records for, what the title records, the
/// floating-point mode.
fn around() -> String {
    let what = crate::cardzones::title_records(None);
    crate::cardzones::title_records(what);
    format!("{:?} {what:?} {:#x}", crate::phaseorder::here().map(crate::phaseorder::said_for_test), super::super::float_mode())
}

pub(super) fn hears(name: &str, args: &[String]) {
    HEARD.lock().unwrap().push(format!("{name}({}) by {}", args.join(", "), around()));
}

/// `count` items at `items`, byte for byte.
pub(super) fn hears_items<T>(items: *const T, count: u32) {
    let bytes: &[u8] = if items.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(items.cast(), count as usize * size_of::<T>()) }
    };
    let text = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    HEARD.lock().unwrap().push(format!("  {} of {}: {text}", count, std::any::type_name::<T>()));
}

pub(super) fn hears_groups(count: u32, groups: *const Group) {
    hears("barrier_groups", &[count.to_string()]);
    let groups = if groups.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(groups, count as usize) } };
    for group in groups {
        hears("  group", &[group.kind.to_string(), group.count.to_string()]);
        hears_items(group.records, group.bytes());
    }
}

/// The layout this thread last filled the table at `handle` by, 0 if it did not: taken, as the bind takes it (which here has
/// no host list to be made on).
pub(super) fn filled(handle: u64) -> u64 {
    tablefill::noted(handle).unwrap_or(0)
}

/// A root view bound at once: its size is what the engine stored, which the bind behind this takes.
pub(super) fn hears_view(compute: bool, uav: bool, slot: u32, address: u64) {
    let size = state::root_size(compute, uav, slot, address);
    hears("sized_view", &[compute.told(), slot.told(), address.told(), size.told()]);
    if size != 0 {
        crate::rootsize::learned(compute, address, size);
    }
}

pub(super) trait Told {
    fn told(&self) -> String;
}

macro_rules! told {
    ($($kind:ty),*) => {$(
        impl Told for $kind {
            fn told(&self) -> String {
                format!("{self:?}")
            }
        }
    )*};
}
told!(u8, u32, i32, u64, f32, bool, This, Vec<u64>);

/// Items handed over by an address: whether there are any. (The copy lies elsewhere.)
macro_rules! told_there {
    ($($kind:ty),*) => {$(
        impl Told for *const $kind {
            fn told(&self) -> String {
                if self.is_null() { "none" } else { "there" }.into()
            }
        }
    )*};
}
told_there!(
    D3D12_VIEWPORT, RECT, [f32; 4], This, u32, IndexView, VertexView, Barrier, CopyLocation, [u32; 6], RtvRecord, Rect
);

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next() >> 32) as u32 % n
    }

    /// `n` items of any bytes, in memory of the title's that it writes over behind the call.
    fn items<T: Copy>(&mut self, n: usize) -> Vec<T> {
        let words = (n * size_of::<T>()).div_ceil(8);
        let bytes: Vec<u64> = (0..words).map(|_| self.next()).collect();
        (0..n).map(|k| unsafe { bytes.as_ptr().cast::<T>().add(k).read_unaligned() }).collect()
    }
}

/// A list of the title's with no host list (nothing goes to a card), and its allocator.
fn a_list() -> [This; 2] {
    let (mut allocator, mut list) = (std::ptr::null(), std::ptr::null());
    assert_eq!(create_allocator(std::ptr::null(), 0, &ALLOCATOR_IIDS[0], &mut allocator), S_OK);
    assert_eq!(new_list(0, allocator, std::ptr::null(), &LIST_IIDS[0], &mut list), S_OK);
    let inside = unsafe { &mut *list.cast_mut().cast::<List>() };
    inside.host = None;
    inside.object = Object::new(&notes::NEWER_LIST_FUNCTIONS);
    crate::object::add_ref(list);
    inside.notes = Some(Arc::new(Notes::new()));
    notes::belong_to(inside);
    [allocator, list]
}

/// One of the title's calls, any but the ones that begin and end a list. What it hands over by an address is written over
/// as soon as the call is back.
fn any_call(this: This, dice: &mut Dice, layouts: &[[u8; 32]]) {
    let null: This = std::ptr::null();
    let mut w = || dice.next() as u32;
    let (a, b, c, d) = (w(), w(), w(), w());
    let long = u64::from(a) << 32 | u64::from(b);
    let n = dice.below(40);
    match dice.below(44) {
        0 => draw(this, a, b, c, d),
        1 => draw_indexed(this, a, b, c, d as i32, a),
        2 => dispatch(this, a, b, c),
        3 => dispatch_x(this, a, b, c, d),
        4 | 5 => dispatch_mesh(this, a, 1, 1),
        6 => dispatch_mesh_x(this, a, long, 0, 0),
        7 | 8 => execute_indirect(this, null, a, null, long, null, long),
        9 => copy_buffer_region(this, null, long, null, long, u64::from(c)),
        10 => copy_resource(this, null, null),
        11 => copy_resource_x(this, null, null, a),
        12 => resolve(this, null, a, null, b, c),
        13 => topology(this, a % 5),
        14 => {
            stencil_ref(this, a);
            let mut items: [This; 2] = [null; 2];
            heaps(this, 1 + n % 2, items.as_ptr());
            items.fill(std::ptr::dangling());
        }
        15 => set_pipeline(this, null),
        16 => begin_query(this, null, a, b),
        17 => end_query(this, null, a, b),
        18 => resolve_queries(this, null, a, b, c, null, long),
        19 => compute_constant(this, a % 8, b, c % 4),
        20 => graphics_constant(this, a % 8, b, c % 4),
        21 => compute_view(this, a % 8, long),
        22 => graphics_view(this, a % 8, long),
        23 => copy_memory(this, 0, 0, long, a),
        24 => depth_bounds(this, f32::from_bits(a), f32::from_bits(b)),
        25 => write32(this, 0, a, b, c),
        26 => write64(this, 0, long, a, b % 3),
        27 => sync_cache(this, a, b, long, long),
        28 => sync_wait(this, a, b, long, long),
        29 => quad_mask(this, long),
        30 => {
            let mut items = dice.items::<D3D12_VIEWPORT>(n as usize);
            viewports(this, n, items.as_ptr());
            items.fill(D3D12_VIEWPORT::default());
            let mut items = dice.items::<RECT>(n as usize);
            scissors(this, n, items.as_ptr());
            items.fill(RECT::default());
        }
        31 => {
            let mut items = dice.items::<[f32; 4]>(1);
            blend_factor(this, if n == 0 { std::ptr::null() } else { items.as_ptr() });
            items.fill([0.0; 4]);
            let mut items = dice.items::<IndexView>(1);
            index_buffer(this, if n < 4 { std::ptr::null() } else { items.as_ptr() });
            unsafe { items.as_mut_ptr().write_bytes(0, 1) };
        }
        32 | 33 => {
            // (Some more than a page holds.)
            let n = if n == 0 { 6000 } else { n };
            let mut items = dice.items::<u32>(n as usize);
            if a % 2 == 0 {
                compute_constants(this, b % 8, n, items.as_ptr(), c % 4);
            } else {
                graphics_constants(this, b % 8, n, items.as_ptr(), c % 4);
            }
            items.fill(u32::MAX);
        }
        34 => {
            let mut items = dice.items::<VertexView>(n as usize);
            vertex_buffers(this, a % 4, n, if b % 8 == 0 { std::ptr::null() } else { items.as_ptr() });
            unsafe { items.as_mut_ptr().write_bytes(0, n as usize) };
        }
        35 => {
            // (Transitions and unordered access waits of no resource.)
            let mut items: Vec<Barrier> = (0..n).map(|k| unsafe { std::mem::transmute([u64::from(k % 3), 0, long, long]) }).collect();
            assert_eq!(barrier(this, n, items.as_ptr()), 0);
            unsafe { items.as_mut_ptr().write_bytes(0xFF, n as usize) };
        }
        36 => {
            let records: Vec<Vec<u64>> = (0..n % 6).map(|_| vec![0; 8 * 7]).collect();
            let groups: Vec<Group> = records
                .iter()
                .enumerate()
                .map(|(k, r)| Group { kind: k as u32 % 4, count: 7, records: if k == 4 { std::ptr::null() } else { r.as_ptr().cast() } })
                .collect();
            barrier_groups(this, groups.len() as u32, groups.as_ptr().cast());
            barrier_groups(this, n % 6, std::ptr::null());
            drop((groups, records));
        }
        37 => {
            let mut items = dice.items::<CopyLocation>(2);
            items.iter_mut().for_each(|l| unsafe { (&raw mut *l).cast::<u32>().add(2).write(0) });
            let mut within = dice.items::<[u32; 6]>(1);
            let within_at = if n % 2 == 0 { std::ptr::null() } else { within.as_ptr() };
            copy_texture_region_x(this, &items[0], a, b, c, &items[1], within_at, d);
            within.fill([0; 6]);
            unsafe { items.as_mut_ptr().write_bytes(0, 2) };
        }
        38 => {
            // (Records with no tag: no view.)
            let mut record = [0u64; 5];
            record[1] = long;
            let mut color = dice.items::<[f32; 4]>(1);
            let mut rects = dice.items::<Rect>(n as usize);
            clear_rtv(this, record.as_ptr() as u64, color.as_ptr(), n, rects.as_ptr());
            clear_dsv(this, record.as_ptr() as u64, 3, f32::from_bits(a), b as u8, n, rects.as_ptr());
            clear_rtv(this, 0, std::ptr::null(), 0, std::ptr::null());
            color.fill([0.0; 4]);
            unsafe { rects.as_mut_ptr().write_bytes(0, n as usize) };
        }
        39 | 40 => {
            static RECORDS: [[u64; 16]; 10] = [[0; 16]; 10];
            let mut handles: Vec<u64> = RECORDS.iter().map(|r| r.as_ptr() as u64).collect();
            let depth = RECORDS[9].as_ptr() as u64;
            // (More than a list can set, too.)
            targets(this, n % 11, handles.as_ptr(), (a % 2) as i32, if b % 2 == 0 { std::ptr::null() } else { &depth });
            targets(this, 0, std::ptr::null(), 0, std::ptr::null());
            handles.fill(0);
        }
        41 => {
            // A table filled and bound; one bound that was not filled; one filled and bound a call later.
            let layout = layouts[a as usize % layouts.len()].as_ptr() as u64;
            tablefill::filled(long, layout);
            graphics_table(this, b % 8, long);
            compute_table(this, b % 8, long);
            tablefill::filled(long ^ 64, layout);
            stencil_ref(this, b);
            compute_table(this, c % 8, long ^ 64);
        }
        42 => {
            crate::rootsize::learned(true, long, u64::from(c) + 1);
            crate::rootsize::learned(false, long, u64::from(d) + 1);
            graphics_srv(this, a % 8, long);
            compute_uav(this, a % 8, long);
            compute_srv(this, b % 8, long);
            compute_srv(this, b % 8, long);
            graphics_uav(this, a % 8, long);
        }
        _ => {
            let at = allocate_upload(this, 64 + n, 16);
            assert!(!at.is_null() && at.addr() % 16 == 0);
            unsafe { at.write_bytes(0xAB, 64 + n as usize) };
            assert!(allocate_upload(this, 64, 24).is_null());
            wait_value(this, 0, a, b, c, d);
            wait_value64(this, 0, a, long, d);
            allocate_upload(this, 1, 64);
        }
    }
}

/// Any sequence of the title's calls makes the same calls, with the same arguments, the same bytes behind their addresses
/// and the same thread around them, in the same order, noted as at once.
#[test]
fn noted_calls_are_the_calls_the_title_makes() {
    crate::rootsize::hooked();
    let layouts: Vec<[u8; 32]> = (0..4u8).map(|k| std::array::from_fn(|b| if b == 8 { 16 + k } else { 0 })).collect();
    crate::phaseorder::run_started();
    let mut calls = 0;
    for round in 1..=60u64 {
        let [allocator, list] = a_list();
        let its = Arc::clone(of(list).unwrap());
        let recording = crate::phaseorder::recording(40 + round as u32 % 3, round % 2 == 0);
        let what = crate::cardzones::title_records([None, Some("lighting")][round as usize % 2]);
        let heard = [0, 1].map(|here| {
            HEARD.lock().unwrap().clear();
            HERE.set(Here { list: here, phase: 1, row: 1 });
            let mut dice = Dice(round.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            assert_eq!(reset(list, allocator, std::ptr::null()), S_OK);
            let notes = of(list).unwrap();
            assert_eq!(notes.title.open.get(), here != 0);
            let n = 20 + 40 * dice.below(30);
            for _ in 0..n {
                any_call(list, &mut dice, &layouts);
            }
            calls += n;
            assert_eq!(close(list), S_OK);
            assert!(!notes.title.open.get());
            notes::done_all(&[std::ptr::null(), list]);
            assert!(!notes.tape.owes());
            HERE.set(Here::default());
            tablefill::recall((0, 0));
            std::mem::take(&mut *HEARD.lock().unwrap())
        });
        let [at_once, noted] = &heard;
        assert!(at_once.len() >= 22);
        for (k, (a, b)) in at_once.iter().zip(noted).enumerate() {
            assert_eq!(a, b, "round {round}, call {k}");
        }
        assert_eq!(at_once.len(), noted.len(), "round {round}");
        crate::cardzones::title_records(what);
        drop(recording);
        for object in [list, allocator] {
            let release: extern "system" fn(This) -> u32 = unsafe { std::mem::transmute(*(*object).table().add(2)) };
            assert_eq!(release(object), 0);
        }
        // (Nobody looks at the list any more, once the carrier is through its queue.)
        let began = std::time::Instant::now();
        while Arc::strong_count(&its) > 1 {
            assert!(began.elapsed().as_secs() < 10, "a list let go is still held");
            std::thread::yield_now();
        }
    }
    println!("{calls} calls, each way");
}

/// The tables have the same functions where nothing is noted, and every slot of the noted ones is another's.
#[test]
fn the_noted_tables_differ_from_the_others_only_in_what_is_noted() {
    for (ours, theirs, newer) in [(&LIST_FUNCTIONS, &list::LIST_FUNCTIONS, false), (&NEWER_LIST_FUNCTIONS, &list::NEWER_LIST_FUNCTIONS, true)] {
        let mut noted: Vec<usize> = NOTED.iter().chain(&MORE_NOTED).map(|m| if newer { list::newer_slot(m.0) } else { m.0 }).collect();
        if newer {
            noted.extend(NEWER_NOTED.iter().map(|m| m.0));
        }
        for slot in 0..160 {
            assert_eq!(ours.0[slot] == theirs.0[slot], !noted.contains(&slot), "slot {slot}");
        }
    }
}
