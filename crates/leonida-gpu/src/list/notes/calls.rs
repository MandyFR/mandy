//! The list methods of a title list whose calls can be noted ([`super`]), over those of every list (`super::super`): each
//! notes its call where the list is being noted, and else makes it at once.
//!
//! Which methods are noted and which are left as they are is checked as this is compiled ([`EVERY`]): a method added to a
//! list's table has to be put in one of the two.

use std::sync::Arc;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;

use super::super::{self as list, Barrier, CopyLocation, Rect, state};
use super::tape::{all, one, read, read_long};
use super::{HERE, Here, Notes, of};
use crate::descriptor::RtvRecord;
use crate::draw::{IndexView, TARGETS_MOST, VertexView};
use crate::object::{E_INVALIDARG, HRESULT, S_OK, Table, This};
use crate::tablefill;

/// The notes a call on `this` goes to, where the list is being noted.
#[inline]
fn noting<'a>(this: This) -> Option<&'a Arc<Notes>> {
    of(this).filter(|notes| notes.title.open.get())
}

/// Methods whose arguments are all there is: noted as they are. `works`: one that has the card work, after which the
/// carriers may be asked.
macro_rules! noted {
    ($($(#[$works:ident])? $name:ident = $call:path, ($($arg:ident: $kind:ty),* $(,)?);)*) => {$(
        extern "system" fn $name(this: This, $($arg: $kind),*) {
            #[derive(Clone, Copy)]
            struct Args {
                $($arg: $kind),*
            }
            unsafe fn play(this: This, at: *const u8) -> usize {
                // SAFETY: noted below with these arguments.
                let Args { $($arg),* } = unsafe { read(at) };
                heard!($name, $($arg),*);
                $call(this, $($arg),*);
                one::<Args>()
            }
            let Some(notes) = noting(this) else {
                heard!($name, $($arg),*);
                $call(this, $($arg),*);
                return;
            };
            notes.tape.write(play, Args { $($arg),* });
            $(noted!(@$works notes);)?
        }
    )*};
    (@works $notes:ident) => { $notes.works() };
}

/// Methods the title hands items to by an address, `count` of them: copied behind the arguments. One with more than a page
/// holds is made at once, behind the calls before it.
macro_rules! listed {
    ($($name:ident = $call:path, ($($arg:ident: $kind:ty),* $(,)?), $($items:ident[$count:expr]),+;)*) => {$(
        #[allow(clippy::too_many_arguments)]
        extern "system" fn $name(this: This, $($arg: $kind),*) {
            #[derive(Clone, Copy)]
            struct Args {
                $($arg: $kind),*
            }
            unsafe fn play(this: This, at: *const u8) -> usize {
                // SAFETY: noted below with these arguments, the items behind them.
                let (bytes, Args { $($arg),* }) = unsafe { read_long(at) };
                heard!($name, $($arg),*);
                $(heard_items!($items, $count);)+
                $call(this, $($arg),*);
                bytes
            }
            if let Some(notes) = noting(this)
                && let Some(mut note) = notes.tape.long::<Args>(0 $(+ all($items, $count))+)
            {
                $(let $items = note.keep($items, $count);)+
                note.done(play, Args { $($arg),* });
                return;
            }
            super::settle(this);
            heard!($name, $($arg),*);
            $(heard_items!($items, $count);)+
            $call(this, $($arg),*);
        }
    )*};
}

/// In tests, a call about to be made is heard, with what it is given ([`tests::HEARD`]); addresses are not told, but what
/// is there is.
#[cfg(test)]
macro_rules! heard {
    ($name:ident, $($arg:expr),*) => {
        tests::hears(stringify!($name), &[$(tests::Told::told(&$arg)),*])
    };
}
#[cfg(not(test))]
macro_rules! heard {
    ($($any:tt)*) => {};
}
#[cfg(test)]
macro_rules! heard_items {
    ($items:ident, $count:expr) => {
        tests::hears_items($items, $count)
    };
}
#[cfg(not(test))]
macro_rules! heard_items {
    ($($any:tt)*) => {};
}

noted! {
    #[works] draw = state::draw, (vertices: u32, instances: u32, first: u32, first_instance: u32);
    #[works] draw_indexed = state::draw_indexed, (indices: u32, instances: u32, first: u32, base: i32, first_instance: u32);
    #[works] dispatch = state::dispatch, (x: u32, y: u32, z: u32);
    #[works] dispatch_x = list::dispatch_x, (x: u32, y: u32, z: u32, flags: u32);
    #[works] dispatch_mesh = state::dispatch_mesh, (x: u32, y: u32, z: u32);
    #[works] dispatch_mesh_x = state::dispatch_mesh_x, (x: u32, flags: u64, indirect: u64, payload: u64);
    #[works] execute_indirect = list::execute_indirect,
        (signature: This, max: u32, arguments: This, offset: u64, count: This, count_offset: u64);
    copy_buffer_region = list::copy_buffer_region, (dst: This, dst_offset: u64, src: This, src_offset: u64, len: u64);
    copy_resource = list::copy_resource, (dst: This, src: This);
    copy_resource_x = list::copy_resource_x, (dst: This, src: This, flags: u32);
    resolve = list::resolve, (dst: This, dst_sub: u32, src: This, src_sub: u32, format: u32);
    topology = state::topology, (topology: u32);
    stencil_ref = state::stencil_ref, (reference: u32);
    set_pipeline = list::set_pipeline, (pipeline: This);
    begin_query = list::begin_query, (heap: This, kind: u32, index: u32);
    end_query = list::end_query, (heap: This, kind: u32, index: u32);
    resolve_queries = list::resolve_queries, (heap: This, kind: u32, first: u32, count: u32, buffer: This, offset: u64);
    compute_constant = state::compute_constant, (slot: u32, value: u32, offset: u32);
    graphics_constant = state::graphics_constant, (slot: u32, value: u32, offset: u32);
    compute_view = state::compute_view, (slot: u32, address: u64);
    graphics_view = state::graphics_view, (slot: u32, address: u64);
    copy_memory = list::copy_memory, (dst: u64, src: u64, len: u64, flags: u32);
    depth_bounds = state::depth_bounds, (min: f32, max: f32);
    write32 = list::write32, (address: u64, value: u32, flush: u32, flags: u32);
    write64 = list::write64, (address: u64, value: u64, flush: u32, flags: u32);
    sync_cache = list::sync_cache, (flags: u32, control: u32, address: u64, size: u64);
    sync_wait = list::sync_wait, (flags: u32, control: u32, address: u64, size: u64);
    quad_mask = state::quad_mask, (mask: u64);
    noted_wait_value = list::wait_value, (address: u64, comparison: u32, reference: u32, mask: u32, flags: u32);
    noted_wait_value64 = list::wait_value64, (address: u64, comparison: u32, reference: u64, flags: u32);
    no_barrier_groups = groups_of_none, (count: u32);
}

listed! {
    viewports = state::viewports, (count: u32, viewports: *const D3D12_VIEWPORT), viewports[count];
    scissors = state::scissors, (count: u32, rects: *const RECT), rects[count];
    blend_factor = state::blend_factor, (factor: *const [f32; 4]), factor[1];
    heaps = state::heaps, (count: u32, heaps: *const This), heaps[count];
    compute_constants = state::compute_constants, (slot: u32, count: u32, values: *const u32, offset: u32), values[count];
    graphics_constants = state::graphics_constants, (slot: u32, count: u32, values: *const u32, offset: u32), values[count];
    index_buffer = state::index_buffer, (view: *const IndexView), view[1];
    vertex_buffers = state::vertex_buffers, (start: u32, count: u32, views: *const VertexView), views[count];
    noted_barrier = list::barrier, (count: u32, barriers: *const Barrier), barriers[count];
    noted_texture_region = list::copy_texture_region,
        (dst: *const CopyLocation, x: u32, y: u32, z: u32, src: *const CopyLocation, source_box: *const [u32; 6]),
        dst[1], src[1], source_box[1];
    // (A view's handle is the address of its record: here, of the copy of it.)
    noted_clear_rtv = clear_rtv_at,
        (record: *const RtvRecord, color: *const [f32; 4], count: u32, rects: *const Rect), record[1], color[1], rects[count];
    noted_clear_dsv = clear_dsv_at,
        (record: *const RtvRecord, flags: u32, depth: f32, stencil: u8, count: u32, rects: *const Rect),
        record[1], rects[count];
}

extern "system" fn barrier(this: This, count: u32, barriers: *const Barrier) -> u32 {
    noted_barrier(this, count, barriers);
    // (No list method gives an action back: `list::barrier`.)
    0
}

extern "system" fn copy_texture_region(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
) {
    if noting(this).is_some() && list::rows_read_now(dst, src) {
        super::settle(this);
        return list::copy_texture_region(this, dst, x, y, z, src, source_box);
    }
    noted_texture_region(this, dst, x, y, z, src, source_box);
}

#[allow(clippy::too_many_arguments)] // the method's own arguments
extern "system" fn copy_texture_region_x(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
    _flags: u32,
) {
    copy_texture_region(this, dst, x, y, z, src, source_box);
}

fn clear_rtv_at(this: This, record: *const RtvRecord, color: *const [f32; 4], count: u32, rects: *const Rect) {
    list::clear_rtv(this, record as u64, color, count, rects);
}

fn clear_dsv_at(this: This, record: *const RtvRecord, flags: u32, depth: f32, stencil: u8, count: u32, rects: *const Rect) {
    list::clear_dsv(this, record as u64, flags, depth, stencil, count, rects);
}

extern "system" fn clear_rtv(this: This, handle: u64, color: *const [f32; 4], count: u32, rects: *const Rect) {
    noted_clear_rtv(this, handle as *const RtvRecord, color, count, rects);
}

extern "system" fn clear_dsv(this: This, handle: u64, flags: u32, depth: f32, stencil: u8, count: u32, rects: *const Rect) {
    noted_clear_dsv(this, handle as *const RtvRecord, flags, depth, stencil, count, rects);
}

// ---- what a call takes from the title's thread besides its arguments ----

/// A table bound, with the layout it was just filled by on this thread (0: it was not; `tablefill::noted`).
#[derive(Clone, Copy)]
struct Bound {
    compute: bool,
    slot: u32,
    handle: u64,
    layout: u64,
}

unsafe fn play_table(this: This, at: *const u8) -> usize {
    // SAFETY: `note_table`'s.
    let Bound { compute, slot, handle, layout } = unsafe { read(at) };
    // (None is told too: this thread's last fill is another table's.)
    tablefill::recall(if layout == 0 { (0, 0) } else { (handle, layout) });
    heard!(table, compute, slot, handle, layout);
    if compute {
        state::compute_table(this, slot, handle);
    } else {
        state::graphics_table(this, slot, handle);
    }
    one::<Bound>()
}

fn note_table(notes: &Notes, compute: bool, slot: u32, handle: u64) {
    let layout = tablefill::noted(handle).unwrap_or(0);
    notes.tape.write(play_table, Bound { compute, slot, handle, layout });
}

extern "system" fn compute_table(this: This, slot: u32, handle: u64) {
    match noting(this) {
        Some(notes) => note_table(notes, true, slot, handle),
        None => {
            heard!(table, true, slot, handle, tests::filled(handle));
            state::compute_table(this, slot, handle);
        }
    }
}

extern "system" fn graphics_table(this: This, slot: u32, handle: u64) {
    match noting(this) {
        Some(notes) => note_table(notes, false, slot, handle),
        None => {
            heard!(table, false, slot, handle, tests::filled(handle));
            state::graphics_table(this, slot, handle);
        }
    }
}

/// A root view bound, with the size the engine stored for it on this thread (`crate::rootsize`).
#[derive(Clone, Copy)]
struct Sized {
    compute: bool,
    slot: u32,
    address: u64,
    size: u64,
}

unsafe fn play_view(this: This, at: *const u8) -> usize {
    // SAFETY: `sized_views!`'s.
    let Sized { compute, slot, address, size } = unsafe { read(at) };
    heard!(sized_view, compute, slot, address, size);
    state::sized_view(this, compute, slot, address, size);
    one::<Sized>()
}

macro_rules! sized_views {
    ($($name:ident $compute:literal $uav:literal;)*) => {$(
        extern "system" fn $name(this: This, slot: u32, address: u64) {
            match noting(this) {
                Some(notes) => {
                    let size = state::root_size($compute, $uav, slot, address);
                    notes.tape.write(play_view, Sized { compute: $compute, slot, address, size });
                }
                None => {
                    #[cfg(test)]
                    tests::hears_view($compute, $uav, slot, address);
                    state::$name(this, slot, address);
                }
            }
        }
    )*};
}

sized_views! {
    compute_srv true false;
    graphics_srv false false;
    compute_uav true true;
    graphics_uav false true;
}

/// The render targets set, with the views their handles named then: the title writes its descriptors again for the next.
#[derive(Clone, Copy)]
struct Targets {
    count: usize,
    handles: [u64; TARGETS_MOST],
    views: [Option<RtvRecord>; TARGETS_MOST],
    depth: u64,
    depth_view: Option<RtvRecord>,
}

unsafe fn play_targets(this: This, at: *const u8) -> usize {
    // SAFETY: `targets`'s.
    let to: Targets = unsafe { read(at) };
    let (handles, views) = (&to.handles[..to.count], &to.views[..to.count]);
    heard!(targets, handles.to_vec(), to.depth);
    state::viewed_targets(this, handles, views, to.depth, to.depth_view);
    one::<Targets>()
}

extern "system" fn targets(this: This, count: u32, handles: *const u64, one_range: i32, depth: *const u64) {
    let noted = noting(this).is_some_and(|notes| {
        state::with_handles(count, handles, one_range, depth, |given, depth| {
            let mut to = Targets {
                count: given.len(),
                handles: [0; TARGETS_MOST],
                views: [None; TARGETS_MOST],
                depth,
                depth_view: crate::descriptor::dsv_record(depth),
            };
            let Some(handles) = to.handles.get_mut(..given.len()) else { return false };
            handles.copy_from_slice(given);
            to.views.iter_mut().zip(given).for_each(|(view, &h)| *view = crate::descriptor::rtv_record(h));
            notes.tape.write(play_targets, to);
            true
        })
    });
    if !noted {
        super::settle(this);
        #[cfg(test)]
        state::with_handles(count, handles, one_range, depth, |given, depth| heard!(targets, given.to_vec(), depth));
        state::targets(this, count, handles, one_range, depth);
    }
}

/// `D3D12_BARRIER_GROUP`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Group {
    kind: u32,
    count: u32,
    records: *const u8,
}

impl Group {
    /// The bytes of its barriers.
    fn bytes(&self) -> u32 {
        const GLOBAL: u32 = 0;
        const TEXTURE: u32 = 1;
        const BUFFER: u32 = 2;
        let each = match self.kind {
            GLOBAL => 16,
            TEXTURE => 64,
            BUFFER => 40,
            // (Not one the layer reads: `crate::barriers::read`.)
            _ => 0,
        };
        if self.records.is_null() { 0 } else { self.count.saturating_mul(each) }
    }
}

#[derive(Clone, Copy)]
struct Groups {
    count: u32,
    groups: *const Group,
}

unsafe fn play_groups(this: This, at: *const u8) -> usize {
    // SAFETY: `note_groups`'s.
    let (bytes, Groups { count, groups }): (usize, Groups) = unsafe { read_long(at) };
    #[cfg(test)]
    tests::hears_groups(count, groups);
    list::barrier_groups(this, count, groups.cast());
    bytes
}

fn groups_of_none(this: This, count: u32) {
    list::barrier_groups(this, count, std::ptr::null());
}

extern "system" fn barrier_groups(this: This, count: u32, groups: *const u8) {
    if groups.is_null() || count == 0 {
        return no_barrier_groups(this, count);
    }
    if let Some(notes) = noting(this) {
        if note_groups(notes, count, groups.cast()) {
            return;
        }
        super::settle(this);
    }
    #[cfg(test)]
    tests::hears_groups(count, groups.cast());
    list::barrier_groups(this, count, groups);
}

fn note_groups(notes: &Notes, count: u32, groups: *const Group) -> bool {
    // (More than a page holds of the groups alone: not looked at.)
    if count > 256 {
        return false;
    }
    // SAFETY: the title passes `count` groups.
    let given = unsafe { std::slice::from_raw_parts(groups, count as usize) };
    let records: usize = given.iter().map(|group| all(group.records, group.bytes())).sum();
    let Some(mut note) = notes.tape.long::<Groups>(all(groups, count) + records) else { return false };
    let groups = note.keep(groups, count);
    for (k, group) in given.iter().enumerate() {
        let records = note.keep(group.records, group.bytes());
        // SAFETY: the copy of the groups in the note, which nobody reads yet.
        unsafe { groups.cast_mut().add(k).write(Group { records, ..*group }) };
    }
    note.done(play_groups, Groups { count, groups });
    true
}

/// A wait for a memory value: what other lists' writes ask is told at the call, as it would be (`list::waited_at`).
extern "system" fn wait_value(this: This, address: u64, comparison: u32, reference: u32, mask: u32, flags: u32) {
    if noting(this).is_some() {
        list::waited_at(&list::ValueWait { address, comparison, reference: u64::from(reference), mask: Some(mask) });
    }
    noted_wait_value(this, address, comparison, reference, mask, flags);
}

extern "system" fn wait_value64(this: This, address: u64, comparison: u32, reference: u64, flags: u32) {
    if noting(this).is_some() {
        list::waited_at(&list::ValueWait { address, comparison, reference, mask: None });
    }
    noted_wait_value64(this, address, comparison, reference, flags);
}

/// The title writes into the block at once: it is made now, and the list's state told of it in its turn.
extern "system" fn allocate_upload(this: This, size: u32, alignment: u32) -> *mut u8 {
    unsafe fn play(this: This, at: *const u8) -> usize {
        // SAFETY: noted below.
        let (at, size) = unsafe { read::<(u64, u64)>(at) };
        heard!(allocate_upload, size);
        list::upload_block_given(this, at, size);
        one::<(u64, u64)>()
    }
    let Some(notes) = noting(this) else {
        let at = list::allocate_upload(this, size, alignment);
        #[cfg(test)]
        if !at.is_null() {
            heard!(allocate_upload, u64::from(size));
        }
        return at;
    };
    let at = list::upload_block(this, size, alignment);
    if !at.is_null() {
        notes.tape.write(play, (at as u64, u64::from(size)));
    }
    at
}

extern "system" fn close(this: This) -> HRESULT {
    unsafe fn play(this: This, _: *const u8) -> usize {
        heard!(close,);
        list::end_recording(this);
        // SAFETY: a list with notes: this is one of them.
        if let Some(notes) = of(this) {
            notes.over();
        }
        0
    }
    let Some(notes) = noting(this) else {
        super::settle(this);
        heard!(close,);
        return list::close(this);
    };
    notes.tape.write(play, ());
    notes.closed();
    list::phase_closed(this);
    S_OK
}

extern "system" fn reset(this: This, allocator: This, pipeline: This) -> HRESULT {
    unsafe fn play(this: This, at: *const u8) -> usize {
        // SAFETY: noted below.
        let pipeline: This = unsafe { read(at) };
        heard!(reset, pipeline);
        list::begin_recording(this, pipeline);
        one::<This>()
    }
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    let Some(notes) = of(this) else {
        return list::reset(this, allocator, pipeline);
    };
    // (A recording that was never submitted: what it still owes is carried out before it goes.)
    super::settle(this);
    let here = HERE.get();
    if here.list == 0 {
        notes.leave();
        heard!(reset, pipeline);
        return list::reset(this, allocator, pipeline);
    }
    HERE.set(Here { list: here.list.saturating_add(1), ..here });
    list::empty(this);
    notes.begin(here);
    notes.tape.write(play, pipeline);
    S_OK
}

extern "system" fn reset_x(this: This, allocator: This, pipeline: This, _flags: u32) -> HRESULT {
    reset(this, allocator, pipeline)
}

// ---- the tables ----

const NOTED: [(usize, *const ()); 48] = [
    (9, close as *const ()),
    (10, reset as *const ()),
    (12, draw as *const ()),
    (13, draw_indexed as *const ()),
    (14, dispatch as *const ()),
    (15, copy_buffer_region as *const ()),
    (16, copy_texture_region as *const ()),
    (17, copy_resource as *const ()),
    (19, resolve as *const ()),
    (20, topology as *const ()),
    (21, viewports as *const ()),
    (22, scissors as *const ()),
    (23, blend_factor as *const ()),
    (24, stencil_ref as *const ()),
    (25, set_pipeline as *const ()),
    (26, barrier as *const ()),
    (28, begin_query as *const ()),
    (29, end_query as *const ()),
    (30, resolve_queries as *const ()),
    (32, heaps as *const ()),
    (35, compute_table as *const ()),
    (36, graphics_table as *const ()),
    (37, compute_constant as *const ()),
    (38, graphics_constant as *const ()),
    (39, compute_constants as *const ()),
    (40, graphics_constants as *const ()),
    (41, compute_view as *const ()),
    (42, graphics_view as *const ()),
    (43, compute_srv as *const ()),
    (44, graphics_srv as *const ()),
    (45, compute_uav as *const ()),
    (46, graphics_uav as *const ()),
    (47, index_buffer as *const ()),
    (48, vertex_buffers as *const ()),
    (50, targets as *const ()),
    (51, clear_dsv as *const ()),
    (52, clear_rtv as *const ()),
    (59, execute_indirect as *const ()),
    (60, copy_memory as *const ()),
    (68, depth_bounds as *const ()),
    (69, write32 as *const ()),
    (70, write64 as *const ()),
    (71, wait_value as *const ()),
    (72, wait_value64 as *const ()),
    (83, copy_texture_region_x as *const ()),
    (84, copy_resource_x as *const ()),
    (127, dispatch_mesh as *const ()),
    (137, reset_x as *const ()),
];

const MORE_NOTED: [(usize, *const ()); 4] = [
    (78, dispatch_x as *const ()),
    (98, dispatch_mesh_x as *const ()),
    (129, sync_cache as *const ()),
    (130, sync_wait as *const ()),
];

const NEWER_NOTED: [(usize, *const ()); 3] = [
    (142, quad_mask as *const ()),
    (146, barrier_groups as *const ()),
    (148, allocate_upload as *const ()),
];

/// What records nothing, or records only for a tool and then finds everything before it carried out
/// (`list::apply_pix_marker_if`): the queries of the object, its release (which waits, `crate::object`), the PIX markers,
/// the states the host has no use for and the hint.
const LEFT: [usize; 12] = [0, 2, 7, 8, 33, 34, 56, 57, 58, 73, 99, 124];
const NEWER_LEFT: [usize; 2] = [59, 60];

const fn among(slot: usize, methods: &[(usize, *const ())]) -> bool {
    let mut i = 0;
    while i < methods.len() {
        if methods[i].0 == slot {
            return true;
        }
        i += 1;
    }
    false
}

const fn left(slot: usize, slots: &[usize]) -> bool {
    let mut i = 0;
    while i < slots.len() {
        if slots[i] == slot {
            return true;
        }
        i += 1;
    }
    false
}

/// Every method of a list is noted or left as it is, and none is both.
const EVERY: () = {
    let mut i = 0;
    while i < list::METHODS.len() + list::MORE_METHODS.len() {
        let slot =
            if i < list::METHODS.len() { list::METHODS[i].0 } else { list::MORE_METHODS[i - list::METHODS.len()].0 };
        assert!(
            (among(slot, &NOTED) || among(slot, &MORE_NOTED)) != left(slot, &LEFT),
            "a method of the command lists is neither noted nor left as it is"
        );
        i += 1;
    }
    let mut i = 0;
    while i < list::NEWER_METHODS.len() {
        let slot = list::NEWER_METHODS[i].0;
        assert!(among(slot, &NEWER_NOTED) != left(slot, &NEWER_LEFT), "a method of newer lists is neither noted nor left as it is");
        i += 1;
    }
    assert!(NOTED.len() + MORE_NOTED.len() + LEFT.len() == list::METHODS.len() + list::MORE_METHODS.len());
    assert!(NEWER_NOTED.len() + NEWER_LEFT.len() == list::NEWER_METHODS.len());
};

const fn table_of(newer: bool) -> [*const (); 160] {
    let () = EVERY;
    let mut f = list::list_table(newer);
    let mut i = 0;
    while i < NOTED.len() + MORE_NOTED.len() {
        let (slot, method) = if i < NOTED.len() { NOTED[i] } else { MORE_NOTED[i - NOTED.len()] };
        f[if newer { list::newer_slot(slot) } else { slot }] = method;
        i += 1;
    }
    let mut i = 0;
    while newer && i < NEWER_NOTED.len() {
        f[NEWER_NOTED[i].0] = NEWER_NOTED[i].1;
        i += 1;
    }
    f
}

pub(in crate::list) static LIST_FUNCTIONS: Table<160> = Table(table_of(false));
pub(in crate::list) static NEWER_LIST_FUNCTIONS: Table<160> = Table(table_of(true));

#[cfg(test)]
pub(super) mod tests;
