//! What is seen: the title keeps the world's things in blocks, and asks which of them each view (the
//! player's, the sun's, the lamps') draws. What any view sees becomes a line of a list. All of that
//! is on its job workers, in every frame. Two parts of it are ours:
//!
//! - [`emitted`]: what becomes of the lines ([`emit`]);
//! - [`grid_bounds`], [`grid_touched`]: grids of small things ([`grids`]).
//!
//! It wants AVX2, FMA, POPCNT and BMI ([`crate::usable`]). (Adapted from a GPL-3.0-or-later port.)
//!
//! (The views' own look at a block and the boxes behind what stands in front were faster by themselves
//! as well, and gave the game nothing: 0.03 ms of a frame of 23, give or take 0.10. They are the title's.)

mod emit;
mod grids;

use std::arch::x86_64::*;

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

const _: () = assert!(size_of::<Line>() == 0x20);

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

#[cfg(test)]
mod tests;
