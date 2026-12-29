use super::super::tests::{Memory, ready, theirs};
use super::*;
use crate::testing::{Random, alone, jump_to, ns_of};
use std::sync::Mutex;

const THEIRS: usize = 0x4F2_AB60;
const HOLD: usize = 0x4F2_B340;
const REACHED: usize = 0x4F2_B550;
/// Things to a pool, and the bytes of each.
const THINGS: usize = 700;
const STRIDE: usize = 0x140;

type Emit = unsafe extern "win64" fn(*mut Line, u32);

static HELD_BACK: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

/// In the place of the title's list of what is kept, which has a lock and room to be made.
unsafe extern "win64" fn holds(class: u32, object: usize) {
    HELD_BACK.lock().unwrap().push((class & 15, object));
}

/// In the place of a look at rooms and gates: some are out of reach.
unsafe extern "win64" fn reached(object: usize, main: bool, far: f32) -> bool {
    !main && far == 12.5 && (object / STRIDE).is_multiple_of(3)
}

/// The ball around a thing, which its kind says.
unsafe extern "win64" fn ball(object: usize, out: *mut [f32; 4]) -> usize {
    // SAFETY: the title's room for it, and a thing of the test's.
    unsafe {
        out.write_unaligned(read(object + 0xF0));
        (*out)[3] = 2.0;
    }
    out as usize
}

/// (An import of the title's, as the next.)
unsafe extern "win64" fn copy(to: *mut u8, from: *const u8, bytes: usize) -> *mut u8 {
    // SAFETY: as the title asks.
    unsafe { to.copy_from(from, bytes) };
    to
}

unsafe extern "win64" fn arc_cosine(value: f32) -> f32 {
    value.acos()
}

/// Bounds of a kind that has its own way.
unsafe extern "win64" fn odd_box(object: usize, out: *mut [__m128; 2]) -> usize {
    // SAFETY: as above.
    unsafe { out.write([read(object + 0xF0), read(object + 0x100)]) };
    out as usize
}

struct World {
    pools: Vec<Memory>,
    marks: Memory,
    parts: Memory,
    asks: Memory,
    _own: Vec<Memory>,
}

fn put<T>(rva: usize, value: T) {
    // SAFETY: the title's data, which nobody else has now.
    unsafe { write(base() + rva, value) };
}

impl World {
    fn new(random: &mut Random) -> Self {
        let mut own = Vec::new();
        // SAFETY: nobody else runs them.
        unsafe {
            jump_to(base() + HOLD, holds as *const () as usize);
            jump_to(base() + REACHED, reached as *const () as usize);
        }
        put(0x679_4358, copy as *const () as usize);
        put(0x679_45F8, arc_cosine as *const () as usize);
        // Kinds of things: a box of its model's, of its part's, of its own way, of another.
        let kinds: Vec<usize> = [
            (0x4F2_B110, 0x4F2_B260, 0x4F2_B490),
            (0x4F2_B110, 0x4F2_B280, 0x4F2_B4E0),
            (0x4F2_B110, 0, 0x4F2_B490),
            (0, 0, 0x4F2_B4E0),
        ]
        .into_iter()
        .map(|(whole, local, size)| {
            let mut kind = Memory::new(0x300);
            let or_odd = |rva| match rva {
                0 => odd_box as *const () as usize,
                rva => base() + rva,
            };
            kind.put(0x238, or_odd(whole));
            kind.put(0x230, or_odd(local));
            kind.put(0x210, base() + size);
            kind.put(0x218, ball as *const () as usize);
            own.push(kind);
            own.last().unwrap().at()
        })
        .collect();
        let models: Vec<usize> = (0..40)
            .map(|_| {
                let mut model = Memory::new(0x100);
                let low = [
                    random.between(-3.0, 0.0),
                    random.between(-3.0, 0.0),
                    -1.0,
                    0.0,
                ];
                model.put(0x2C, random.between(0.0, 40.0));
                model.put(0x30, low);
                model.put(0x40, low.map(|v| random.between(0.0, 6.0) - v));
                model.put(0x84, [0u8, 8, 0x40, 0x48, 0, 8][random.below(6)]);
                own.push(model);
                own.last().unwrap().at()
            })
            .collect();
        // Four pools for the sixteen classes.
        let mut marks = Memory::new(16 * 0x200);
        let strides = [STRIDE, STRIDE, STRIDE, STRIDE + 0x40];
        let pools: Vec<_> = strides
            .into_iter()
            .map(|stride| Memory::new(THINGS * stride))
            .collect();
        for class in 0..16 {
            let mut pool = Memory::new(0x40);
            let mut turns = Memory::new(THINGS * 4);
            (0..THINGS).for_each(|n| turns.put(n * 4, random.next() as u32));
            pool.put(0, pools[class % 4].at());
            pool.put(8, strides[class % 4] as u32);
            pool.put(0x28, turns.at());
            put(POOLS + class * 8, pool.at());
            put(MARKS + class * 16, marks.at() + class * 0x200);
            own.extend([pool, turns]);
        }
        marks.put(0, 0u64);
        // Parts of things, some of which are not there.
        let mut parts = Memory::new(32 * 0x40);
        let mut places = Memory::new(0x4000);
        (0..0x2000).for_each(|n| {
            let n_part = [random.below(32) as u16, 0xFFFF][usize::from(random.below(5) == 0)];
            places.put(n * 2, n_part);
        });
        (0..32).for_each(|n| {
            let low = [
                random.between(-3.0, 0.0),
                random.between(-3.0, 0.0),
                -1.0,
                0.0,
            ];
            parts.put(n * 0x40 + 0x20, low);
            parts.put(n * 0x40 + 0x30, low.map(|v| 4.0 - v));
        });
        let mut list = Memory::new(0x40);
        (0..3).for_each(|n| list.put(n * 16, [parts.at(), 0x40]));
        for class in 0..32 {
            let at = PARTS + class * PART_SIZE;
            put(at + 0x14, [3u32, 3, 0][random.below(3)]);
            put(at + 0x20, places.at());
            put(at + 0x30, list.at());
            put(at + 0x4A, [0u8, 1, 2, 0xFF][random.below(4)]);
            put(at + 0x75, [0u8, 1, 2, 0xFF][random.below(4)]);
        }
        own.extend([places, list]);
        let mut world = Self {
            pools,
            marks,
            parts,
            asks: Memory::new(0x18 * 400),
            _own: own,
        };
        put(ASKED, world.asks.at());
        world.things(random, &strides, &kinds, &models);
        world
    }

    fn things(&mut self, random: &mut Random, strides: &[usize], kinds: &[usize], all: &[usize]) {
        for (pool, stride) in strides.iter().enumerate() {
            for n in 0..THINGS {
                let mut to = |at: usize, value: u64, bytes: usize| {
                    for byte in 0..bytes {
                        self.pools[pool].put(n * stride + at + byte, (value >> (byte * 8)) as u8);
                    }
                };
                let any = |random: &mut Random, most: usize| random.below(most) as u64;
                to(0, kinds[random.below(4)] as u64, 8);
                let model = [all[random.below(all.len())], 0][usize::from(random.below(9) == 0)];
                // (Its kind may ask it for its model's size.)
                let model = if model == 0 { all[0] } else { model };
                to(0x20, model as u64, 8);
                to(0x28, u64::from(random.below(3) != 0), 8);
                to(0x30, (random.below(4) * 4 + pool) as u64, 1);
                to(0x35, any(random, 256), 1);
                to(0x36, any(random, 256), 1);
                to(0x90, any(random, 256), 1);
                to(0x94, any(random, 256), 1);
                to(0x95, any(random, 256), 1);
                to(0x96, any(random, 1 << 16), 2);
                to(0x9C, any(random, 32) << 17 | any(random, 0xA00), 4);
                let room = [0xFFFC_0005u32, 0x0004_0005, 0x0010_0005, 0x0010_0007];
                to(0xA0, u64::from(room[random.below(4)]), 4);
                to(0xB3, any(random, 256), 1);
                to(0xB4, [0x18, 0x19, any(random, 256)][random.below(3)], 1);
                to(0xC6, any(random, 60), 2);
                let mut four = |at: usize, value: [f32; 4]| {
                    for (n, value) in value.into_iter().enumerate() {
                        to(at + n * 4, u64::from(value.to_bits()), 4);
                    }
                };
                for axis in 0..3 {
                    let mut turn = [0.0; 4];
                    turn[..3].fill_with(|| random.between(-1.0, 1.0));
                    four(0x40 + axis * 0x10, turn);
                }
                let mut place = [0.0; 4];
                place[..3].fill_with(|| random.between(-90.0, 90.0));
                four(0xF0, place);
                four(0x100, place.map(|v| v + 3.0));
                four(0x110, place);
                four(0x120, place.map(|v| v + 5.0));
                let sectors = (random.below(3) as u32) << 16 | random.below(3) as u32;
                place[3] = f32::from_bits(sectors);
                four(0x70, place);
            }
        }
    }

    /// Lines for these things, as a block leaves them.
    fn lines(&self, random: &mut Random, count: usize) -> Vec<Line> {
        let wide = |pool: usize| if pool == 3 { STRIDE + 0x40 } else { STRIDE };
        (0..count)
            .map(|_| {
                let class = random.below(16);
                let thing = random.below(THINGS) * wide(class % 4);
                let mut kind = (class as u64) << CLASS | (random.below(8) as u64) << TIER;
                for (bit, one_in) in [(0, 9), (2, 2), (8, 2), (37, 6), (40, 3), (46, 5)] {
                    kind |= u64::from(random.below(one_in) == 0) << bit;
                }
                let views = (0..12).fold(random.next() & 0xFF, |views, bit| {
                    views | u64::from(random.below(4) == 0) << (8 + bit)
                });
                // (One without its thing is of no view that asks where it is.)
                let live = random.below(20) != 0;
                let views = if live {
                    views
                } else {
                    views & !(1 << 10 | 1 << 11)
                };
                Line {
                    object: self.pools[class % 4].at() + thing,
                    distance: random.between(0.0, 300.0),
                    flags: u32::from(live) | (random.next() as u32 & !1),
                    views,
                    kind,
                }
            })
            .collect()
    }

    fn viewer(&self, random: &mut Random) {
        let mut mask = |bit: u32| u64::from(random.below(5) != 0) << bit;
        put(MAIN[0], mask(0));
        put(MAIN[1], mask(1));
        put(DISTANT, mask(2) | mask(3));
        put(CASCADES, mask(4) | mask(5));
        put(LIT[0], mask(6));
        put(LIT[1], mask(7) | mask(0));
        put(LOADERS, mask(1) | mask(5) | mask(8));
        put(LOADER[0], random.below(12) as u8);
        put(LOADER[1], random.below(12) as u8);
        put(REACH, [12.5f32, 3.0][random.below(2)]);
        let camera = random.below(3);
        put(CAMERA_INDEX, camera as i32);
        let mut place = [1.0f32; 4];
        place[..3].fill_with(|| random.between(-60.0, 60.0));
        put(CAMERAS + camera * CAMERA_SIZE + 0xF0, place);
        put(0xA02_CF70, place);
        // (What the title takes where there are no options.)
        put(0x852_7DC8, 0u64);
        put(0x6AD_E5C0 + 0xE4, random.between(0.0, 120.0));
        put(0x6AD_E5C0 + 0x11C, random.between(0.0, 120.0));
        put(0x76D_5428, 0.9f32);
        put(SCRIPT, 0u64);
        put(SOUGHT, random.below(2) as u8);
        put(SOUGHT - 13, [0.0f32, 1.0]);
        put(0x98D_7830, 5.0f32);
        put(WATCHED, 0u8);
        put(VIEWER + 4, [0u32, 1, 2, 4, 6][random.below(5)]);
        put(VIEWER + 8, [5i32, -1][random.below(2)]);
        put(VIEWER + 0xC, [1i32, 4, -1][random.below(3)]);
        put(VIEWER + 0x10, place);
        put(VIEWER + 0x20, [0.6f32, 0.64, 0.48, 0.0]);
        put(VIEWER + 0x30, random.between(0.2, 1.4));
        (0..16).for_each(|n| put(LIMITS + n * 4, [0.0f32, 1.005, 5.5][random.below(3)]));
        // Sometimes there is not room for all that ask.
        put(ASKS.limit, [300u32, 40, 0][random.below(3)]);
        put(MAKES.limit, [300u32, 40, 0][random.below(3)]);
    }

    fn all(&mut self) -> Vec<&mut [u64]> {
        let pools = self.pools.iter_mut();
        pools
            .chain([&mut self.marks, &mut self.parts, &mut self.asks])
            .map(|m| m.0.all_mut())
            .collect()
    }

    /// All that `emit` leaves behind it, over these lines; then the world is as before.
    fn after(&mut self, lines: &[Line], ours: bool) -> Vec<Vec<u64>> {
        let before: Vec<Vec<u64>> = self.all().iter().map(|m| m.to_vec()).collect();
        put(ASKS.used, 0u32);
        put(MAKES.used, 0u32);
        HELD_BACK.lock().unwrap().clear();
        let mut lines = lines.to_vec();
        let (at, count) = (lines.as_mut_ptr(), lines.len() as u32);
        // SAFETY: as the title calls it, in the world above.
        unsafe {
            if ours {
                super::super::emitted(at, count);
            } else {
                theirs::<Emit>(THEIRS)(at, count);
            }
            let used: [u32; 2] = [read(base() + ASKS.used), read(base() + MAKES.used)];
            let mut found = vec![used.map(u64::from).to_vec()];
            // (The rest of these is not written.)
            for n in 0..used[0] as usize {
                let ask: Ask = read(self.asks.at() + n * size_of::<Ask>());
                let ranked = u64::from(ask.rank.to_bits()) << 32 | u64::from(ask.id);
                found.push(vec![ask.object as u64, ranked, u64::from(ask.main & 1)]);
            }
            for n in 0..used[1] as usize {
                let make: Make = read(base() + MADE + n * size_of::<Make>());
                found.push(vec![make.object as u64, u64::from(make.rank.to_bits())]);
            }
            let held = HELD_BACK.lock().unwrap();
            found.extend(held.iter().map(|(c, o)| vec![u64::from(*c), *o as u64]));
            let line = |l: &Line| {
                let near = u64::from(l.flags) << 32 | u64::from(l.distance.to_bits());
                vec![l.object as u64, near, l.views, l.kind]
            };
            found.extend(lines.iter().map(line));
            let last = self.all().len() - 1;
            found.extend(self.all()[..last].iter().map(|m| m.to_vec()));
            self.all()
                .iter_mut()
                .zip(&before)
                .for_each(|(to, from)| to.copy_from_slice(from));
            found
        }
    }
}

/// Puts the title's code back that the tests write over.
struct Code(Vec<(usize, [u8; 14])>);

impl Code {
    fn keep(places: &[usize]) -> Self {
        // SAFETY: the title's code.
        Self(
            places
                .iter()
                .map(|rva| (*rva, unsafe { read(base() + rva) }))
                .collect(),
        )
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        self.0.iter().for_each(|(rva, code)| put(*rva, *code));
    }
}

#[test]
fn lines_leave_what_the_titles_do() {
    let _one = alone();
    let Some(_) = ready() else { return };
    let _code = Code::keep(&[HOLD, REACHED]);
    crate::testing::with_own_block(
        |_| {},
        || {
            let mut random = Random(11);
            let mut world = World::new(&mut random);
            let (mut asked, mut made, mut held) = (0, 0, 0);
            for round in 0..600 {
                world.viewer(&mut random);
                let count = [0, 1, 127, 128, 129, 320, random.below(320)][random.below(7)];
                let lines = world.lines(&mut random, count);
                let (a, b) = (world.after(&lines, false), world.after(&lines, true));
                asked += a[0][0];
                made += a[0][1];
                held += HELD_BACK.lock().unwrap().len();
                assert_eq!(a.len(), b.len(), "{round}");
                for (n, (a, b)) in a.iter().zip(&b).enumerate() {
                    if let Some(at) = (0..a.len()).find(|n| a[*n] != b[*n]) {
                        panic!(
                            "{round}, {n} at {at:#x}: {:#x} {:#x}, {count} lines",
                            a[at], b[at]
                        );
                    }
                }
            }
            println!("{asked} asked for, {made} to make, {held} held");
            assert!(asked > 1000 && made > 1000 && held > 1000);
        },
    );
}

#[test]
#[ignore = "a measurement"]
fn ns_of_what_lines_leave() {
    let _one = alone();
    let Some(_) = ready() else { return };
    let _code = Code::keep(&[HOLD, REACHED]);
    crate::testing::with_own_block(
        |_| {},
        || {
            let mut random = Random(5);
            let world = World::new(&mut random);
            world.viewer(&mut random);
            put(ASKS.limit, 300u32);
            put(MAKES.limit, 300u32);
            let blocks: Vec<_> = (0..200).map(|_| world.lines(&mut random, 90)).collect();
            let mut lines = blocks.clone();
            let mut run = |ours: bool| {
                for (to, from) in lines.iter_mut().zip(&blocks) {
                    to.copy_from_slice(from);
                    put(ASKS.used, 0u32);
                    put(MAKES.used, 0u32);
                    HELD_BACK.lock().unwrap().clear();
                    let (at, count) = (to.as_mut_ptr(), to.len() as u32);
                    // SAFETY: as the title calls it, in the world above.
                    unsafe {
                        if ours {
                            super::super::emitted(at, count);
                        } else {
                            theirs::<Emit>(THEIRS)(at, count);
                        }
                    }
                }
            };
            let run = std::cell::RefCell::new(&mut run);
            ns_of(
                "what 90 lines leave",
                blocks.len(),
                || run.borrow_mut()(false),
                || run.borrow_mut()(true),
            );
        },
    );
}
