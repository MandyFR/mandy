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

    fn first(&self, count: usize) -> &[T] {
        &self.all[self.from..self.from + count]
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
    // SAFETY: the title is mapped there.
    unsafe { learn(base) };
    crate::usable().then_some(base)
}

/// One of the title's functions.
pub(super) fn theirs<F: Copy>(rva: usize) -> F {
    // SAFETY: the tests name it by what it is.
    unsafe { title_fn(rva) }
}

type BoxCovered = unsafe extern "win64" fn(
    *mut __m128,
    u8,
    *const __m128,
    *const __m128,
    f32,
    *const __m128,
    *const __m128,
    *const __m128,
    *const __m128,
    *const __m128,
    *const __m128,
    *const __m128,
);

/// A viewer and what stands in front of it.
struct Scene {
    /// To the screen, by columns; a point's fourth is how far ahead it is.
    turn: [Four; 4],
    eye: Four,
    ahead: [f32; 3],
    /// One over how far, four samples to a field.
    fields: Column<[f32; 4]>,
    frame: Four,
}

const NEAR: f32 = 0.25;

impl Scene {
    fn new(random: &mut Random) -> Self {
        let turn = random.between(0.0, std::f32::consts::TAU);
        let tilt = random.between(-0.6, 0.6);
        let ahead = [turn.cos() * tilt.cos(), turn.sin() * tilt.cos(), tilt.sin()];
        let right = [turn.sin(), -turn.cos(), 0.0];
        let down = [
            ahead[1] * right[2] - ahead[2] * right[1],
            ahead[2] * right[0] - ahead[0] * right[2],
            ahead[0] * right[1] - ahead[1] * right[0],
        ];
        let eye = [(); 3].map(|()| random.between(-50.0, 50.0));
        let mut rows = [[0.0f32; 4]; 4];
        for axis in 0..3 {
            rows[axis] = [
                right[axis] * 30.0 + ahead[axis] * 32.0,
                down[axis] * 30.0 + ahead[axis] * 18.0,
                ahead[axis],
                ahead[axis],
            ];
        }
        for n in 0..4 {
            rows[3][n] = -(0..3).map(|axis| rows[axis][n] * eye[axis]).sum::<f32>();
        }
        // Behind everything something far, and before it pieces that are nearer.
        let mut fields = Column::new(64 * 36, |_| [0.002f32; 4]);
        for _ in 0..random.below(7) {
            let (x, y) = (random.below(60), random.below(32));
            let (wide, tall) = (1 + random.below(50), 1 + random.below(30));
            let near = 1.0 / random.between(3.0, 120.0);
            for y in y..(y + tall).min(36) {
                for x in x..(x + wide).min(64) {
                    // SAFETY: inside.
                    let field = unsafe { &mut *fields.at_mut().add(y * 64 + x) };
                    for sample in field {
                        *sample = sample.max(near * random.between(0.999, 1.001));
                    }
                }
            }
        }
        if random.below(4) == 0 {
            for _ in 0..200 {
                let at = random.below(64 * 36);
                // SAFETY: inside.
                unsafe { (*fields.at_mut().add(at))[random.below(4)] = 0.002 };
            }
        }
        let frame = match random.below(4) {
            0 => [2.0, 1.0, 60.0, 33.0],
            _ => [0.0, 0.0, 64.0, 36.0],
        };
        Self {
            turn: rows.map(Four),
            eye: Four([eye[0], eye[1], eye[2], 0.0]),
            ahead,
            fields,
            frame: Four(frame),
        }
    }

    /// A box somewhere before the viewer, mostly.
    fn some_box(&self, random: &mut Random) -> [Four; 2] {
        let far = match random.below(4) {
            0 => random.between(-2.0, 10.0),
            _ => random.between(2.0, 160.0),
        };
        let size = random.between(0.02, 0.4) * far.abs().max(1.0);
        let mut low = [0.0; 4];
        let mut high = [0.0; 4];
        for axis in 0..3 {
            let middle = self.eye.0[axis] + self.ahead[axis] * far;
            let middle = middle + random.between(-0.9, 0.9) * far.abs();
            let half = size * random.between(0.0, 1.0);
            (low[axis], high[axis]) = (middle - half, middle + half);
        }
        if random.below(20) == 0 {
            high[random.below(3)] = low[0];
        }
        [Four(low), Four(high)]
    }

    /// Ours takes it over, tile by tile.
    fn keep(&self) {
        self.draw(12);
    }

    /// Or only a part, so that the title's own is asked.
    fn leave(&self) {
        self.draw(1);
    }

    fn draw(&self, tiles: usize) {
        for tile in 0..tiles {
            let mut to = Memory::new(0x40);
            let field = tile / 4 * 12 * 64 + tile % 4 * 16;
            // SAFETY: inside.
            to.put(8, unsafe { self.fields.at().add(field) } as usize);
            to.put(0x22, tile as u16);
            // SAFETY: as the title leaves it.
            unsafe { depths::drawn(to.at()) };
        }
    }

    fn ask(&self, ask: BoxCovered, along: u8, [low, high]: &[Four; 2]) -> bool {
        let mut out = Four([7.0; 4]);
        let scale = Four([1.0; 4]);
        let shift = Four([0.02; 4]);
        let least = Four([0.5; 4]);
        let eye = match along {
            0 => self.eye,
            _ => Four([self.ahead[0], self.ahead[1], self.ahead[2], 0.0]),
        };
        let four = |four: &Four| (&raw const *four).cast::<__m128>();
        // SAFETY: all of it is ours.
        unsafe {
            ask(
                (&raw mut out).cast(),
                along,
                self.turn.as_ptr().cast(),
                four(&scale),
                NEAR,
                self.fields.at().cast(),
                four(&eye),
                four(low),
                four(high),
                four(&shift),
                four(&self.frame),
                four(&least),
            );
        }
        let shows = out.0.map(|v| v > 0.0);
        assert_eq!(shows, [shows[0]; 4]);
        shows[0]
    }
}

#[test]
fn boxes_show_as_the_titles() {
    let _one = alone();
    let Some(_) = ready() else { return };
    let title_covered: BoxCovered = theirs(0x483_5F10);
    let mut random = Random(30);
    let (mut shown, mut others) = ([0; 2], Vec::new());
    for round in 0..3000 {
        let scene = Scene::new(&mut random);
        match round % 3 {
            0 => scene.leave(),
            _ => scene.keep(),
        }
        for _ in 0..200 {
            let along = u8::from(random.below(10) == 0);
            let some = scene.some_box(&mut random);
            let a = scene.ask(title_covered, along, &some);
            let b = scene.ask(box_covered, along, &some);
            shown[usize::from(a)] += 1;
            if a != b {
                others.push((round, along, some, a, b));
            }
        }
    }
    println!(
        "{} hidden, {} shown, {} other",
        shown[0],
        shown[1],
        others.len()
    );
    assert!(shown[0] > 50_000 && shown[1] > 50_000);
    assert!(others.is_empty(), "{:?}", &others[..others.len().min(5)]);
}

#[test]
#[ignore = "a measurement"]
fn ns_of_boxes() {
    let _one = alone();
    let Some(_) = ready() else { return };
    let title_covered: BoxCovered = theirs(0x483_5F10);
    let mut random = Random(31);
    for kept in [false, true] {
        let scenes: Vec<_> = (0..6).map(|_| Scene::new(&mut random)).collect();
        scenes
            .iter()
            .for_each(if kept { Scene::keep } else { Scene::leave });
        let asked: Vec<_> = (0..1200)
            .map(|n| (n % 6, scenes[n % 6].some_box(&mut random)))
            .collect();
        let run = |ask: BoxCovered| {
            for (scene, some) in &asked {
                std::hint::black_box(scenes[*scene].ask(ask, 0, some));
            }
        };
        let what = format!("a box, the picture kept: {kept}");
        ns_of(
            &what,
            asked.len(),
            || run(title_covered),
            || run(box_covered),
        );
    }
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

/// A block of things, by columns.
struct Things {
    handles: Column<u64>,
    links: Column<f32>,
    ranges: Column<f32>,
    shapes: Column<u32>,
    tags: Column<u32>,
    ids: Column<u32>,
    space: [Column<f32>; 7],
    near: Column<f32>,
    distance: Column<f32>,
    channels: Column<u32>,
    flags: Column<u32>,
    hits: Column<u64>,
    hidden: Column<u64>,
    local: Column<u32>,
    _grids: Vec<Memory>,
}

impl Things {
    /// `count` around `place`, in a space `wide` across, as seen from `eye`.
    fn new(
        random: &mut Random,
        count: usize,
        gridded: bool,
        place: [f32; 3],
        wide: f32,
        eye: [f32; 3],
    ) -> Self {
        let mut grids = vec![grid(random, [0.0; 2], 1)];
        let handles = Column::new(count, |_| {
            if !gridded || random.below(4) == 0 {
                return 0;
            }
            grids.push(grid(random, [place[0], place[1]], 10));
            grids.last().unwrap().at() as u64
        });
        let middle = [0, 1, 2]
            .map(|axis| Column::new(count, |_| place[axis] + random.between(-wide, wide) * 0.5));
        let half = [(); 3].map(|()| Column::new(count, |_| random.between(0.05, 6.0)));
        let of = |c: &[Column<f32>; 3], axis: usize, n: usize| c[axis].all[c[axis].from + n];
        let radius = Column::new(count, |n| {
            (0..3)
                .map(|axis| of(&half, axis, n).powi(2))
                .sum::<f32>()
                .sqrt()
        });
        let far = |n: usize| {
            let away = |axis: usize| (of(&middle, axis, n) - eye[axis]).powi(2);
            (0..3).map(away).sum::<f32>().sqrt()
        };
        let distance = Column::new(count, |n| far(n));
        let ([a, b, c], [d, e, f]) = (middle, half);
        Self {
            handles,
            links: Column::new(count, |_| random.between(5.0, 200.0)),
            ranges: Column::new(count, |_| random.between(0.1, 12.0)),
            shapes: Column::new(count, |_| {
                let tier = random.below(7) as u32;
                let class = [3, 4, 9, 12, 13, 2, 1, 5][random.below(8)];
                let reach = [0x10, 40, 200, 900][random.below(4)] + random.below(20) as u32;
                1 << (23 + tier) | tier << 20 | class << 16 | reach
            }),
            tags: Column::new(count, |_| {
                let group = (random.below(8) as u32) << 27;
                let class = 1 << (12 + random.below(15));
                let last = u32::from(random.below(12) != 0) << 31;
                last | group | class | random.next() as u32 & 0xFFF
            }),
            ids: Column::new(count, |_| random.next() as u32),
            space: [a, b, c, d, e, f, radius],
            near: Column::new(count, |n| (n % 7) as f32),
            distance,
            channels: Column::new(count, |_| 1 << random.below(6)),
            flags: Column::new(count, |_| random.next() as u32),
            hits: Column::new(count, |_| 0),
            hidden: Column::new(count, |_| 0),
            local: Column::new(count, |n| n as u32),
            _grids: grids,
        }
    }

    fn gridded(&self) -> bool {
        self._grids.len() > 1
    }

    fn rows(&mut self) -> Rows {
        let at = |n: usize| self.space[n].at();
        Rows {
            header: 0,
            handles: match self.gridded() {
                true => self.handles.at(),
                false => std::ptr::null(),
            },
            links: self.links.at().cast(),
            ranges: match self.gridded() {
                true => self.ranges.at(),
                false => std::ptr::null(),
            },
            shapes: self.shapes.at(),
            tags: self.tags.at(),
            ids: self.ids.at(),
            center: [at(0), at(1), at(2)],
            extent: [at(3), at(4), at(5)],
            radius: at(6),
            rest: [0; 3],
            near: self.near.at(),
            distance: self.distance.at(),
            channels: self.channels.at(),
            flags: self.flags.at(),
            hits: self.hits.at(),
            hidden: self.hidden.at_mut(),
            local: self.local.at(),
        }
    }
}

/// Room for the title to push what is left together in, as it makes it.
struct Room {
    rows: [usize; 26],
    _columns: Vec<Column<u64>>,
}

impl Room {
    fn new() -> Self {
        let columns: Vec<_> = (0..25).map(|_| Column::new(400, |_| 0u64)).collect();
        let mut rows = [0; 26];
        for (n, row) in rows.iter_mut().enumerate().take(25) {
            // (These four it leaves out.)
            if !matches!(n, 0 | 14 | 15 | 16 | 18 | 23) {
                *row = columns[n].at() as usize;
            }
        }
        Self {
            rows,
            _columns: columns,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Lamp,
    Player,
    Far,
    Sun,
}

/// The title's world, a block's context and its views.
struct World {
    world: Memory,
    context: Memory,
    _scene: Scene,
    _own: Vec<Memory>,
    views: Vec<Memory>,
    channels: Vec<u32>,
    eye: [f32; 3],
}

fn splat(to: &mut Memory, at: usize, value: f32) {
    to.put(at, [value; 4]);
}

/// A side: what is past it is outside. (Lanes of four, as the title has them.)
fn side(to: &mut Memory, at: usize, normal: [f32; 3], through: [f32; 3]) {
    let edge = -(0..3).map(|n| normal[n] * through[n]).sum::<f32>();
    for (n, value) in normal.into_iter().chain([edge]).enumerate() {
        splat(to, at + n * 0x10, value);
    }
}

fn some_way(random: &mut Random) -> [f32; 3] {
    let way = [(); 3].map(|()| random.between(-1.0, 1.0));
    let long = way.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-3);
    way.map(|v| v / long)
}

impl World {
    fn new(random: &mut Random, kinds: &[Kind], block: u32) -> Self {
        let scene = Scene::new(random);
        let eye = [scene.eye.0[0], scene.eye.0[1], scene.eye.0[2]];
        let mut world = Memory::new(0x2_9000);
        for at in (0x2_85C8..0x2_8680).step_by(4) {
            world.put(at, random.between(0.3, 2.0));
        }
        for tier in 0..8 {
            world.put(0x2_8600 + tier * 4, random.below(8) as u32);
            world.put(0x2_85E4 + tier * 4, random.between(5.0, 60.0));
        }
        world.put(0x2_861C, random.between(0.5, 2.0));
        world.put(0x2_8678, random.next() as u32);
        world.put(0x2_8680, random.next());
        // The sun's: sides, and four pieces around the viewer, each larger than the one before.
        let sides = random.below(9);
        for n in 0..16 {
            let normal = some_way(random);
            let through = [0, 1, 2].map(|axis| eye[axis] + normal[axis] * 150.0);
            let edge = -(0..3).map(|n| normal[n] * through[n]).sum::<f32>();
            for (part, value) in normal.into_iter().chain([edge]).enumerate() {
                world.put(
                    0x2_7A60 + (n >> 2) * 0x40 + (n & 3) * 4 + part * 0x10,
                    value,
                );
            }
        }
        world.put(0x2_7B60, sides as u32);
        world.put(0x2_7F67, 1u8);
        world.put(0x2_7F6A, random.below(2) as u8);
        world.put(0x2_7F6B, random.below(2) as u8);
        world.put(0x2_7F6C, random.below(2) as u8);
        let ways = [some_way(random), some_way(random), some_way(random)];
        for (n, way) in ways.iter().enumerate() {
            world.put(0x2_79F0 + n * 0x10, *way);
        }
        let along = |way: &[f32; 3]| (0..3).map(|n| way[n] * eye[n]).sum::<f32>();
        for step in 0..4 {
            let radius = 12.0 * 3f32.powi(step as i32) * random.between(0.8, 1.2);
            let none = random.below(8) == 0;
            world.put(0x2_7C20 + step * 4, if none { 0.0 } else { radius });
            world.put(
                0x2_7BF0 + step * 4,
                along(&ways[0]) + random.between(-9.0, 9.0),
            );
            world.put(
                0x2_7C00 + step * 4,
                along(&ways[1]) + random.between(-9.0, 9.0),
            );
            world.put(
                0x2_7CE0 + step * 4,
                along(&ways[2]) + random.between(-9.0, 9.0),
            );
            world.put(0x2_7CD0 + step * 4, random.between(20.0, 300.0));
            world.put(0x2_7CF0 + step * 4, [0, -1, -1, 1][random.below(4)]);
            world.put(0x2_7F50 + step * 4, random.between(0.6, 0.95));
        }
        for n in 0..3 {
            let lean = [
                random.between(-1.0, 1.0),
                random.between(-1.0, 1.0),
                random.between(0.8, 1.4),
            ];
            world.put(0x2_7C30 + n * 0x10, lean);
            world.put(
                0x2_7C60 + n * 0x10,
                [(); 3].map(|()| random.between(0.0, 1.0)),
            );
        }
        world.put(0x2_79C0, eye);
        world.put(0x2_79DC, random.between(1e-5, 1e-2));

        // (The sides for each channel are at its end: none.)
        let mut context = Memory::new(0xA000);
        let mut own = Vec::new();
        let mut picture = Memory::new(0x100);
        for (n, row) in scene.turn.iter().enumerate() {
            picture.put(n * 0x10, row.0);
        }
        picture.put(0x80, scene.frame.0);
        picture.put(0xA0, [0.5f32; 4]);
        picture.put(0xC0, [1.0f32, 1.0, NEAR, 1.0]);
        picture.put(0xD0, [0.02f32; 4]);
        // The player's five sides, once more for each channel.
        let mut frustum = Memory::new(0x120 * 66);
        let right = [scene.ahead[1], -scene.ahead[0], 0.0];
        for n in 0..8 {
            let normal: [f32; 3] = match n {
                0 => [0, 1, 2].map(|axis| right[axis] - scene.ahead[axis]),
                1 => [0, 1, 2].map(|axis| -right[axis] - scene.ahead[axis]),
                2 => [0, 1, 2].map(|axis| [0.0, 0.0, 1.0][axis] - scene.ahead[axis]),
                3 => [0, 1, 2].map(|axis| [0.0, 0.0, -1.0][axis] - scene.ahead[axis]),
                _ => scene.ahead.map(|v| -v),
            };
            let edge = -(0..3).map(|n| normal[n] * eye[n]).sum::<f32>();
            for (part, value) in normal.into_iter().chain([edge]).enumerate() {
                for channel in 0..64 {
                    let at = channel * 0x120 + (n >> 2) * 0x40 + (n & 3) * 4;
                    frustum.put(at + part * 0x10, value);
                }
            }
        }
        let mut kinds_of = Memory::new(0x100);
        (0..64).for_each(|channel| kinds_of.put(channel * 2, [1u8, 0]));
        let mut shape = Memory::new(0x80);
        shape.put(0x28, 1u8);

        let views: Vec<Memory> = kinds
            .iter()
            .enumerate()
            .map(|(n, &kind)| Self::view(random, kind, n as u32 * 3 + 1, eye, &mut own, shape.at()))
            .collect();
        context.put(0, world.at());
        context.put(8, picture.at());
        for (n, view) in views.iter().enumerate() {
            context.put(0x10 + n * 8, view.at());
        }
        context.put(0x1D0, views.len() as u32);
        context.put(0x1D8, views[0].at());
        context.put(0x1E0, shape.at());
        context.put(
            0x210,
            (0..kinds.len()).fold(0u64, |all, n| all | 1 << (n * 3 + 1)),
        );
        context.put(0x218, random.next() & random.next());
        context.put(0x220, random.next() & random.next() & random.next());
        context.put(0x230, random.below(2) as u8);
        context.put(0x240, [eye[0], eye[1], eye[2], 0.0]);
        context.put(0x264, block);
        let more = Memory::new(0x1000);
        context.put(0x258, more.at());
        context.put(0x270, scene.fields.at() as usize);
        context.put(0x280, frustum.at() + 0x120 * 16);
        context.put(0x288, kinds_of.at() + 2 * 16);
        match random.below(2) {
            0 => scene.leave(),
            _ => scene.keep(),
        }
        own.extend([picture, frustum, kinds_of, shape, more]);
        let channels = views.iter().map(|_| random.next() as u32).collect();
        Self {
            world,
            context,
            _scene: scene,
            _own: own,
            views,
            channels,
            eye,
        }
    }

    fn view(
        random: &mut Random,
        kind: Kind,
        id: u32,
        eye: [f32; 3],
        own: &mut Vec<Memory>,
        shape: usize,
    ) -> Memory {
        let mut view = Memory::new(0xB00);
        let mut flags = 0u64;
        let place = eye.map(|v| v + random.between(-60.0, 60.0));
        let size = random.between(4.0, 90.0);
        // Its sides, around its place.
        let sides = random.below(9);
        view.put(0x80, sides as u32);
        for n in 0..sides {
            let normal = some_way(random);
            let through = [0, 1, 2].map(|axis| place[axis] + normal[axis] * size * 0.7);
            side(&mut view, 0x90 + n * 0x40, normal, through);
            // The corner nearest to it, by what the title turns in a box's half.
            for (axis, value) in normal.into_iter().enumerate() {
                let turn = u32::from(value > 0.0) << 31;
                view.put(0x290 + n * 0x30 + axis * 0x10, [turn; 4]);
            }
        }
        for (at, by) in [(0x580, 1.0), (0x5D0, random.between(0.6, 1.5))] {
            for axis in 0..3 {
                splat(&mut view, at + axis * 0x10, place[axis]);
            }
            splat(&mut view, at + 0x30, size * by);
        }
        let mut some = |of: &[u32]| {
            of.iter().fold(0u64, |all, bit| match random.below(2) {
                0 => all,
                _ => all | 1 << bit,
            })
        };
        match kind {
            Kind::Lamp => flags |= some(&[0, 1, 20, 11, 12, 13, 3, 4, 7]),
            Kind::Player => flags |= 1 << 2 | some(&[15, 21, 22, 0, 1, 11, 20, 3]),
            Kind::Far => {
                flags |= [1u32, 12, 13, 18, 40, 41, 44]
                    .iter()
                    .fold(0, |all, bit| all | 1 << bit);
                flags |= some(&[3, 4, 7]);
            }
            Kind::Sun => flags |= 1 << 17,
        }
        view.put(0x708, flags);
        if kind != Kind::Far && random.below(3) == 0 {
            // Things it is told to leave out.
            let mut list = Memory::new(0x100);
            for n in 0..4 {
                let of = if n == 2 { 1 } else { shape };
                list.put(0x20 + n * 0x10, of);
                list.put(0x28 + n * 0x10, random.below(60) as u32);
            }
            list.put(0, list.at() + 0x20);
            list.put(8, 4u16);
            view.put(0x710, list.at());
            own.push(list);
        }
        view.put(0x718, id);
        let tagged = random.next() as u16 | random.next() as u16;
        view.put(0x720, tagged);
        view.put(0x722, random.below(12) as u8);
        view.put(
            0x726,
            [0xFF, 0x7F, 0x80, random.next() as u8 | 1][random.below(4)],
        );
        for tier in 0..7 {
            let near = [-1.0, 0.0, 0.0, 9.0][random.below(4)];
            view.put(0x72C + tier * 8, [near, random.between(20.0, 250.0)]);
        }
        for class in 0..15 {
            view.put(0x764 + class * 4, random.between(30.0, 400.0));
        }
        for class in 0..16 {
            let degrees = [0.0, 0.3, 2.0, 95.0][random.below(4)] * random.between(0.5, 1.5);
            view.put(0x7A0 + class * 4, degrees);
        }
        view.put(0x610, [eye[0], eye[1], eye[2], 0.0]);
        flat_shape(random, &mut view, 0x7E0);
        view
    }
}

/// The C library's, where the title has its address.
unsafe extern "win64" fn arctangent(y: f32, x: f32) -> f32 {
    y.atan2(x)
}

fn with_arctangent(base: usize) {
    // SAFETY: the title's place for it, which only these tests use.
    unsafe { write(base + 0x679_4620, arctangent as *const () as usize) };
    // What the title sets when it begins: how small is too small far off.
    // SAFETY: as above.
    unsafe {
        write(base + 0x855_0AB0, [0.8f32; 4]);
        write(base + 0x855_0AC0, 60f32);
        write(base + 0x855_0AC4, 2f32);
    }
}

fn kinds(random: &mut Random) -> Vec<Kind> {
    let of = [Kind::Lamp, Kind::Lamp, Kind::Player, Kind::Far, Kind::Sun];
    (0..1 + random.below(16))
        .map(|_| of[random.below(5)])
        .collect()
}

/// Asks all views of a block, the title's way or ours.
fn ask(world: &World, rows: &Rows, count: usize, room: &Room, ours: bool) {
    // (The title takes away from it what the block does not have.)
    let mut own = room.rows;
    let out = own.as_mut_ptr() as usize;
    // SAFETY: all of it is ours.
    unsafe {
        if ours {
            sift::sift(world.context.at(), rows, count);
        }
        let f = if ours { test } else { theirs::<Test>(TEST) };
        for (view, &channels) in world.views.iter().zip(&world.channels) {
            f(
                world.context.at(),
                out,
                rows,
                count as u32,
                view.at(),
                channels,
            );
        }
    }
}

#[test]
fn views_see_as_the_titles() {
    let _one = alone();
    let Some(base) = ready() else { return };
    with_arctangent(base);
    grid_functions(base);
    crate::testing::with_own_block(
        |_| (),
        || {
            let mut random = Random(34);
            let room = Room::new();
            let (mut seen, mut hidden, mut hits) = (0u64, 0u64, 0u64);
            let mut others = Vec::new();
            for round in 0..6000 {
                let kinds = kinds(&mut random);
                // (Only a block with grids has ranges too, and is asked for either.)
                let gridded = random.below(3) == 0;
                let grids = u32::from(gridded);
                let block = [0, 1, 2, 4, 5, 6, grids << 13, grids << 8];
                let block = block[random.below(8)];
                let world = World::new(&mut random, &kinds, block);
                let count = [1 + random.below(320), 1 + random.below(20)][round % 2];
                let place = world.eye.map(|v| v + random.between(-50.0, 50.0));
                let wide = [4.0, 40.0, 150.0][random.below(3)];
                let mut things = Things::new(&mut random, count, gridded, place, wide, world.eye);
                if things.gridded() && round % 4 == 0 {
                    things.links = Column::new(count, |_| 1e6);
                }
                let run = |things: &mut Things, world: &World, ours: bool| {
                    things.hidden = Column::new(count, |n| u64::from(n % 9 == 0) * 0x1248);
                    things.hits = Column::new(count, |_| 0);
                    let rows = things.rows();
                    ask(world, &rows, count, &room, ours);
                    (
                        things.hidden.first(count).to_vec(),
                        things.hits.first(count).to_vec(),
                    )
                };
                let a = run(&mut things, &world, false);
                let b = run(&mut things, &world, true);
                let all = world.context.0.first(0x60)[0x210 / 8];
                for n in 0..count {
                    // (What is behind something in a view that does not see it nobody asks.)
                    let (theirs, ours) = (a.0[n], b.0[n]);
                    let (their_hits, our_hits) = (a.1[n] & !theirs, b.1[n] & !ours);
                    if theirs != ours || their_hits != our_hits {
                        let other = (theirs ^ ours) | (their_hits ^ our_hits);
                        let view = (other.trailing_zeros() / 3) as usize;
                        others.push(format!(
                            "{round}, {n} of {count}: {theirs:#x} {ours:#x}, hits {their_hits:#x} \
                             {our_hits:#x}; {:?}, flags {:#x}, block {block:#x}, gridded {}, \
                             shape {:#x}, tags {:#x}",
                            kinds.get(view),
                            world.views[view].0.first(0x100)[0x708 / 8],
                            things.gridded(),
                            things.shapes.first(count)[n],
                            things.tags.first(count)[n],
                        ));
                    }
                    seen += u64::from((!theirs & all).count_ones());
                    hidden += u64::from((theirs & all).count_ones());
                    hits += u64::from(their_hits.count_ones());
                }
            }
            println!("{seen} seen, {hidden} not, {hits} of those seen behind something");
            let few = &others[..others.len().min(20)];
            assert!(others.is_empty(), "{} others: {few:#?}", others.len());
            assert!(seen > 100_000 && hits > 1000);
        },
    );
}

#[test]
#[ignore = "a measurement"]
fn ns_of_views() {
    let _one = alone();
    let Some(base) = ready() else { return };
    with_arctangent(base);
    grid_functions(base);
    crate::testing::with_own_block(
        |_| (),
        || {
            let room = Room::new();
            let many = [Kind::Lamp; 24];
            let mixed = [
                &[Kind::Player, Kind::Far, Kind::Sun][..],
                &[Kind::Lamp; 13][..],
            ]
            .concat();
            for (name, kinds) in [
                ("the player's view", &[Kind::Player][..]),
                ("the view for what is far", &[Kind::Far]),
                ("the sun's", &[Kind::Sun]),
                ("24 lamps", &many),
                ("all of those, 13 lamps", &mixed),
            ] {
                for (count, wide) in [(320, 40.0), (80, 20.0), (24, 8.0)] {
                    let mut random = Random(35);
                    let mut all: Vec<_> = (0..40)
                        .map(|_| {
                            let world = World::new(&mut random, kinds, 0);
                            let place = world.eye.map(|v| v + random.between(-50.0, 50.0));
                            let things =
                                Things::new(&mut random, count, false, place, wide, world.eye);
                            (world, things)
                        })
                        .collect();
                    let calls = all.len();
                    let all = std::cell::RefCell::new(&mut all);
                    let run = |ours: bool| {
                        for (world, things) in all.borrow_mut().iter_mut() {
                            let from = things.hidden.from;
                            things.hidden.all[from..from + count].fill(0);
                            let rows = things.rows();
                            ask(world, &rows, count, &room, ours);
                        }
                    };
                    let what = format!("{name}, a block of {count}");
                    ns_of(&what, calls, || run(false), || run(true));
                }
            }
        },
    );
}

/// By how many things a block has, and with which views.
#[test]
#[ignore = "a measurement"]
fn ns_of_shares() {
    let _one = alone();
    let Some(base) = ready() else { return };
    with_arctangent(base);
    grid_functions(base);
    crate::testing::with_own_block(
        |_| (),
        || {
            let room = Room::new();
            let of = |some: &[Kind], lamps: usize| [some, &vec![Kind::Lamp; lamps]].concat();
            use Kind::{Far, Player, Sun};
            for (name, kinds) in [
                ("player", of(&[Player], 0)),
                ("far", of(&[Far], 0)),
                ("sun", of(&[Sun], 0)),
                ("1 lamp", of(&[], 1)),
                ("5 lamps", of(&[], 5)),
                ("24 lamps", of(&[], 24)),
                ("player, far, sun", of(&[Player, Far, Sun], 0)),
                ("and 4 lamps", of(&[Player, Far, Sun], 4)),
                ("and 13 lamps", of(&[Player, Far, Sun], 13)),
            ] {
                for count in [16, 24, 32, 48, 64, 96, 128, 192, 320] {
                    let wide = (count as f32).sqrt() * 2.2;
                    let mut random = Random(35);
                    let mut all: Vec<_> = (0..150)
                        .map(|_| {
                            let world = World::new(&mut random, &kinds, 0);
                            let place = world.eye.map(|v| v + random.between(-50.0, 50.0));
                            let eye = world.eye;
                            let things = Things::new(&mut random, count, false, place, wide, eye);
                            (world, things)
                        })
                        .collect();
                    let mut best = [f64::MAX; 2];
                    let from = std::time::Instant::now();
                    while from.elapsed().as_millis() < 150 {
                        for (ours, best) in [false, true].into_iter().zip(&mut best) {
                            // (The first is not counted: the one before has left its own.)
                            for time in 0..4 {
                                let from = std::time::Instant::now();
                                for (world, things) in &mut all {
                                    let at = things.hidden.from;
                                    things.hidden.all[at..at + count].fill(0);
                                    let rows = things.rows();
                                    ask(world, &rows, count, &room, ours);
                                }
                                if time > 0 {
                                    *best = best.min(from.elapsed().as_secs_f64() * 1e9 / 150.0);
                                }
                            }
                        }
                    }
                    let less = (best[1] / best[0] - 1.0) * 100.0;
                    println!(
                        "{name}, {count}: {:.0} ns the title's, {:.0} ns ours, {less:+.0} %",
                        best[0], best[1],
                    );
                }
            }
        },
    );
}

/// What the title is told of things that are torn.
static TORN: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

unsafe extern "win64" fn torn(list: *const (*const usize, u32)) {
    // SAFETY: a list and how long it is.
    let list = unsafe { std::slice::from_raw_parts((*list).0, (*list).1 as usize) };
    TORN.lock().unwrap().extend(list);
}

type Listed = unsafe extern "win64" fn(usize, *mut Lines, *const Rows, u32, usize);

/// A block for lines: its things' names, one after the other or in larger pieces.
fn named(world: &mut World, packed: bool) -> (Memory, usize) {
    let mut names = Memory::new(330 * 0x50);
    let mut shape = Memory::new(0x100);
    let size = if packed { 0x50 } else { 8 };
    for n in 0..328 {
        let name = if n % 11 == 5 { 0 } else { 0x1_0000 + n * 0x100 };
        names.put(n * size, name);
    }
    shape.put(0x28, u8::from(!packed));
    shape.put(if packed { 8 } else { 0x50 }, names.at());
    world.context.put(0x1E0, shape.at());
    world.context.put(0x1EC, 4u32);
    // (The first of the title's two is told where that is written.)
    let from = names.at() + 4 * size;
    shape.put(0x90, from);
    let at = if packed { from } else { shape.at() + 0x90 };
    world._own.push(shape);
    (names, at)
}

#[test]
fn lines_are_the_titles() {
    let _one = alone();
    let Some(_) = ready() else { return };
    let mut random = Random(36);
    let mut all = 0;
    for round in 0..8000 {
        let kinds = kinds(&mut random);
        let block = random.below(4) as u32;
        let mut world = World::new(&mut random, &kinds, block);
        world.world.put(0x2_8568, torn as *const () as usize);
        let count = 1 + random.below(320);
        let mut things = Things::new(&mut random, count, false, world.eye, 300.0, world.eye);
        let seen = world.context.0.first(0x60)[0x210 / 8];
        things.hidden = Column::new(count, |_| match random.below(3) {
            0 => seen,
            _ => random.next() & seen,
        });
        things.hits = Column::new(count, |_| random.next() & random.next());
        let packed = round % 2 == 0;
        let (_names, names) = named(&mut world, packed);
        let rows = things.rows();
        let run = |f: Listed| {
            let mut lines = Memory::new(0x10 + 340 * size_of::<Line>());
            lines.put(4, 3u32);
            TORN.lock().unwrap().clear();
            let to = lines.0.at_mut().cast();
            // SAFETY: all of it is ours.
            unsafe { f(world.context.at(), to, &rows, count as u32, names) };
            let torn = TORN.lock().unwrap().clone();
            // SAFETY: as above.
            let made = unsafe { (*to).count } as usize;
            (made, lines.0.first(2 + 4 * made).to_vec(), torn)
        };
        let f = theirs(if packed { 0x4F2_E420 } else { 0x4F2_DA60 });
        let (a, b) = (run(f), run(listed));
        assert_eq!(a.0, b.0, "{round}");
        assert_eq!(a.2, b.2, "{round}");
        all += a.0 - 3;
        for n in 0..a.0 {
            let line = |of: &[u64]| of[2 + 4 * n..6 + 4 * n].to_vec();
            let (a, b) = (line(&a.1), line(&b.1));
            assert_eq!(a, b, "{round}, line {n}: {a:x?} {b:x?}");
        }
    }
    println!("{all} lines");
    assert!(all > 100_000);
}

#[test]
#[ignore = "a measurement"]
fn ns_of_lines() {
    let _one = alone();
    let Some(_) = ready() else { return };
    for part in [1, 4] {
        for packed in [false, true] {
            let mut random = Random(37);
            let kinds = [Kind::Lamp; 16];
            let mut world = World::new(&mut random, &kinds, 0);
            world.world.put(0x2_8568, torn as *const () as usize);
            world.world.put(0x2_8678, !0u32);
            let mut things = Things::new(&mut random, 320, false, world.eye, 300.0, world.eye);
            let seen = world.context.0.first(0x60)[0x210 / 8];
            things.hidden = Column::new(320, |_| match random.below(part) {
                0 => random.next() & seen,
                _ => seen,
            });
            let (_names, names) = named(&mut world, packed);
            let rows = things.rows();
            let mut lines = Memory::new(0x10 + 340 * size_of::<Line>());
            let to = lines.0.at_mut().cast::<Lines>();
            let run = |f: Listed| {
                // SAFETY: all of it is ours.
                unsafe {
                    (*to).count = 0;
                    f(world.context.at(), to, &rows, 320, names);
                }
            };
            let f = theirs(if packed { 0x4F2_E420 } else { 0x4F2_DA60 });
            let what = format!("320 things, one of {part} seen, packed: {packed}");
            ns_of(&what, 1, || run(f), || run(listed));
        }
    }
}
