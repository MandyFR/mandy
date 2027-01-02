//! The maps of the simulated water are made and read by the side of their own texels: the rules of `by_hash/moved.rs` for the three programs that had the
//! side of the simulation's cells instead.
//!
//! Here, not in `src/`: `emit/by_hash.rs` is among `leonida_native_shader::sources`, and a test added to it would change the key of every kept
//! translation.

use leonida_native_shader::emit::{code_key, translate, validator::Validator};
use leonida_native_shader::gfx10::{self, Fields, Operand};
use leonida_native_shader::{Container, FourCC, native_programs};

/// `by_hash::Moved` and `by_hash::Part`, for the table's text.
struct Moved {
    len: usize,
    fnv: u64,
    from: usize,
    to: usize,
    parts: &'static [Part],
}
enum Part {
    Own(usize, usize),
    New(&'static [u32]),
}
use Part::{New, Own};
const MOVED: &[Moved] = include!("../src/emit/by_hash/moved.rs");

/// A program by its container, and what the table knows it by.
struct Program {
    key: (u64, usize, u64),
    /// The title's words that have to do with a side, by where they stand.
    title: &'static [(usize, &'static [u32])],
    /// Up to the first place the words are as many places nearer as the program's beginning is shorter by, and from the second on where they were.
    moved: [usize; 2],
}

/// What looks up the height of the water at a place.
const ASKS: Program = Program {
    key: (0x92b4_790e_b4c2_9f6d, 1344, 0xb06d_1baa_0343_e836),
    title: &[
        (0x10, &[0xBF85_0114]), // s_cbranch_scc1: past everything
        (0x29, &[
            0x7E00_5422, // v_rcp_f32 v0, s34
            0x7E04_0C20, // v_cvt_f32_u32 v2, s32: the cells
            0x7E0C_0C21,
            0x7E02_5423, // v_rcp_f32 v1, s35
            0x0E0A_0422, // v_mul_legacy_f32 v5, s34, v2: how wide the square is
            0x0E2E_0C23,
            0x0E06_0000, // v_mul_legacy_f32 v3, s0, v0: the corner, by whole cells
            0x0E08_0201,
            0x7E06_4903,
            0x7E10_4904,
            0x7E08_0280,
            0x0E0E_0622, // v_mul_legacy_f32 v7, s34, v3: and where that is
            0x0E10_1023,
        ]),
        (0x86, &[0x0626_2C23]), // v_add_f32 v19, s35, v22: one further
        (0xA9, &[0x0622_2C23]),
    ],
    moved: [0x29, 0x36],
};
/// What makes the maps, and the one that keeps the divergence as well. Each asks behind it whether a cell has half a metre or more.
const MAKE: [Program; 2] = [
    Program {
        key: (0xd98e_c8f2_1a94_3f44, 1920, 0x0bcb_69d0_dda1_8705),
        title: &[(0x126, &[0x7E14_5402, 0x0810_1308, 0x080C_0F06, 0x360E_0AFF, 0x7FFF_FFFF, 0x7E12_5403, 0xD406_0002, 0x0001_E002])],
        moved: [0x126, 0x12C],
    },
    Program {
        key: (0xee15_3b91_8d4e_f2c9, 1920, 0x7b3e_56e4_bb54_93c9),
        title: &[(0x129, &[0x7E14_5402, 0x0810_1308, 0x080E_0F06, 0x7E12_5403, 0xD406_0002, 0x0001_E002])],
        moved: [0x129, 0x12D],
    },
];

/// The square near the player by the water's setting from low to ultra, and the coarse one around it: the cells on a side, the side of one in metres, and
/// the texels the maps have.
const SQUARES: [(u32, f32, f32); 5] = [(128, 0.5, 512.0), (256, 0.25, 512.0), (512, 0.125, 512.0), (1024, 0.0625, 512.0), (256, 1.0, 256.0)];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Where its jumps stand, and where they go.
fn jumps(words: &[u32]) -> Vec<(i64, i64)> {
    let code = gfx10::decode(&bytes(words)).unwrap();
    code.iter()
        .filter(|i| i.name().is_some_and(|n| n.contains("branch")))
        .map(|i| {
            let Fields::Sopp { imm } = i.fields(true) else { panic!("{}", i.text(true)) };
            (i.offset as i64, i.offset as i64 + 4 + 4 * i64::from(imm as i16))
        })
        .collect()
}

impl Program {
    fn rule(&self) -> &'static Moved {
        MOVED.iter().find(|m| (m.len, m.fnv) == (self.key.1, self.key.2)).expect("a rule")
    }

    /// A program made up for the test, nothing but these words of the title's, as it is and with the rule carried out.
    fn made_up(&self) -> [Vec<u32>; 2] {
        let mut title = vec![0xBF80_0000; self.key.1 / 4];
        for &(at, words) in self.title {
            title[at..][..words.len()].copy_from_slice(words);
        }
        *title.last_mut().unwrap() = 0xBF81_0000;
        let rule = self.rule();
        let mut ours = Vec::new();
        for part in rule.parts {
            match *part {
                Own(from, to) => ours.extend(&title[from..to]),
                New(words) => ours.extend(words),
            }
        }
        assert_eq!((rule.from, ours.len()), (0, rule.to / 4));
        ours.extend(&title[rule.to / 4..]);
        [title, ours]
    }

    /// Every jump goes where the title's goes.
    fn jumps_alike(&self, title: &[u32], ours: &[u32]) {
        // (The beginning is shorter by what the first of the title's own words stands nearer.)
        let (mut new, mut nearer) = (0, None);
        for part in self.rule().parts {
            match *part {
                New(words) => new += words.len(),
                Own(from, _) => nearer = nearer.or(Some(from - new)),
            }
            if nearer.is_some() {
                break;
            }
        }
        let nearer = nearer.unwrap();
        let [near, far] = self.moved.map(|at| 4 * at as i64);
        let place = |at: i64| if at < near { at - 4 * nearer as i64 } else { at };
        let was = jumps(title);
        assert!(was.iter().all(|j| !(near..far).contains(&j.0) && !(near..far).contains(&j.1)), "{was:x?}");
        assert_eq!(was.iter().map(|j| (place(j.0), place(j.1))).collect::<Vec<_>>(), jumps(ours));
    }

    /// The registers behind the words. `s`: what the title has loaded in front of them.
    fn run(&self, words: &[u32], loaded: &[(usize, u32)]) -> ([u32; 128], [f32; 32]) {
        let (mut s, mut v, mut scc) = ([0u32; 128], [0f32; 32], false);
        loaded.iter().for_each(|&(r, x)| s[r] = x);
        for i in gfx10::decode(&bytes(words)).unwrap() {
            let bits = |o: &Operand, s: &[u32; 128], v: &[f32; 32]| match *o {
                Operand::Vector { reg, .. } => v[usize::from(reg)].to_bits(),
                Operand::Scalar { code, .. } => s[usize::from(code)],
                Operand::Const(128) => 0,
                Operand::Const(240) => 0.5f32.to_bits(),
                Operand::Const(242) => 1f32.to_bits(),
                Operand::Literal(x) => x,
                _ => panic!("{}", i.text(true)),
            };
            match (i.name().unwrap(), i.fields(true)) {
                // (The jump past everything is for where nobody asks.)
                ("s_nop" | "s_endpgm" | "s_cbranch_scc1", _) => {}
                ("s_cmp_lt_u32", Fields::Sop { src, .. }) => scc = bits(&src[0], &s, &v) < bits(&src[1], &s, &v),
                ("s_cselect_b32", Fields::Sop { dst: Some(Operand::Scalar { code, .. }), src, .. }) => {
                    s[usize::from(code)] = bits(&src[usize::from(!scc)], &s, &v);
                }
                (name, Fields::Valu(f)) => {
                    let of = |n: usize| f32::from_bits(bits(&f.src[n], &s, &v));
                    if let Some(Operand::Scalar { code, .. }) = f.dst {
                        assert_eq!(name, "v_cmp_ge_f32");
                        s[usize::from(code)] = u32::from(of(0) >= of(1));
                        continue;
                    }
                    let Some(Operand::Vector { reg, .. }) = f.dst else { panic!("{}", i.text(true)) };
                    v[usize::from(reg)] = match name {
                        "v_rcp_f32" => 1.0 / of(0),
                        "v_floor_f32" => of(0).floor(),
                        "v_mov_b32" => of(0),
                        "v_cvt_f32_u32" => bits(&f.src[0], &s, &v) as f32,
                        "v_mul_legacy_f32" => of(0) * of(1),
                        "v_add_f32" => of(0) + of(1),
                        "v_sub_f32" => of(0) - of(1),
                        "v_and_b32" => f32::from_bits(bits(&f.src[0], &s, &v) & bits(&f.src[1], &s, &v)),
                        _ => panic!("{}", i.text(true)),
                    };
                }
                _ => panic!("{}", i.text(true)),
            }
        }
        (s, v)
    }
}

/// A place in the square is looked up at the texel it is on. The square's corner stays by whole cells, as the title moves it.
#[test]
fn the_height_is_read_where_the_place_is() {
    let [title, ours] = ASKS.made_up();
    ASKS.jumps_alike(&title, &ours);
    for (cells, side, texels) in SQUARES {
        for corner in [[1234.3f32, -871.61], [-0.01, 0.07], [64.5, -3000.9375]] {
            let loaded = [(32, cells), (33, cells), (34, side.to_bits()), (35, side.to_bits()), (0, corner[0].to_bits()), (1, corner[1].to_bits())];
            let [was, is] = [&title, &ours].map(|words| ASKS.run(words, &loaded).1);
            let (wide, texel) = (cells as f32 * side, cells as f32 * side / texels);
            assert_eq!([is[0], is[1]], [1.0 / texel; 2], "{cells}: texels to a metre");
            assert_eq!([is[2], is[5], is[23], is[4]], [texels, wide, wide, 0.0], "{cells}");
            assert_eq!([is[7], is[8]], corner.map(|c| (c / side).floor() * side), "{cells}: the corner");
            assert_eq!(is[3], is[7] / texel, "{cells}: the corner in texels");
            assert_eq!([is[19], is[17]], [texel; 2], "{cells}: one texel further");
            assert_eq!((was[7], was[8]), (is[7], is[8]), "{cells}");
            if cells as f32 == texels {
                assert_eq!(is.map(f32::to_bits), was.map(f32::to_bits), "{cells}: the title's");
            } else {
                assert!(was[0] != is[0] && was[2] != is[2] && was[19] != is[19], "{cells}: the title's");
            }
        }
    }
}

/// The difference between two texels goes by what lies between them, each axis by its own, and the question about a cell stays one about a cell.
#[test]
fn the_flow_is_taken_over_the_side_of_a_texel() {
    for program in &MAKE {
        let [title, ours] = program.made_up();
        program.jumps_alike(&title, &ours);
        // (Two sides that differ, which the title never has, tell the axes apart: of the coarse kind, where the side stays what it is.)
        let other = (128, 2.0, 128.0);
        for (x, y) in SQUARES.map(|x| (x, x)).into_iter().chain([(SQUARES[4], other), (other, SQUARES[4]), (SQUARES[0], SQUARES[3])]) {
            let loaded = [(2, x.1.to_bits()), (3, y.1.to_bits())];
            let [(asked, was), (asks, is)] = [&title, &ours].map(|words| program.run(words, &loaded));
            for (axis, (cells, side, texels)) in [(10, x), (9, y)] {
                assert_eq!(is[axis], texels / (cells as f32 * side), "{cells}");
                // (A quarter of the speed at low, half at medium, twice at ultra.)
                assert_eq!(was[axis] / is[axis], cells as f32 / texels, "{cells}: the title's");
            }
            assert_eq!([asks[2], asked[2]], [u32::from(x.1 >= 0.5); 2], "{}", x.0);
        }
    }
}

/// The programs themselves, out of a folder of the user's own (`LEONIDA_NATIVE_TEST_CONTAINERS`), which never enters the repository.
#[test]
#[ignore = "wants the game's programs"]
fn the_programs_have_what_the_rules_replace() {
    let Some(dir) = std::env::var_os("LEONIDA_NATIVE_TEST_CONTAINERS") else {
        eprintln!("SKIP: LEONIDA_NATIVE_TEST_CONTAINERS is not set");
        return;
    };
    let mut validator = Validator::load(Validator::default_path().as_deref()).expect("the validator");
    for program in [&ASKS].into_iter().chain(&MAKE) {
        let hash = program.key.0;
        let container = std::fs::read(std::path::Path::new(&dir).join(format!("{hash:016x}.dxbc"))).expect("the program");
        assert_eq!(blake3::hash(&container).as_bytes()[..8], hash.to_be_bytes());
        let part = Container::parse(&container).unwrap().part(FourCC::DXIL).unwrap().data.to_vec();
        let natives = native_programs(&part).unwrap();
        let native = natives.iter().find(|n| (n.code.len(), code_key(&n.code)) == (program.key.1, program.key.2)).expect("its code");
        let words = |code: &[u8]| code.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect::<Vec<_>>();
        let (title, ours, to) = (words(&native.code), words(&native.patched_code()), program.rule().to / 4);
        for &(at, is) in program.title {
            assert_eq!(&title[at..][..is.len()], is, "{hash:016x} at {:#x}", 4 * at);
        }
        assert!([0, 3].iter().all(|&at| title[at] >> 16 == 0xD580), "{hash:016x}: {:08x?}", &title[..6]);
        assert_eq!(ours[to..], title[to..]);
        assert!(!jumps(&title).is_empty());
        program.jumps_alike(&title, &ours);
        for i in gfx10::decode(&native.code).unwrap() {
            let text = i.text(true);
            assert!(!["s100", "s101", "s[100", "s[98", "s[96"].iter().any(|r| text.contains(r)), "{text}");
        }

        let made = translate(&container).unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
        validator.validate(&mut made.dxil.clone()).unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
    }
}
