//! What is seen: which of the world's things each view (the player's, the sun's, the lamps', that
//! for what is far off) draws.
//!
//! The title keeps things in blocks of up to 320, as columns ([`Rows`]), and asks each view of a
//! block after the other which it sees: a bit is set for every view that does not. What any view
//! sees becomes a line of a list. All of that is on its job workers, in every frame. Ours are put
//! where the title calls its own:
//!
//! - [`gather`]: the title fills the columns, and [`sift`] then finds what no view needs to be
//!   asked about;
//! - [`test`]: one view and a block, by kind ([`plain`], [`camera`], [`distant`]); what is none of
//!   those the title does (the sun's view, and what is far where a block has few things: it is
//!   as soon there);
//! - [`listed`]: the lines, and [`emitted`]: what becomes of them ([`emit`]);
//! - [`covered`], [`box_covered`], [`drawn`]: whether a box is behind what stands in front, by the
//!   title's small picture ([`boxes`], [`depths`]);
//! - [`grid_bounds`], [`grid_touched`]: grids of small things ([`grids`]).
//!
//! It wants AVX2, FMA, POPCNT and BMI ([`crate::usable`]). (Adapted from a GPL-3.0-or-later port.)

/// An array of what `$e` is for each number below `$n`, without a call ([`for_each!`]).
macro_rules! make {
    (3, |$i:ident| $e:expr) => { for_each!($i in [0, 1, 2] => $e) };
    (4, |$i:ident| $e:expr) => { for_each!($i in [0, 1, 2, 3] => $e) };
    (6, |$i:ident| $e:expr) => { for_each!($i in [0, 1, 2, 3, 4, 5] => $e) };
    (8, |$i:ident| $e:expr) => { for_each!($i in [0, 1, 2, 3, 4, 5, 6, 7] => $e) };
    (9, |$i:ident| $e:expr) => { for_each!($i in [0, 1, 2, 3, 4, 5, 6, 7, 8] => $e) };
}

/// An array of what becomes of each of the `$n` in `$from`, without a call.
macro_rules! each {
    ($n:tt, $from:expr, |$v:pat_param| $e:expr) => {{
        let from = $from;
        make!($n, |i| {
            let $v = from[i];
            $e
        })
    }};
    ($n:tt, $from:expr, $f:expr) => {{
        let from = $from;
        make!($n, |i| $f(from[i]))
    }};
}

mod boxes;
mod camera;
mod depths;
mod distant;
mod emit;
mod grids;
mod plain;
mod record;
mod sift;

use std::arch::x86_64::*;

/// One of the title's calls gives us these for a block: columns, a row for each thing.
#[repr(C)]
pub(crate) struct Rows {
    header: usize,
    handles: *const u64,
    links: *const u32,
    ranges: *const f32,
    shapes: *const u32,
    tags: *const u32,
    ids: *const u32,
    center: [*const f32; 3],
    extent: [*const f32; 3],
    radius: *const f32,
    rest: [usize; 3],
    near: *const f32,
    distance: *const f32,
    channels: *const u32,
    flags: *const u32,
    /// For each thing a bit for every view it is behind something in.
    hits: *const u64,
    /// And for every view that does not see it.
    hidden: *mut u64,
    /// Its number in the block.
    local: *const u32,
}

/// A line of the list of what is drawn.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Line {
    object: usize,
    distance: f32,
    flags: u32,
    views: u64,
    kind: u64,
}

#[repr(C)]
pub(crate) struct Lines {
    room: u32,
    count: u32,
    rest: u64,
    lines: [Line; 0],
}

/// What [`record`] wants to know of the block, from the title's context.
struct Block {
    world: usize,
    shape: usize,
    first: u32,
    flags: u32,
    seen: u64,
    loaders: u64,
    reserved: u64,
    answers: bool,
    main: usize,
}

const _: () = {
    assert!(size_of::<Line>() == 0x20);
    assert!(std::mem::offset_of!(Lines, lines) == 0x10);
    assert!(std::mem::offset_of!(Rows, shapes) == 0x20);
    assert!(std::mem::offset_of!(Rows, center) == 0x38);
    assert!(std::mem::offset_of!(Rows, radius) == 0x68);
    assert!(std::mem::offset_of!(Rows, near) == 0x88);
    assert!(std::mem::offset_of!(Rows, flags) == 0xA0);
    assert!(std::mem::offset_of!(Rows, local) == 0xB8);
};

/// Where a view has its number, below 64.
const VIEW_ID: usize = 0x718;

/// The title's own, for what ours leave to them.
const GATHER: usize = 0x4F2_EA90;
const TEST: usize = 0x9_6F50;

type Test = unsafe extern "win64" fn(usize, usize, *const Rows, u32, usize, u32);
type Gather = unsafe extern "win64" fn(usize, *mut Rows, usize, *mut u32);

fn base() -> usize {
    crate::title()
}

/// # Safety
/// A `T` can be read there.
#[inline(always)]
unsafe fn read<T: Copy>(at: usize) -> T {
    // SAFETY: by contract.
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// A `T` can be written there.
#[inline(always)]
unsafe fn write<T>(at: usize, value: T) {
    // SAFETY: by contract.
    unsafe { (at as *mut T).write_unaligned(value) }
}

#[inline(always)]
fn fetch(at: usize) {
    // SAFETY: any address may be asked for.
    unsafe { _mm_prefetch::<_MM_HINT_T0>(at as *const i8) };
}

/// One of the title's functions.
///
/// # Safety
/// `F` is what the function at `rva` is.
#[inline(always)]
unsafe fn title_fn<F: Copy>(rva: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    let at = base() + rva;
    // SAFETY: by contract.
    unsafe { std::mem::transmute_copy(&at) }
}

/// Before the title runs: what is taken from its tables once.
///
/// # Safety
/// The title is mapped at `base`, and the code of [`crate::GROUPS`] is there.
pub(crate) unsafe fn learn(base: usize) {
    // SAFETY: by contract.
    unsafe { boxes::learn(base) };
}

impl Block {
    /// # Safety
    /// `context` is the title's.
    unsafe fn of(context: usize) -> Self {
        // SAFETY: by contract; the title's own places.
        unsafe {
            Self {
                world: read(context),
                shape: read(context + 0x1E0),
                first: read(context + 0x1EC),
                flags: read(context + 0x264),
                seen: read(context + 0x210),
                loaders: read(context + 0x218),
                reserved: read(context + 0x220),
                answers: read::<u8>(context + 0x230) == 1,
                main: read(context + 0x1D8),
            }
        }
    }
}

/// Adds the lines of a block to a list (`title+0x4f2da60` and `0x4f2e420`, which differ in how the
/// block names its things).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn listed(
    context: usize,
    lines: *mut Lines,
    rows: *const Rows,
    count: u32,
    _shape: usize,
) {
    // SAFETY: by contract.
    unsafe {
        let to = (&raw mut (*lines).lines).cast::<Line>();
        let first = (*lines).count as usize;
        let block = Block::of(context);
        (*lines).count = record::record(&block, &*rows, count as usize, to, first) as u32;
    }
}

/// Goes over the lines of a block once they are all there (`title+0x4f2ab60`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn emitted(lines: *mut Line, count: u32) {
    // SAFETY: by contract.
    unsafe {
        if count != 0 {
            emit::emit(std::slice::from_raw_parts_mut(lines, count as usize));
        }
    }
}

/// The title has drawn a tile of its small picture (`title+0x52834d0`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn drawn(lists: usize, to: usize, arena: usize) {
    // SAFETY: by contract.
    unsafe {
        title_fn::<depths::Draw>(depths::DRAW)(lists, to, arena);
        depths::drawn(to);
    }
}

/// Whether the outline `kind` of the box with these corners shows (`title+0x4834f00`): four numbers
/// above nought if it does, 0 if it does not. (The title says 1 or the largest number there is;
/// here it is 1. All who ask, 22 places, ask whether it is above nought.)
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn covered(
    out: *mut __m128,
    matrix: *const __m128,
    scale: *const __m128,
    near: f32,
    depths: *const __m128,
    corners: *const __m128,
    kind: u32,
    shift: *const __m128,
    frame: *const __m128,
    least: *const __m128,
) {
    // SAFETY: by contract.
    unsafe {
        let shape = boxes::Box3 {
            matrix,
            scale,
            near,
            depths,
            map: depths::Map::of(depths),
            corners,
            // (It is 16 bits, and what is above them is anything.)
            kind: kind & 0xFFFF,
            shift,
            frame,
            least,
        };
        match shape.shown() {
            Some(shown) => boxes::tell(out, shown),
            None => title_fn::<boxes::Hidden>(boxes::HIDDEN)(
                out, matrix, scale, near, depths, corners, kind, shift, frame, least,
            ),
        }
    }
}

/// Whether the box from `low` to `high` shows, for a viewer at `eye` or, `along`, one that looks
/// that way from far off (`title+0x4835f10`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn box_covered(
    out: *mut __m128,
    along: u8,
    matrix: *const __m128,
    scale: *const __m128,
    near: f32,
    depths: *const __m128,
    eye: *const __m128,
    low: *const __m128,
    high: *const __m128,
    shift: *const __m128,
    frame: *const __m128,
    least: *const __m128,
) {
    // SAFETY: by contract.
    unsafe {
        let face = match along {
            0 => boxes::Face::of(eye.read()),
            _ => boxes::Face::along(eye.read()),
        };
        // (From inside it has no outline, and shows.)
        let Some((kind, corners)) = face.corners(low.read(), high.read()) else {
            return boxes::tell(out, true);
        };
        let corners = corners.as_ptr();
        covered(
            out, matrix, scale, near, depths, corners, kind, shift, frame, least,
        );
    }
}

/// From where to where what a grid has inside `shape` goes (`title+0x4efde00`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn grid_bounds(grid: usize, out: *mut [__m128; 2], shape: usize) {
    // SAFETY: by contract.
    unsafe { out.write(grids::within(grid, shape)) };
}

/// Whether anything a grid has is in the ball `around` (`title+0x4e9a620`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn grid_touched(grid: usize, around: *const __m128) -> bool {
    // SAFETY: by contract.
    unsafe { grids::touches(grid, &*around) }
}

/// Fills the columns of a block (`title+0x4f2ea90`), and finds what no view need be asked about.
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn gather(
    context: usize,
    rows: *mut Rows,
    which: usize,
    count: *mut u32,
) {
    // SAFETY: by contract.
    unsafe {
        title_fn::<Gather>(GATHER)(context, rows, which, count);
        sift::sift(context, &*rows, *count as usize);
    }
}

/// Sets the bit of `view` for each of the block's things that it does not see
/// (`title+0x96f50`).
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn test(
    context: usize,
    out: usize,
    rows: *const Rows,
    count: u32,
    view: usize,
    channels: u32,
) {
    // SAFETY: by contract.
    unsafe {
        let (table, many) = (&*rows, count as usize);
        let id = read::<u32>(view + VIEW_ID) & 63;
        let left = sift::left(context, id);
        let done = left == Some(0)
            || plain::test(context, table, many, view, channels)
            || camera::test(context, table, many, view)
            || many >= distant::FEW && distant::test(context, table, many, view, channels);
        if !done {
            title_fn::<Test>(TEST)(context, out, rows, count, view, channels);
        }
    }
}

#[cfg(test)]
mod tests;
