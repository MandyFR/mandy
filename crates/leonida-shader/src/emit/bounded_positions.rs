//! The corners a mesh program gives out, held within what a card can clip and divide: on an RTX 50, where
//! `LEONIDA_RTX50_SHELLS` says so (`leonida-gpu` `shells.rs`).
//!
//! Direct3D takes a corner anywhere. But that clipping, the division by w and the viewport make no endless number and none
//! that is no number is sure only while x, y, z and w are within 3.402823466e34 of 0 (Microsoft's Direct3D 11.3 functional
//! specification, 15.16.1. It calls that a sixteenth of the largest number, which would be 2.1e37: the smaller one is taken).
//!
//! Measured on Windows' software card (`d3d10warp.dll` 10.0.26100.10248), with made-up bones: one triangle with finite
//! corners far beyond that, near 1e38, loses the device each time (not every one beyond it does). Corners that are endless or
//! no numbers do not, and neither do those within the bound. Both of [`PROGRAMS`] give out such corners when their bones are
//! old memory.
//!
//! A corner beyond it, endless or no number goes to one sound place far behind the plane z = 0. Its triangle is cut at that
//! plane, so close to its other corners that nothing lies between, and nothing of it is drawn. (With the place at z = -1 a part
//! of it was, measured; and by the same text, 15.16.1, a triangle with a corner that is no number was not drawn before.) Only
//! where another corner is wild itself, though within the bound, a part may be.
//!
//! That this is what an RTX 50 stops at is NOT shown: nobody has seen the bones at such a moment, a software card is not that
//! card, and reports of lost RTX 50 cards point at the first of the two alone.
//!
//! What calls this file is left out of the key's sources (`option-only`, `super::amd::key_sources`): with the switch on, the
//! programs of [`PROGRAMS`] have a key of their own ([`keyed`]) and are translated again, no other is.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::bitcode::{Bin, Module, V, pred};

/// The programs, by their hash.
const PROGRAMS: &[u64] = &[
    // The mesh program of a skinned model with holes cut into it, as in `halved_products::PROGRAMS`.
    0x6ce7_85f9_a3e6_5af2,
    // Its near twin for the same models, without the layers and the division: the same bones, read the same way. It is here
    // for that, not for a loss of its own.
    0x6004_555f_2283_c316,
];

/// The bits of the largest number a corner may have, without its sign: the last one within 3.402823466e34.
const MOST: u32 = 0x78D1_B716;

/// Where a corner goes that has a larger one, the bits of 0, 0, -1e18 and 1. All four are changed, for a corner half its own
/// would be somewhere in the picture. (Not 0 four times: a w of 0 has the card divide by nought. And no farther than this: the
/// square of it is a number still.)
const OUTSIDE: [u32; 4] = [0, 0, 0xDD5E_0B6B, 0x3F80_0000];

static ON: AtomicBool = AtomicBool::new(false);

/// Tells the translation whether the corners of [`PROGRAMS`] are held within bounds on this host: before anything is
/// translated, and before the translation cache's key is made.
pub fn set_bounded_positions(on: bool) {
    ON.store(on, Relaxed);
}

/// Whether they are ([`set_bounded_positions`]).
pub fn bounded_positions() -> bool {
    ON.load(Relaxed)
}

fn listed(hash: u64, on: bool) -> bool {
    on && PROGRAMS.contains(&hash)
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: every program.
    pub(super) static TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the program `hash` has its corners held so.
fn holds(hash: u64) -> bool {
    #[cfg(test)]
    if TEST.get() {
        return true;
    }
    listed(hash, bounded_positions())
}

/// Whether the program emitted now has.
pub(super) fn of_this_program() -> bool {
    holds(super::by_hash::current_hash())
}

/// The bits of a corner's x, y, z and w as they are where none is larger than [`MOST`], and [`OUTSIDE`] where one is.
///
/// Without its sign a float's bits are in the order of its size, with the endless one above every finite one and what is no
/// number above that: one compare of whole numbers finds all three. (Of floats it would not do: a card's compiler may take
/// it for granted that there is no endless number, and leave the question out.)
pub(super) fn within(m: &mut Module, block: usize, corner: [V; 4]) -> [V; 4] {
    let (unsigned, most) = (m.i32(0x7FFF_FFFF), m.i32(MOST));
    let [x, y, z, w] = corner.map(|v| {
        let size = m.bin(block, Bin::And, v, unsigned);
        m.cmp(block, pred::IUGT, size, most)
    });
    let beyond = [y, z, w].into_iter().fold(x, |any, one| m.bin(block, Bin::Or, any, one));
    std::array::from_fn(|k| {
        let outside = m.i32(OUTSIDE[k]);
        m.select(block, beyond, outside, corner[k])
    })
}

/// `digest` (`super::by_hash::rules_for`) of the program `hash`, made another where its corners are held so: every other key
/// stays as it was.
pub(super) fn keyed(digest: [u8; 32], hash: u64) -> [u8; 32] {
    keyed_as(digest, holds(hash))
}

fn keyed_as(digest: [u8; 32], bounded: bool) -> [u8; 32] {
    if !bounded {
        return digest;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"bounded positions");
    h.update(include_str!("bounded_positions.rs").as_bytes());
    h.update(&digest);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::super::HostShader;
    use super::super::bitcode::Term;
    use super::super::hpairs_tests::{console_ms_at, console_ps, console_vs, exp, lowered_as_is, shader};
    use super::super::lower::int_image_load_tests::dxil_records;
    use super::super::shader::Shader;
    use super::*;

    /// What [`within`] makes, done here one by one for the corner `corner`: read from the program as it is written.
    fn given(corner: [u32; 4]) -> [u32; 4] {
        let mut s = Shader::new(false);
        let c = s.entry;
        let corner = corner.map(|bits| s.m.i32(bits));
        let made = within(&mut s.m, c, corner);
        s.m.terminate(c, Term::Ret);
        let (mut values, mut constants) = (Vec::<u32>::new(), 0);
        dxil_records(&s.m.write(), |part, code, ops| {
            let read = |i: usize| values[values.len() - ops[i] as usize];
            let value = match (part, code) {
                (Some(11), 4) if ops[0] & 1 == 0 => (ops[0] >> 1) as u32,
                (Some(11), 4) => ((ops[0] >> 1) as u32).wrapping_neg(),
                (Some(12), 1) => {
                    constants = values.len();
                    return;
                }
                (Some(12), 2) if ops[2] == Bin::And as u64 => read(0) & read(1),
                (Some(12), 2) if ops[2] == Bin::Or as u64 => read(0) | read(1),
                (Some(12), 28) if ops[2] == u64::from(pred::IUGT) => u32::from(read(0) > read(1)),
                (Some(12), 29) => read(usize::from(read(2) == 0)),
                (Some(12), 10) => return,
                (Some(12), _) => panic!("an instruction nobody asked for, {code}: {ops:?}"),
                _ => return,
            };
            values.push(value);
        });
        made.map(|v| match v {
            V::Inst(i) => values[constants + i as usize],
            _ => panic!("made of no instruction"),
        })
    }

    /// The bound as Microsoft's text has it.
    const NAMED: f64 = 3.402_823_466e34;

    /// A corner keeps its bits while none of its numbers is beyond the bound, and goes outside whole with any one that is.
    #[test]
    fn a_corner_keeps_its_bits_or_goes_outside_whole() {
        assert!(f64::from(f32::from_bits(MOST)) <= NAMED && f64::from(f32::from_bits(MOST + 1)) > NAMED);
        assert_eq!(OUTSIDE.map(f32::from_bits), [0.0, 0.0, -1.0e18, 1.0]);
        let sound = [1.5f32, -0.25, 0.125, 7.0].map(f32::to_bits);
        let mut numbers: Vec<u32> = [0, 1, 0x007F_FFFF, 0x0080_0000, 1.0f32.to_bits(), MOST - 1, MOST, MOST + 1, f32::MAX.to_bits()].into();
        numbers.extend([0x7F80_0000, 0x7F80_0001, 0x7FC0_0000, 0x7FFF_FFFF]);
        numbers.extend(numbers.clone().iter().map(|bits| bits | 0x8000_0000));
        // (and any others)
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        numbers.extend((0..400).map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u32
        }));
        let (mut kept, mut out) = (0, 0);
        for (n, &number) in numbers.iter().enumerate() {
            let mut corner = sound;
            corner[n % 4] = number;
            for turn in 0..4 {
                corner.rotate_right(usize::from(turn > 0));
                // (By the numbers themselves, not by their bits: what is no number is within nothing.)
                let inside = corner.iter().all(|&bits| f64::from(f32::from_bits(bits)).abs() <= NAMED);
                assert_eq!(given(corner), if inside { corner } else { OUTSIDE }, "{corner:x?}");
                *if inside { &mut kept } else { &mut out } += 1;
            }
        }
        assert!(kept > 1000 && out > 100, "{kept} kept, {out} not");
    }

    /// `make` with every program's corners held within the bound, or none's.
    fn with<T>(bounded: bool, make: impl FnOnce() -> T) -> T {
        TEST.set(bounded);
        let made = make();
        TEST.set(false);
        made
    }

    /// One triangle with three finite corners, two of them beyond the bound. The numbers came out of a search with made-up
    /// bones, a made-up model and a made-up camera.
    const TRIANGLE: [[u32; 4]; 3] = [
        [0xFEB5_40E2, 0x62BE_A84E, 0x78C0_DA00, 0x7F6B_6A1E],
        [0, 0, 0xBF80_0000, 0x3F80_0000],
        [0x6965_83FB, 0x7DFD_F451, 0xF721_0FA2, 0xFDC4_9B96],
    ];

    /// A mesh program with the corners `corners`, and the pixel program that goes with it.
    fn pair(corners: [[u32; 4]; 3], bounded: bool) -> [HostShader; 2] {
        with(bounded, || {
            let ((ms, ms_out), (ps, ps_in, ps_out)) = (console_ms_at(corners), console_ps());
            [shader(&ms, Vec::new(), ms_out), shader(&ps, ps_in, ps_out)]
        })
    }

    #[test]
    fn a_mesh_programs_corners_are_held_and_no_other_programs() {
        let made = |bounded| {
            let [mesh, pixel] = pair(TRIANGLE, bounded);
            let (vs, vs_out) = console_vs();
            [mesh, with(bounded, || shader(&vs, Vec::new(), vs_out)), pixel].map(|made| made.dxil)
        };
        let ([mesh, vertex, pixel], [held, same_vertex, same_pixel]) = (made(false), made(true));
        assert!(mesh != held, "the mesh program's");
        assert!(vertex == same_vertex && pixel == same_pixel, "a vertex program's or a pixel program's");
        assert!(made(false)[0] == mesh, "and as it was without");
    }

    /// A corner in parts cannot be held whole. Such a program is refused, and not let through as if it were held.
    #[test]
    fn a_corner_given_out_in_parts_is_refused() {
        let (mut mesh, outputs) = console_ms_at(TRIANGLE);
        let export = exp(12, 0xF, true, false, [1, 2, 3, 4])[0].to_le_bytes();
        let at = mesh.code.chunks_exact(4).position(|word| word == export).expect("its corner's export");
        mesh.code[4 * at] ^= 0x8; // (x, y and z alone)
        let made = |bounded| with(bounded, || lowered_as_is(&mesh, Vec::new(), outputs.clone()).map(|_| ()));
        assert_eq!(made(false), Ok(()));
        assert!(made(true).is_err_and(|why| why.contains("in parts")));
    }

    #[test]
    fn two_programs_have_their_corners_held_and_a_key_that_says_so() {
        assert_eq!(PROGRAMS, [0x6ce7_85f9_a3e6_5af2, 0x6004_555f_2283_c316]);
        for &hash in PROGRAMS {
            assert_eq!([(hash, true), (hash, false), (hash ^ 1, true)].map(|(hash, on)| listed(hash, on)), [true, false, false]);
        }
        assert_eq!(keyed_as([7; 32], false), [7; 32]);
        assert_ne!(keyed_as([7; 32], true), [7; 32]);
    }

    /// The key a player's translation is kept under is another with the corners held: what was kept before is not taken, nor is
    /// the one of halved products alone.
    #[test]
    fn a_kept_translation_is_not_taken_for_the_one_with_its_corners_held() {
        // (A header alone: it parses and translates to nothing.)
        let mut made = b"DXBC".to_vec();
        made.extend([0x5A; 16]);
        [1u32, 32, 0].iter().for_each(|word| made.extend(word.to_le_bytes()));
        assert!(crate::dxbc::Container::parse(&made).is_ok());
        let halved = &super::super::halved_products::TEST;
        let key = |bounded, products| {
            halved.set(products);
            let key = with(bounded, || super::super::rules_for(&made));
            halved.set(false);
            key
        };
        let keys = [key(false, false), key(false, true), key(true, false), key(true, true)];
        assert_eq!(keys[0], key(false, false));
        for (n, one) in keys.iter().enumerate() {
            assert!(!keys[..n].contains(one), "{n}");
        }
    }

    #[cfg(windows)]
    const SIDE: u32 = 256;

    /// What Windows' software card draws with them. None where it has no mesh programs, said with a line.
    #[cfg(windows)]
    fn drawn(corners: [[u32; 4]; 3], bounded: bool) -> Option<Result<Vec<[u32; 4]>, String>> {
        use super::super::{host::GPU_TEST_LOCK, hpairs_tests::gpu};
        let [mesh, pixel] = pair(corners, bounded);
        let _one = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        match gpu::device(true, true) {
            Ok(host) => Some(gpu::draw(&host, &mesh, &pixel, true, SIDE)),
            Err(e) => {
                eprintln!("Windows' software card draws no mesh programs here ({e}); skipped");
                None
            }
        }
    }

    /// [`TRIANGLE`] as it is loses Windows' software card (`d3d10warp.dll` 10.0.26100.10248, ten times of ten); with its
    /// corners held it runs to its end and draws nothing. (A later one may take it as it is: then this says nothing more.)
    #[cfg(windows)]
    #[test]
    fn a_triangle_that_loses_windows_software_card_runs_to_its_end() {
        assert!(TRIANGLE.iter().flatten().all(|&bits| f32::from_bits(bits).is_finite()));
        let Some(picture) = drawn(TRIANGLE, true) else { return };
        let picture = picture.expect("the software card came through with it");
        assert!(picture.iter().all(|pixel| *pixel == [0; 4]), "and nothing of it is in the picture");
    }

    /// Nothing is drawn of a triangle with two sound corners in the picture and a third that is beyond the bound, endless or no
    /// number: no part of it either. Of one that is no number nothing was drawn before.
    #[cfg(windows)]
    #[test]
    fn nothing_is_drawn_of_a_triangle_with_one_such_corner() {
        let with_third = |third: [f32; 4]| [[-0.8, -0.8, 0.25, 1.0], [0.8, -0.8, 0.25, 1.0], third].map(|corner| corner.map(f32::to_bits));
        let points = |third, bounded| {
            let picture = drawn(with_third(third), bounded)?.expect("the software card came through with it");
            Some(picture.iter().filter(|pixel| **pixel != [0; 4]).count())
        };
        let Some(sound) = points([0.0, 0.8, 0.25, 1.0], true) else { return };
        assert!(sound > 10_000, "{sound}: a sound third corner");
        for third in [[0.0, 2.0e35, 0.25, 1.0], [0.0, 0.8, 0.25, f32::MAX], [f32::INFINITY, 0.8, 0.25, 1.0], [0.0, 0.8, f32::NAN, 1.0]] {
            assert_eq!(points(third, true), Some(0), "{third:?}");
        }
        assert_eq!(points([0.0, 0.8, f32::NAN, 1.0], false), Some(0), "as it was");
    }

    /// Sound corners make the same picture to the bit: a plain triangle, one in depth, and one with the smallest numbers and
    /// large ones within the bound.
    #[cfg(windows)]
    #[test]
    fn sound_corners_make_the_same_picture() {
        let triangles = [
            [[-1.0, -1.0, 0.0, 1.0], [3.0, -1.0, 0.0, 1.0], [-1.0, 3.0, 0.0, 1.0]],
            [[-0.9, -0.7, 0.25, 1.0], [4.5, -3.5, 2.0, 5.0], [-0.3, 7.0, 0.5, 9.0]],
            [[-0.0, 1.0e-40, 0.0, 1.0], [2.0e30, 1.0e30, 1.0e29, 4.0e30], [-1.0e20, 3.0e20, 1.0e-38, 5.0e20]],
        ];
        for corners in triangles.map(|triangle| triangle.map(|corner| corner.map(f32::to_bits))) {
            let Some(as_it_is) = drawn(corners, false) else { return };
            let (as_it_is, held) = (as_it_is.expect("drawn"), drawn(corners, true).expect("the same card").expect("drawn"));
            assert!(as_it_is.iter().any(|pixel| *pixel != [0; 4]), "{corners:x?}: something is in the picture");
            assert!(as_it_is == held, "{corners:x?}");
        }
    }
}
