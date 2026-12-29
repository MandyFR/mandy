//! The skin's scattered light looks into a mask with one bit for each 16 x 16 pixels before it reads the picture. The
//! rules of `by_hash/code.rs` for its five programs find that bit by the picture's size in place of the whole number of
//! tiles.
//!
//! Here, not in `src/`: `emit/by_hash.rs` is among `leonida_native_shader::sources`, and a test added to it would change the
//! key of every kept translation.

use leonida_native_shader::emit::{code_key, rules_for, translate, validator::Validator};
use leonida_native_shader::gfx10::{self, Fields, Operand};
use leonida_native_shader::ir::{self, Reg};
use leonida_native_shader::native::StageIo;
use leonida_native_shader::{Container, FourCC, native_programs};

/// `by_hash::Code`, for the table's text.
struct Code {
    len: usize,
    fnv: u64,
    from: usize,
    to: usize,
    words: &'static [u32],
    every_host: bool,
}
const DEFRAG_SCAN: &[u32] = include!("../src/emit/by_hash/defrag_scan.rs");
const CODE: &[Code] = include!("../src/emit/by_hash/code.rs");

const S_NOP: u32 = 0xBF80_0000;
const S_ENDPGM: u32 = 0xBF81_0000;

/// One of the programs. Places in its code: where it reads how many tiles there are across and down, and where each of
/// the two numbers becomes a float.
#[derive(Clone, Copy)]
struct Skin {
    hash: u64,
    len: usize,
    fnv: u64,
    /// The read, and its first scalar register.
    read: (usize, u8),
    /// The number across and the one down, each with its vector register.
    across: (usize, u8),
    down: (usize, u8),
    /// The scalar register with the picture's width as a float; the next one has its height.
    size: u8,
    /// The vector register for 1/16: the title has nothing in it from the read to the later conversion.
    free: u8,
}

/// The two that draw.
const DRAWN: Skin = Skin {
    hash: 0,
    len: 6848,
    fnv: 0,
    read: (0x15c8, 2),
    across: (0x166c, 38),
    down: (0x1604, 43),
    size: 32,
    free: 41,
};
/// The three that compute.
const COMPUTED: Skin = Skin {
    hash: 0,
    len: 6848,
    fnv: 0,
    read: (0x1448, 6),
    across: (0x14c0, 43),
    down: (0x14e4, 44),
    size: 64,
    free: 44,
};

const PROGRAMS: [Skin; 5] = [
    Skin {
        hash: 0xe070_816c_3b88_9df0,
        fnv: 0x3cef_8a40_3016_1a36,
        ..DRAWN
    },
    Skin {
        hash: 0x3fda_1840_1a28_1695,
        fnv: 0x3bbb_6549_5896_407a,
        ..DRAWN
    },
    Skin {
        hash: 0x7146_7c35_bb72_1a24,
        fnv: 0x9dd2_9952_fc07_0b5d,
        ..COMPUTED
    },
    Skin {
        hash: 0x0606_143b_82b9_8517,
        fnv: 0xe473_eb23_b40f_8710,
        ..COMPUTED
    },
    Skin {
        hash: 0xeb05_09de_8210_a2ee,
        len: 6912,
        fnv: 0x9896_7a3b_3b7e_6eea,
        read: (0x1460, 6),
        across: (0x14d8, 43),
        down: (0x14fc, 44),
        ..COMPUTED
    },
];

impl Skin {
    fn rules(&self) -> Vec<&'static Code> {
        CODE.iter()
            .filter(|r| r.len == self.len && r.fnv == self.fnv)
            .collect()
    }

    /// The register the rules put 1/16 into, in the place of the read.
    fn borrowed(&self) -> u8 {
        let read = self.rules().into_iter().find(|r| r.from == self.read.0);
        let word = read.expect("a rule for the read").words[0];
        assert_eq!(
            word & !(0xFF << 17),
            0x7E00_02FF,
            "no v_mov_b32 of a literal"
        );
        (word >> 17) as u8
    }

    /// The read of two words from byte 0x14 of a constant buffer, but for the buffer's own registers.
    fn read_word(&self) -> u32 {
        0xF424_0000 | u32::from(self.read.1) << 6
    }

    /// Both `v_cvt_f32_u32`: the place and the word.
    fn converts(&self) -> [(usize, u32); 2] {
        [(self.across, self.read.1), (self.down, self.read.1 + 1)]
            .map(|((at, to), from)| (at, 0x7E00_0C00 | u32::from(to) << 17 | u32::from(from)))
    }

    /// A program made up for the test, as long as this one: nothing but the three instructions the rules replace, where
    /// this one has them.
    fn made_up(&self) -> Vec<u32> {
        let mut words = vec![S_NOP; self.len / 4];
        *words.last_mut().unwrap() = S_ENDPGM;
        words[self.read.0 / 4] = self.read_word() | 4; // (from s[8:11])
        words[self.read.0 / 4 + 1] = 0xFA00_0014;
        for (at, word) in self.converts() {
            words[at / 4] = word;
        }
        words
    }

    /// The same with the rules' words in it, as `by_hash::replace_code` puts them.
    fn replaced(&self) -> Vec<u32> {
        let mut words = self.made_up();
        for r in self.rules() {
            words[r.from / 4..r.to / 4].fill(S_NOP);
            words[r.from / 4..][..r.words.len()].copy_from_slice(r.words);
        }
        words
    }

    /// Runs `words` for a picture of `size` pixels: what a place in the picture, 0 to 1, is multiplied by across and
    /// down to find its tile.
    fn factors(&self, words: &[u32], size: [u32; 2]) -> [f32; 2] {
        let (mut s, mut v) = ([0u32; 128], [f32::NAN; 64]);
        for (k, n) in size.into_iter().enumerate() {
            s[usize::from(self.size) + k] = (n as f32).to_bits();
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        for i in gfx10::decode(&bytes).unwrap() {
            match (i.name().unwrap(), i.fields(true)) {
                ("s_nop" | "s_endpgm", _) => {}
                (
                    "s_buffer_load_dwordx2",
                    Fields::Smem {
                        data: Some(Operand::Scalar { code, .. }),
                        offset: 0x14,
                        ..
                    },
                ) => {
                    for (k, n) in size.into_iter().enumerate() {
                        s[usize::from(code) + k] = n.div_ceil(16);
                    }
                }
                (name, Fields::Valu(f)) => {
                    let Some(Operand::Vector { reg, dwords: 1 }) = f.dst else {
                        panic!("{}", i.text(true))
                    };
                    let read = |&o: &Operand| match o {
                        Operand::Scalar { code, dwords: 1 } => s[usize::from(code)],
                        Operand::Vector { reg, dwords: 1 } => v[usize::from(reg)].to_bits(),
                        Operand::Literal(bits) => bits,
                        _ => panic!("{}", i.text(true)),
                    };
                    let from: Vec<u32> = f.src.iter().map(read).collect();
                    v[usize::from(reg)] = match (name, from.as_slice()) {
                        ("v_cvt_f32_u32", &[n]) => n as f32,
                        ("v_mov_b32", &[x]) => f32::from_bits(x),
                        ("v_mul_f32", &[a, b]) => f32::from_bits(a) * f32::from_bits(b),
                        _ => panic!("{}", i.text(true)),
                    };
                }
                _ => panic!("{}", i.text(true)),
            }
        }
        [self.across, self.down].map(|(_, reg)| v[usize::from(reg)])
    }
}

/// How many of `n` pixels in a row look into another tile than their own, by the programs' arithmetic.
fn astray(n: u32, factor: f32) -> usize {
    let texel = 1.0 / n as f32;
    (0..n)
        .filter(|&at| ((at as f32 + 0.5) * texel * factor).floor() as u32 != at >> 4)
        .count()
}

/// The title goes by a whole number of tiles, so that in a picture that ends inside a tile every place is taken for one
/// further on, the more the nearer to the end: of 1,080 rows 268 look into the next tile's bit.
#[test]
fn the_titles_whole_tiles_lead_astray_where_the_picture_ends_inside_one() {
    for p in PROGRAMS {
        let of = |n| p.factors(&p.made_up(), [n, n]).map(|by| astray(n, by));
        assert_eq!(
            [960, 1440, 1920, 2160].map(of),
            [[0; 2]; 4],
            "{:016x}",
            p.hash
        );
        assert_eq!(
            [1080, 1706].map(of),
            [[268; 2], [318; 2]],
            "{:016x}",
            p.hash
        );
    }
}

#[test]
fn each_pixel_of_skin_finds_its_own_tile() {
    for p in PROGRAMS {
        let words = p.replaced();
        for size in [
            [1920, 1080],
            [1706, 960],
            [2560, 1440],
            [3840, 2160],
            [2227, 1253],
            [15, 17],
        ] {
            let by = p.factors(&words, size);
            assert_eq!(
                [0, 1].map(|k| astray(size[k], by[k])),
                [0; 2],
                "{:016x} at {size:?}: by {by:?}",
                p.hash
            );
        }
    }
}

/// Three stretches in each of the five, on every host: the read and the two conversions, and nothing else. 1/16 is in
/// the register that [`the_programs_have_what_the_rules_replace`] finds free.
#[test]
fn the_rules_replace_the_count_of_tiles_alone() {
    for p in PROGRAMS {
        let rules = p.rules();
        let mut places = [(p.read.0, 8), (p.across.0, 4), (p.down.0, 4)];
        places.sort_unstable();
        assert_eq!(
            rules
                .iter()
                .map(|r| (r.from, r.to - r.from))
                .collect::<Vec<_>>(),
            places,
            "{:016x}",
            p.hash
        );
        assert!(
            rules
                .iter()
                .all(|r| r.every_host && r.to - r.from == 4 * r.words.len()),
            "{:016x}",
            p.hash
        );
        assert_eq!(p.borrowed(), p.free, "{:016x}", p.hash);
    }
}

/// The programs themselves, out of a folder of the user's own (`LEONIDA_NATIVE_TEST_CONTAINERS`), which never enter the
/// repository: they have what the rules replace where the rules replace it, the register of 1/16 is free there, nothing
/// else of them changes, and their translations are valid. Run with
/// `cargo test -p leonida-native-shader --test skin_tiles -- --ignored --nocapture`.
#[test]
#[ignore = "wants the game's programs"]
fn the_programs_have_what_the_rules_replace() {
    let Some(dir) = std::env::var_os("LEONIDA_NATIVE_TEST_CONTAINERS") else {
        eprintln!("SKIP: LEONIDA_NATIVE_TEST_CONTAINERS is not set");
        return;
    };
    let mut validator = Validator::load(Validator::default_path().as_deref()).ok();
    let mut seen = Vec::new();
    for path in std::fs::read_dir(dir)
        .expect("the folder")
        .flatten()
        .map(|e| e.path())
    {
        if path.extension().is_none_or(|e| e != "dxbc") {
            continue;
        }
        let container = std::fs::read(&path).expect("a program");
        let hash = u64::from_be_bytes(blake3::hash(&container).as_bytes()[..8].try_into().unwrap());
        let part = Container::parse(&container)
            .unwrap()
            .part(FourCC::DXIL)
            .unwrap()
            .data
            .to_vec();
        for native in native_programs(&part).unwrap() {
            let Some(p) = PROGRAMS
                .iter()
                .find(|p| p.len == native.code.len() && p.fnv == code_key(&native.code))
            else {
                continue;
            };
            assert_eq!(p.hash, hash, "another container with the same code");
            let words = |code: &[u8]| {
                code.chunks_exact(4)
                    .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
                    .collect::<Vec<_>>()
            };
            let (title, ours) = (words(&native.code), words(&native.patched_code()));
            assert_eq!(title[p.read.0 / 4] & !0x3F, p.read_word(), "{hash:016x}");
            assert_eq!(title[p.read.0 / 4 + 1], 0xFA00_0014, "{hash:016x}");
            assert!(
                p.converts().iter().all(|&(at, word)| title[at / 4] == word),
                "{hash:016x}"
            );
            // (What a pixel program exports is written for a wider format behind all this.)
            let end = match &native.io {
                StageIo::Ps { patches, .. } => patches
                    .iter()
                    .map(|p| p.offset as usize)
                    .min()
                    .unwrap_or(title.len()),
                _ => title.len(),
            };
            let changed: Vec<usize> = (0..end)
                .filter(|&at| title[at] != ours[at])
                .map(|at| at * 4)
                .collect();
            let mut places = vec![p.read.0, p.read.0 + 4, p.across.0, p.down.0];
            places.sort_unstable();
            assert_eq!(changed, places, "{hash:016x}");
            // 1/16 is in nobody's way: behind the read, the first instruction of the title that names its register is not
            // before the later conversion, and writes it. (A write has what the lanes that are off keep among its reads.)
            let borrowed = Reg::V(p.borrowed());
            let code = ir::build(&native.code, native.wave64, native.vgprs).unwrap();
            let insts = code.blocks.iter().flat_map(|b| &b.insts);
            let next = insts
                .filter(|i| i.machine.offset > p.read.0)
                .filter(|i| i.read(borrowed).is_some() || i.write(borrowed).is_some())
                .min_by_key(|i| i.machine.offset)
                .expect("a register the title uses");
            assert!(
                next.machine.offset >= p.across.0.max(p.down.0) && next.write(borrowed).is_some(),
                "{hash:016x}: 1/16 is in {borrowed:?}, which the title has at {:#x}: {}",
                next.machine.offset,
                next.machine.text(native.wave64)
            );
            let made = translate(&container).unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
            if let Some(v) = &mut validator {
                v.validate(&mut made.dxil.clone())
                    .unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
            }
            let key = blake3::Hash::from(rules_for(&container)).to_hex();
            println!(
                "{hash:016x}: {} bytes, validated {}, its rules {}",
                made.dxil.len(),
                validator.is_some(),
                &key[..16]
            );
            seen.push(hash);
        }
    }
    let missing: Vec<_> = PROGRAMS
        .iter()
        .filter(|p| !seen.contains(&p.hash))
        .map(|p| format!("{:016x}", p.hash))
        .collect();
    assert!(missing.is_empty(), "not in the folder: {missing:?}");
}
