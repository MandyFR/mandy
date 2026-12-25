//! Reflections left as their rays gave them, for a denoiser of the player's card behind the
//! upscaler (`LEONIDA_RR_RAW_REFLECTIONS`, `leonida-gpu` `rr/raw.rs`).
//!
//! The title spends its rays with its own filters in mind: it leaves out most of them by a budget
//! and fills the pixels left over from their neighbours, and turns its pattern of rays round in
//! eight frames, which its history then averages. A network that averages over frames itself wants
//! the opposite: a ray for every pixel, and a pattern that never comes back. Six programs have a
//! second translation for that ([`PROGRAMS`], [`raw`]), each with a few instructions of its own
//! (`super::lower::raw_reflections`), named by where they are in the program's code:
//!
//! - the ray passes of the opaque scene ([`OPAQUE`], [`OPAQUE_SSR`]) and of the water ([`WATER`],
//!   [`WATER_SSR`]), each with a form that looks for what its rays hit on the screen first:
//!   the two random numbers of a ray are hashed from the pixel, the frame and the attempt, in place
//!   of a byte each of a small table; the table's place moves with the frame for the opaque scene;
//! - the budget ([`CULL`]): every ray asked for is sent;
//! - the material masks ([`MATERIAL`]): what a pixel shows of a material is not decided by a
//!   pattern of dots, which the network would keep.
//!
//! A program where one of these instructions is not where it should be has no second translation.
//!
//! Apart from it, [`count_places_whole`]: the reflections' programs count the place of a pixel's
//! words as `3 * (width * y + x)` in floats, which hold every whole number up to 2^24 alone. From
//! the 5,592,405th pixel on, every other one reads and writes a word beside its own. The title
//! traces a quarter of the pixels; where all of them are traced, a picture rendered at 3840x2160
//! goes to stripes from line 1,456 down. Those programs ([`COUNTING`]) count in whole numbers then.
//!
//! Neither changes anything until it is asked for, and what calls this file is left out of the
//! translation cache's key (`option-only`, `super::amd::key_sources`): nobody translates anything
//! again. What is asked for has a key of its own, which takes this file in ([`keyed`]).
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::dxbc::Container;
use crate::ir::Reg;

/// CS_RayPrePass_Opaque, and the form of it that looks for hits on the screen first.
pub(super) const OPAQUE: u64 = 0xfd83_93c7_f4e0_e3da;
pub(super) const OPAQUE_SSR: u64 = 0x7168_dd78_1ca7_efb9;
/// CS_RayPrePass_Water, and the form of it that looks for hits on the screen first.
pub(super) const WATER: u64 = 0x0494_59e0_c78e_0d50;
pub(super) const WATER_SSR: u64 = 0x1127_6d0c_8bbe_180a;
/// CS_RayBudgeting_Cull_RayBinning.
pub(super) const CULL: u64 = 0x03e3_e267_83a5_799b;
/// Its number, for who looks it up by its own.
pub const BUDGET: u64 = CULL;
/// CS_GenerateMaterialMasks.
pub(super) const MATERIAL: u64 = 0xf0c9_1b4d_2578_f5bf;
/// The programs with a second translation ([`raw`]).
pub const PROGRAMS: [u64; 6] = [OPAQUE, OPAQUE_SSR, WATER, WATER_SSR, CULL, MATERIAL];

thread_local! {
    /// Whether the translations made now on this thread are the second ones.
    static RAW: Cell<bool> = const { Cell::new(false) };
}

/// Runs `make` with [`PROGRAMS`] translated (and keyed: [`keyed`]) their second way.
pub fn raw<R>(make: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            RAW.set(self.0);
        }
    }
    let _back = Back(RAW.replace(true));
    make()
}

/// Whether program `hash` is made its second way now.
pub(super) fn is_raw(hash: u64) -> bool {
    RAW.get() && PROGRAMS.contains(&hash)
}

/// The random numbers of a ray pass: by the byte offset of an instruction in the program's code,
/// and the register it reads what is wanted from.
pub(super) struct Rays {
    /// A read of the frame's number.
    pub frame: (usize, Reg),
    /// A read of the constants the picture's own number is in.
    pub constants: usize,
    /// The read of the table.
    pub table: usize,
    /// Where the two bytes of what it holds become floats.
    pub bytes: [usize; 2],
}

pub(super) fn rays(hash: u64) -> Option<Rays> {
    Some(match hash {
        OPAQUE => Rays { frame: (0x19dc, Reg::S(56)), constants: 0x1960, table: 0x1aac, bytes: [0x1abc, 0x1ab8] },
        OPAQUE_SSR => Rays { frame: (0x1a3c, Reg::S(64)), constants: 0x19bc, table: 0x1ae8, bytes: [0x1af8, 0x1af4] },
        WATER => Rays { frame: (0x654, Reg::S(4)), constants: 0x5c8, table: 0x6dc, bytes: [0x6e8, 0x6ec] },
        WATER_SSR => Rays { frame: (0x7b0, Reg::S(26)), constants: 0x74c, table: 0x80c, bytes: [0x818, 0x81c] },
        _ => return None,
    })
}

/// Where a ray pass of the opaque scene makes its place in the table, and where the pixel (v10, v11)
/// and the attempt are read.
pub(super) struct Opaque {
    pub place: usize,
    pub pixel: usize,
    pub attempt: (usize, Reg),
}

pub(super) fn opaque(hash: u64) -> Option<Opaque> {
    Some(match hash {
        OPAQUE => Opaque { place: 0x1930, pixel: 0x328, attempt: (0x1a90, Reg::S(15)) },
        OPAQUE_SSR => Opaque { place: 0x1980, pixel: 0x338, attempt: (0x1ac8, Reg::S(29)) },
        _ => return None,
    })
}
/// The compare of [`CULL`] that keeps a ray, and where the kind of surface (s6) is read: the opaque
/// scene, glass and water are 0 to 2.
pub(super) const CULL_KEEPS: usize = 0xa4c;
pub(super) const CULL_KIND: usize = 0x38;
/// The compares of [`MATERIAL`] against its pattern.
pub(super) const MATERIAL_DOTS: [usize; 8] = [0x334c, 0x3408, 0x34b8, 0x3730, 0x37dc, 0x3a68, 0x3b14, 0x3bc4];

/// The programs that count a pixel's place in floats.
pub const COUNTING: [u64; 25] = [
    WATER,
    0x06bb_6e72_8c7c_99bf,
    0x0873_f80d_d84a_3c5c,
    0x08e5_0a38_1bf0_a55d,
    0x0fa0_a1fc_b90a_8d21,
    0x130d_3d04_172e_5456,
    0x381b_0f53_73ee_35d4,
    0x381e_f164_94cc_782d,
    0x3b91_b8b7_fbd3_6f87,
    0x41d9_4341_5588_0e8a,
    0x47c4_6db3_87f3_0d7e,
    0x4be5_9685_cba3_5bdf,
    0x51ad_a146_938b_49a2,
    0x6254_3c14_e97e_7ed7,
    0x645f_9200_02a6_a43f,
    0x6d7f_e774_5ab9_c6d8,
    OPAQUE_SSR,
    0x8e5d_070d_8d47_93ea,
    0xa647_8bc7_f371_1c07,
    0xbb85_ae39_b748_72a7,
    0xbe1e_7049_f0bd_75d0,
    0xc446_97c4_f620_d86e,
    0xd1dd_30f4_25ea_54d4,
    0xf8f7_1293_0c60_6707,
    OPAQUE,
];

/// Whether a picture of this size has pixels whose words' places a float does not hold: three words a
/// pixel, and every whole number up to 2^24.
pub fn uncounted([width, height]: [u32; 2]) -> bool {
    u64::from(width) * u64::from(height) * 3 > 1 << 24
}

static FROM_THE_START: AtomicBool = AtomicBool::new(false);

/// The reflections are asked for as their rays give them at the start: [`PROGRAMS`] run as their
/// translations where hand-written ones would stand in their place (`leonida-gpu` `shader_replace`),
/// which have no second way. Before the first translation.
pub fn ask_from_the_start() {
    FROM_THE_START.store(true, Relaxed);
}

/// Whether [`ask_from_the_start`] was called.
pub fn from_the_start() -> bool {
    FROM_THE_START.load(Relaxed)
}

static WHOLE: AtomicBool = AtomicBool::new(false);

/// Has [`COUNTING`] count in whole numbers; set once at the start, before the first translation.
pub fn count_places_whole() {
    WHOLE.store(true, Relaxed);
}

/// Whether [`count_places_whole`] was asked.
pub fn places_whole() -> bool {
    WHOLE.load(Relaxed)
}

/// Whether program `hash` counts its places in whole numbers now.
pub(super) fn counts_whole(hash: u64) -> bool {
    places_whole() && COUNTING.contains(&hash)
}

/// The shader cache's digest of the rules of `container` (`rules`), made another for a program
/// made its second way or that counts in whole numbers: every other key stays as it was.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    if !RAW.get() && !places_whole() {
        return rules;
    }
    let hash = Container::parse(container).map_or(0, |c| super::by_hash::hash(&c));
    keyed_as(rules, is_raw(hash), counts_whole(hash))
}

fn keyed_as(rules: [u8; 32], raw: bool, whole: bool) -> [u8; 32] {
    if !raw && !whole {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida raw reflections");
    h.update(&[u8::from(raw), u8::from(whole)]);
    for source in crate::RAW_REFLECTIONS {
        h.update(&(source.len() as u64).to_le_bytes());
        h.update(source.as_bytes());
    }
    h.update(&rules);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_way_is_this_thread_s_and_ends_with_its_maker() {
        for hash in PROGRAMS {
            assert!(!is_raw(hash));
            raw(|| {
                assert!(is_raw(hash) && !is_raw(0x4031_c6c0_5fa7_ec48));
                std::thread::scope(|s| assert!(!s.spawn(|| is_raw(hash)).join().unwrap(), "another thread's"));
                raw(|| assert!(is_raw(hash)));
                assert!(is_raw(hash));
            });
            assert!(!is_raw(hash));
        }
        assert!(std::panic::catch_unwind(|| raw(|| panic!("a translation that ends badly"))).is_err());
        assert!(!is_raw(OPAQUE));
    }

    #[test]
    fn nothing_asked_keeps_every_key_and_each_way_has_its_own() {
        let rules = [7; 32];
        assert_eq!(keyed(b"no container", rules), rules);
        assert_eq!(raw(|| keyed(b"no container", rules)), rules, "none of the programs");
        assert_eq!(keyed_as(rules, false, false), rules);
        let keys = [(true, false), (false, true), (true, true)].map(|(raw, whole)| keyed_as(rules, raw, whole));
        assert!(!keys.contains(&rules) && keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
        assert_ne!(keyed_as([8; 32], true, false), keys[0]);
    }

    #[test]
    fn a_picture_at_3840x2160_has_more_pixels_than_a_float_counts() {
        assert!(uncounted([3840, 2160]) && !uncounted([2560, 1440]) && !uncounted([3440, 1440]) && !uncounted([0, 0]));
        // The first one that is not is the 5,592,406th.
        assert!(!uncounted([5_592_405, 1]) && uncounted([5_592_406, 1]));
        let place = |pixel: u32| (3.0 * pixel as f32) as u32;
        assert_eq!((place(5_592_404), place(5_592_407)), (3 * 5_592_404, 3 * 5_592_407 - 1));
        assert!(!from_the_start() && !places_whole());
    }

    #[test]
    fn the_lists_name_each_program_once_and_every_ray_pass_has_its_numbers() {
        let mut all = COUNTING.to_vec();
        all.dedup();
        assert_eq!(all.len(), COUNTING.len());
        assert!(all.is_sorted(), "in order, so that one named twice is seen");
        assert_eq!(PROGRAMS.map(|hash| rays(hash).is_some()), [true, true, true, true, false, false]);
        assert_eq!(PROGRAMS.map(|hash| opaque(hash).is_some()), [true, true, false, false, false, false]);
    }
}
