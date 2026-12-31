use super::TITLE;
use crate::engine::fast_sim::Call;
use std::arch::x86_64::*;
use std::cell::Cell;

#[target_feature(enable = "avx,fma")]
unsafe fn position(first: &[u32; 15], second: &[u32; 16], basis: &[u32; 12]) -> [u32; 4] {
    unsafe {
        let read = |data: &[u32], i: usize| _mm_loadu_ps(data.as_ptr().add(i).cast());
        let x = read(first, 0);
        let y = read(first, 4);
        let z = read(first, 8);
        let xz = _mm_unpacklo_ps(x, z);
        let y0 = _mm_unpacklo_ps(y, _mm_setzero_ps());
        let row0 = _mm_unpacklo_ps(xz, y0);
        let row1 = _mm_unpackhi_ps(xz, y0);
        let row2 = _mm_unpacklo_ps(_mm_unpackhi_ps(x, z), _mm_unpackhi_ps(y, _mm_setzero_ps()));
        let t = _mm_mul_ps(row0, _mm_set1_ps(f32::from_bits(first[12])));
        let t = _mm_fmadd_ps(_mm_set1_ps(f32::from_bits(first[13])), row1, t);
        let t = _mm_fnmsub_ps(_mm_set1_ps(f32::from_bits(first[14])), row2, t);
        let point = _mm_fmadd_ps(_mm_permute_ps::<0>(t), read(second, 0), read(second, 12));
        let point = _mm_fmadd_ps(read(second, 4), _mm_permute_ps::<0x55>(t), point);
        let point = _mm_fmadd_ps(read(second, 8), _mm_permute_ps::<0xaa>(t), point);
        let point = _mm_mul_ps(read(basis, 8), point);
        let rotation = read(basis, 0);
        let rot_yzx = _mm_permute_ps::<0xc9>(rotation);
        let rot_zxy = _mm_permute_ps::<0xd2>(rotation);
        let cross = |v| {
            _mm_fnmadd_ps(
                rot_zxy,
                _mm_permute_ps::<0xc9>(v),
                _mm_mul_ps(rot_yzx, _mm_permute_ps::<0xd2>(v)),
            )
        };
        let axis = cross(point);
        let axis = _mm_add_ps(axis, axis);
        let origin = _mm_add_ps(point, read(basis, 4));
        let sum = _mm_fmadd_ps(_mm_permute_ps::<0xff>(rotation), axis, origin);
        std::mem::transmute::<__m128, [u32; 4]>(_mm_add_ps(sum, cross(axis)))
    }
}

const TRANSFORM: usize = 0x4da_5ae0;
const SLOTS: usize = 128;
const RETRY: u8 = 4;
const BYPASS: u8 = 16;
type Output = [u32; 12];
type Transform = unsafe extern "win64" fn(*const u8, *mut Output, i32);

#[derive(Clone, Copy)]
struct Cached {
    mode: u32,
    first: [u32; 15],
    second: [u32; 16],
    basis: Output,
    result: Output,
}

thread_local! {
    // Keep 28 KiB out of every thread's static TLS. Only workers reaching the
    // optional transform hook allocate a cache, once on first use.
    static CACHE: Box<[Cell<Cached>]> = vec![Cell::new(Cached {
        mode: u32::MAX, first: [0; 15], second: [0; 16], basis: [0; 12], result: [0; 12],
    }); SLOTS].into_boxed_slice();
    static MISSES: [Cell<u8>; SLOTS] = const { [const { Cell::new(0) }; SLOTS] };
    static DISABLED: Cell<bool> = const { Cell::new(false) };
}

#[inline(always)]
fn mode() -> u32 {
    let mut value = 0u32;
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut value, options(nostack, preserves_flags))
    };
    value
}

unsafe extern "win64" fn transform(context: *const u8, out: *mut Output, index: i32) {
    unsafe {
        let original =
            std::mem::transmute::<usize, Transform>(TITLE.get().unwrap().base + TRANSFORM);
        let slot = ((context.addr() >> 6) ^ index as usize) & (SLOTS - 1);
        let misses = MISSES.with(|state| state[slot].get());
        if misses > RETRY {
            MISSES.with(|state| state[slot].set(misses - 1));
            return original(context, out, index);
        }
        let base = context.cast::<*const u8>().read();
        let count = context.add(0x1d8).cast::<i32>().read();
        let offset = context.add(0x1d4).cast::<u32>().read();
        let links = base.offset(96 * count as isize + 48).cast::<i16>();
        let next = links.add(offset as usize).offset(index as isize).read() as i32;
        if next == -1 || DISABLED.get() {
            return original(context, out, index);
        }
        let split = context.add(0x1d0).cast::<i32>().read();
        let matrix = |id: i32| {
            if id < split {
                let pool = context.add(0x18).cast::<*const u8>().read();
                pool.add(0x30)
                    .cast::<*const u8>()
                    .read()
                    .offset(id as isize * 64)
            } else {
                context
                    .add(0x1a0)
                    .cast::<*const u8>()
                    .read()
                    .offset((id - split) as isize * 64)
            }
        };
        let first = matrix(index).cast::<[u32; 15]>();
        let second = matrix(next).cast::<[u32; 16]>();
        let parent = links.offset(next as isize).read() as isize;
        let basis = base
            .offset(48 * (count as isize + parent + 1))
            .cast::<Output>();
        CACHE.with(|cache| {
            let entry = &cache[slot];
            let old = &*entry.as_ptr();
            if old.first[..12] == (&*first)[..12]
                && old.second[..12] == (&*second)[..12]
                && old.basis[..4] == (&*basis)[..4]
                && old.basis[8..] == (&*basis)[8..]
                && old.mode & 0x1f80 == 0x1f80
                && old.mode == mode()
            {
                MISSES.with(|state| state[slot].set(0));
                let mut result = old.result;
                let moved = old.first[12..] != (&*first)[12..]
                    || old.second[12..] != (&*second)[12..]
                    || old.basis[4..8] != (&*basis)[4..8];
                if moved {
                    let xyz = position(&*first, &*second, &*basis);
                    if xyz.iter().any(|&n| !f32::from_bits(n).is_finite()) {
                        return original(context, out, index);
                    }
                    result[4..8].copy_from_slice(&xyz);
                }
                if cfg!(debug_assertions) {
                    original(context, out, index);
                    if *out != result {
                        DISABLED.set(true);
                        tracing::error!(
                            index,
                            moved,
                            "transform result differed, keeping the title's calculation"
                        );
                        return;
                    }
                } else {
                    out.write(result);
                }
                return;
            }
            MISSES.with(|state| {
                state[slot].set(if misses + 1 >= RETRY {
                    RETRY + BYPASS
                } else {
                    misses + 1
                })
            });
            let inputs = (*first, *second, *basis);
            original(context, out, index);
            entry.set(Cached {
                mode: mode(),
                first: inputs.0,
                second: inputs.1,
                basis: inputs.2,
                result: out.read(),
            });
        });
    }
}

pub(super) fn calls(base: usize, out: &mut Vec<Call>) {
    for at in [
        0x34773, 0x4da582a, 0x4e336e5, 0x4e33a84, 0x4e33ab3, 0x4e33ceb, 0x4e34c41, 0x4ec0bc4,
        0x5026492, 0x50e8983, 0x50e899b, 0x50e8ede,
    ] {
        let [a, b, c, d] = (TRANSFORM as i32 - at as i32 - 5).to_le_bytes();
        out.push(Call {
            name: "simulation_transforms",
            at: base + at,
            expected: [0xe8, a, b, c, d],
            with: transform as *const () as usize,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_rotations_subtract_the_first_translation() {
        if !is_x86_feature_detected!("avx") || !is_x86_feature_detected!("fma") {
            return;
        }
        let mut first = [0u32; 15];
        let mut second = [0u32; 16];
        for i in [0, 5, 10] {
            first[i] = 1f32.to_bits();
            second[i] = 1f32.to_bits();
        }
        first[12..].copy_from_slice(&[1., 2., 3.].map(f32::to_bits));
        second[12..].copy_from_slice(&[8., 7., 6., 1.].map(f32::to_bits));
        let basis = [0., 0., 0., 1., 1., 2., 3., 0., 1., 1., 1., 1.].map(f32::to_bits);
        // SAFETY: CPU features were checked and the arrays contain all operands.
        let result = unsafe { position(&first, &second, &basis) };
        assert_eq!(result.map(f32::from_bits), [8., 7., 6., 1.]);
    }

    /// One bone and the one it hangs on, laid out as the title's function reads them: first the bones it moves itself, then those it only places.
    #[repr(C, align(16))]
    struct Bones {
        context: [u8; 0x1e0],
        pool: [u8; 0x40],
        moved: [[u32; 16]; 2],
        placed: [[u32; 16]; 2],
        /// `COUNT` pairs of twelve words of the title's, the links behind them, and what everything is placed by.
        body: [u8; 96 * COUNT + 48 + 64 + 48 * 16],
    }

    const COUNT: usize = 3;
    const LINKS: u32 = 8;
    const PARENT: i16 = 4;

    impl Bones {
        const LINKS_AT: usize = 96 * COUNT + 48;
        const BASIS_AT: usize = 48 * (COUNT + PARENT as usize + 1);

        /// `split`: how many of the two are in the first list.
        fn new(split: usize) -> Box<Bones> {
            // SAFETY: numbers and bytes only.
            let mut b: Box<Bones> = Box::new(unsafe { std::mem::zeroed() });
            let (body, pool) = (b.body.as_ptr() as usize, b.pool.as_ptr() as usize);
            let (moved, placed) = (b.moved.as_ptr() as usize, b.placed.as_ptr() as usize);
            b.pool[0x30..0x38].copy_from_slice(&moved.to_le_bytes());
            for (at, bytes) in [(0, body), (0x18, pool), (0x1a0, placed)] {
                b.context[at..at + 8].copy_from_slice(&bytes.to_le_bytes());
            }
            for (at, n) in [(0x1d0, split as u32), (0x1d4, LINKS), (0x1d8, COUNT as u32)] {
                b.context[at..at + 4].copy_from_slice(&n.to_le_bytes());
            }
            // Bone 0 hangs on bone 1, and that one's place goes by the fourth basis.
            let mut link = |n: usize, to: i16| b.body[Self::LINKS_AT + 2 * n..][..2].copy_from_slice(&to.to_le_bytes());
            link(LINKS as usize, 1);
            link(1, PARENT);
            b
        }

        fn matrix(&mut self, split: usize, id: usize) -> &mut [u32; 16] {
            if id < split { &mut self.moved[id] } else { &mut self.placed[id - split] }
        }

        fn basis(&mut self, at: usize, to: f32) {
            self.body[Self::BASIS_AT + 4 * at..][..4].copy_from_slice(&to.to_le_bytes());
        }
    }

    /// Numbers that look random and are the same in every run.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn upto(&mut self, most: f32) -> f32 {
            most * ((self.next() >> 40) as f32 / (1u64 << 23) as f32 - 1.0)
        }

        /// Where something may be: near, far, exactly nowhere, next to nothing.
        fn place(&mut self) -> f32 {
            match self.next() % 16 {
                0 => 0.0,
                1 => -0.0,
                2 => self.upto(1e-39),
                3 => self.upto(1e18),
                4..8 => self.upto(16_000.0),
                _ => self.upto(4.0),
            }
        }
    }

    fn set_mode(value: u32) {
        // SAFETY: the masks of all exceptions stay set in what the test gives.
        unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &value, options(nostack, preserves_flags)) };
    }

    #[test]
    #[ignore = "needs the game's executable (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn every_bit_is_the_titles() {
        if !is_x86_feature_detected!("avx") || !is_x86_feature_detected!("fma") {
            return;
        }
        let base = crate::engine::mapped::mapped();
        // SAFETY: the copy's function, which calls nothing; its layout is `Bones`.
        let title: Transform = unsafe { std::mem::transmute(base + TRANSFORM) };
        #[repr(C, align(16))]
        struct Out(Output);
        let before = mode();
        let (mut compared, mut endless) = (0u32, 0u32);
        // (As a program starts, and with next to nothing taken for nothing, going in and coming out.)
        for flags in [0x1f80, 0x9fc0] {
            for seed in 0..3_000 {
                let mut any = Random(seed);
                let split = any.next() as usize % 3;
                let mut bones = Bones::new(split);
                for id in 0..2 {
                    let size = [1.0, 1.0, 0.01, 30.0][any.next() as usize % 4];
                    for at in 0..12 {
                        bones.matrix(split, id)[at] = if at % 4 == 3 { 0 } else { any.upto(size).to_bits() };
                    }
                    bones.matrix(split, id)[15] = 1f32.to_bits();
                }
                for at in (0..4).chain(8..12) {
                    let to = any.upto(1.0);
                    bones.basis(at, to);
                }
                set_mode(flags);
                let mut first = Out([0; 12]);
                for round in 0..20 {
                    for at in 12..15 {
                        bones.matrix(split, 0)[at] = any.place().to_bits();
                        bones.matrix(split, 1)[at] = any.place().to_bits();
                    }
                    for at in 4..8 {
                        let to = any.place();
                        bones.basis(at, to);
                    }
                    let mut theirs = Out([0; 12]);
                    // SAFETY: as above; `position` reads the same three.
                    let ours = unsafe {
                        title(bones.context.as_ptr(), &mut theirs.0, 0);
                        let one = bones.matrix(split, 0).as_ptr().cast::<[u32; 15]>().read();
                        let other = *bones.matrix(split, 1);
                        let basis = bones.body.as_ptr().add(Bones::BASIS_AT).cast::<Output>().read_unaligned();
                        position(&one, &other, &basis)
                    };
                    if round == 0 {
                        first.0 = theirs.0;
                    }
                    // What is kept from the first time: neither the turn nor the size goes by a place.
                    assert_eq!((&theirs.0[..4], &theirs.0[8..]), (&first.0[..4], &first.0[8..]), "seed {seed}, round {round}");
                    if ours.iter().all(|&n| f32::from_bits(n).is_finite()) {
                        assert_eq!(ours, theirs.0[4..8], "seed {seed}, round {round}");
                        compared += 1;
                    } else {
                        endless += 1;
                    }
                }
                set_mode(before);
            }
        }
        println!("{compared} places are the title's to the bit, {endless} are left to it");
        assert!(compared > 100_000);
    }
}
