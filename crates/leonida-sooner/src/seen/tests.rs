//! Ours beside the title's, over worlds made up here.

use super::*;
use crate::testing::{Four, Random, alone, ns_of, title};

/// Numbers in a column, eight more than there are things, from a multiple of 64 on.
pub(super) struct Column<T> {
    all: Vec<T>,
    from: usize,
}

impl<T: Copy + Default> Column<T> {
    fn new(count: usize, mut of: impl FnMut(usize) -> T) -> Self {
        let mut all = vec![T::default(); count + 16 + 64 / size_of::<T>()];
        let from = all.as_ptr().align_offset(64);
        for n in 0..count + 8 {
            all[from + n] = of(n);
        }
        Self { all, from }
    }

    fn at(&self) -> *const T {
        self.all[self.from..].as_ptr()
    }

    fn at_mut(&mut self) -> *mut T {
        self.all[self.from..].as_mut_ptr()
    }

    pub(super) fn all_mut(&mut self) -> &mut [T] {
        &mut self.all[self.from..]
    }
}

/// Memory of the title's, by words, from a multiple of 64 on.
pub(super) struct Memory(pub(super) Column<u64>);

impl Memory {
    pub(super) fn new(bytes: usize) -> Self {
        Self(Column::new(bytes / 8, |_| 0))
    }

    pub(super) fn at(&self) -> usize {
        self.0.at() as usize
    }

    pub(super) fn put<T: Copy>(&mut self, at: usize, value: T) {
        assert!(at + size_of::<T>() <= self.0.all.len() * 8 - 128);
        // SAFETY: inside, just asked.
        unsafe { write(self.0.at_mut() as usize + at, value) };
    }
}

pub(super) fn ready() -> Option<usize> {
    let base = title()?;
    crate::TITLE.store(base, std::sync::atomic::Ordering::Relaxed);
    crate::usable().then_some(base)
}

/// One of the title's functions.
pub(super) fn theirs<F: Copy>(rva: usize) -> F {
    // SAFETY: the tests name it by what it is.
    unsafe { title_fn(rva) }
}

/// A grid with things in some of its fields.
fn grid(random: &mut Random, around: [f32; 2], many: usize) -> Memory {
    let mut grid = Memory::new(0x100);
    let width = [0x10, 0x20, 0x40][random.below(3)];
    let lines = 1024 / width;
    let columns = 1 + random.below(width);
    let lines = 1 + random.below(lines.min(255));
    let mut words = [0u64; 16];
    let (x, y) = (random.below(columns), random.below(lines));
    for _ in 0..random.below(many + 1) {
        let x = (x + random.below(8)).min(columns - 1);
        let y = (y + random.below(8)).min(lines - 1);
        let at = y * width + x;
        words[at / 64] |= 1 << (at % 64);
    }
    grid.put(0, words);
    let cell = random.between(0.5, 3.0);
    let low = random.between(-5.0, 5.0);
    let tall = random.between(0.1, 6.0);
    grid.put(
        0x80,
        [
            around[0] - cell * columns as f32 * random.between(0.0, 1.0),
            around[1] - cell * lines as f32 * random.between(0.0, 1.0),
            low,
            1.0,
        ],
    );
    grid.put(0x90, [cell, cell, tall, cell]);
    grid.put(0xA0, [columns as u8, lines as u8, width as u8, 0]);
    grid.put(0xA4, 1.0 / cell);
    grid.put(0xA8, low + tall);
    grid
}

/// What a view sees of the ground: from line to line, between two rows of edges that go from the
/// first to the last.
fn flat_shape(random: &mut Random, to: &mut Memory, at: usize) {
    let wide = [5.0, 60.0, 4000.0][random.below(3)];
    to.put(at, [-wide, -wide, wide, wide]);
    for (from, side) in [(0x10, -1.0), (0xA0, 1.0)] {
        let edges = 1 + random.below(4);
        let mut x = side * wide * random.between(0.1, 1.0);
        for edge in 0..edges {
            let line = |n: usize| wide * (2.0 * n as f32 / edges as f32 - 1.0);
            let (y, below) = (line(edge), line(edge + 1));
            let next = side * wide * random.between(0.1, 1.0);
            to.put(at + from + edge * 0x20, [x, y, next, below]);
            let slope = (next - x) / (below - y);
            to.put(at + from + edge * 0x20 + 0x10, [slope; 4]);
            x = next;
        }
        to.put(at + from + 0x80, edges as u32);
    }
}

type GridBounds = unsafe extern "win64" fn(usize, *mut [__m128; 2], usize);
type GridTouched = unsafe extern "win64" fn(usize, *const __m128) -> bool;

/// The title's function for the bounds first makes sure of its thread's own: that is done here.
/// And it fills memory by the C library's.
fn grid_functions(base: usize) -> (GridBounds, GridTouched) {
    unsafe extern "win64" fn nothing() {}
    unsafe extern "win64" fn fill(to: *mut u8, with: i32, len: usize) -> *mut u8 {
        // SAFETY: the caller's.
        unsafe { to.write_bytes(with as u8, len) };
        to
    }
    // SAFETY: nobody else runs the one, or has the other's address read.
    unsafe {
        crate::testing::jump_to(base + 0x55D_B994, nothing as *const () as usize);
        write(base + 0x679_4368, fill as *const () as usize);
    }
    (theirs(grids::BOUNDS), theirs(grids::TOUCHED))
}

#[test]
fn grids_are_seen_as_by_the_title() {
    let _one = alone();
    let Some(base) = ready() else { return };
    let (title_bounds, title_touched) = grid_functions(base);
    crate::testing::with_own_block(
        |_| (),
        || {
            let mut random = Random(32);
            let (mut whole, mut near) = (0, 0);
            for round in 0..60_000 {
                let place = [(); 2].map(|()| random.between(-40.0, 40.0));
                let grid = grid(&mut random, place, [0, 1, 6, 40][round % 4]);
                let mut shape = Memory::new(0x300);
                flat_shape(&mut random, &mut shape, 0);
                let bounds = |f: GridBounds| {
                    let mut out = [Four([0.0; 4]); 2];
                    // SAFETY: all of it is ours.
                    unsafe { f(grid.at(), out.as_mut_ptr().cast(), shape.at()) };
                    out.map(|four| four.0.map(f32::to_bits))
                };
                // SAFETY: as above.
                whole += usize::from(unsafe { grids::bounds(grid.at(), shape.at()) }.is_some());
                assert_eq!(bounds(title_bounds), bounds(grid_bounds), "{round}");
                let reach = [0.0, 3.0, 30.0, 300.0][random.below(4)];
                let around = Four([
                    place[0] + random.between(-9.0, 9.0),
                    place[1] + random.between(-9.0, 9.0),
                    random.between(-9.0, 9.0),
                    reach,
                ]);
                let touched = |f: GridTouched| {
                    // SAFETY: as above.
                    unsafe { f(grid.at(), (&raw const around).cast()) }
                };
                near += usize::from(touched(title_touched));
                assert_eq!(touched(title_touched), touched(grid_touched), "{round}");
            }
            println!("{whole} bounds by ours alone, {near} touched");
            assert!(whole > 10_000 && near > 10_000);
        },
    );
}

#[test]
#[ignore = "a measurement"]
fn ns_of_grids() {
    let _one = alone();
    let Some(base) = ready() else { return };
    let (title_bounds, title_touched) = grid_functions(base);
    crate::testing::with_own_block(
        |_| (),
        || {
            let mut random = Random(33);
            let grids: Vec<_> = (0..256).map(|_| grid(&mut random, [0.0; 2], 12)).collect();
            for wide in [4000.0f32, 40.0] {
                let mut shape = Memory::new(0x300);
                shape.put(0, [-wide, -wide, wide, wide]);
                for (from, side) in [(0x10, -1.0), (0xA0, 1.0)] {
                    shape.put(from, [side * wide, -wide, side * wide, wide]);
                    shape.put(from + 0x80, 1u32);
                }
                let run = |f: GridBounds| {
                    let mut out = [Four([0.0; 4]); 2];
                    for grid in &grids {
                        // SAFETY: all of it is ours.
                        unsafe { f(grid.at(), out.as_mut_ptr().cast(), shape.at()) };
                    }
                };
                let what = format!("a grid's bounds in {wide} metres");
                ns_of(
                    &what,
                    grids.len(),
                    || run(title_bounds),
                    || run(grid_bounds),
                );
            }
            for reach in [400.0f32, 10.0] {
                let around = Four([0.0, 0.0, 1.0, reach]);
                let run = |f: GridTouched| {
                    for grid in &grids {
                        // SAFETY: as above.
                        std::hint::black_box(unsafe { f(grid.at(), (&raw const around).cast()) });
                    }
                };
                let what = format!("whether a grid is within {reach} metres");
                ns_of(
                    &what,
                    grids.len(),
                    || run(title_touched),
                    || run(grid_touched),
                );
            }
        },
    );
}
