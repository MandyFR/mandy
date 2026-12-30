//! Programs of ours that were put right after packs with them were made.
//!
//! A pack is made once on the player's PC, which takes minutes, and has our own programs (`shaders/replace`) as they were then. A newer one of these
//! runs in the place of the pack's without a new pack: it binds what the pack's own binds ([`declared`]), so the pack's binding data holds for it.
//! Where the pack's code declares anything else, the pack's runs. A pack made later has them itself.
//!
//! What was put right:
//! * the sorting of tiles for projected decals, translated: with waves of 32 a tile of two objects, one in its upper and one in its lower half,
//!   was taken for one, and whole squares of 8 by 8 pixels lost their stains. Ours; its source is in `shaders/programs`;
//!
//! and these, from `shaders/replace`:
//! * the shadows of local lights, five programs: a tile's entry in the atlas and its flags reached half of the tile's pixels by luck; and
//!   they count the rays a light asks for through the typed view the title made of that list, where they did so raw;
//! * their two filters: the sum of nine values, where their mean was meant, does not fit the atlas's byte;
//! * the masks of materials: the surface's specular colour by the game's own curve.
//!
//! The shadows of local lights once more ([`LAMPS`]), all seven programs of their atlas together: what the lighting reads there is the visibility itself, not
//! its root with the class beside it, which drew the edges of the tiles (`shadow_atlas_byte.hlsli`; origin: NOTICE.md). Their sources are the pack's, which has
//! them as they were: so `LEONIDA_NATIVE_LAMP_SHADOWS=0` has the pack's own run, whenever it was made.
//! (Of those, the two that trace a quarter and an eighth of the rays take a tile's figures from all its lanes, also in a pack from number 6 on.)
//!
//! And one that a single kind of PC runs ([`ROUNDS_ON_RADV`]): the program that works out animation graphs in rounds. On AMD cards under
//! vkd3d-proton RADV can read old values between two rounds, which deforms faces; ours keeps the first 4096 words in group memory. Nobody
//! has seen the fault on another PC, and the pack's stays there. Its source is beside it in `shaders/programs`.
//!
//! `build.rs` makes them, as `pack/crates/leonida-native-pack/build.rs` makes those of the pack.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::desc::Stage;

const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;

/// Compute programs by hash, each in the forms a pack may have it in.
static RENEWED: [(u64, &[&[u8]]); 1] = [(0x0e90_505e_ff27_4aa4, &[include_bytes!(concat!(env!("OUT_DIR"), "/0e90505eff274aa4.dxil"))])];

/// For AMD cards under Wine alone. (Of the size of a wave it asks nothing: it goes by the group's own numbers, and has no operation on waves.)
static ROUNDS_ON_RADV: (u64, &[&[u8]]) = (0x0aa7_9340_9479_4dbf, &[include_bytes!(concat!(env!("OUT_DIR"), "/0aa7934094794dbf.dxil"))]);

macro_rules! lamps {
    ($($hash:literal $name:literal: $one:literal, $other:literal);* $(;)?) => {
        [$(($hash, &[
            include_bytes!(concat!(env!("OUT_DIR"), "/lamps-", $name, $one, ".dxil")),
            include_bytes!(concat!(env!("OUT_DIR"), "/lamps-", $name, $other, ".dxil")),
        ])),*]
    };
}

/// The programs of the lamps' shadow atlas. One of the pack's among these would write what the others do not read: all or none.
static LAMPS: [(u64, &[&[u8]]); 7] = lamps! {
    0x96cc_b14e_f981_fd85 "96ccb14ef981fd85": "", "-no-rays";
    0x0e64_f14f_ae06_0d04 "0e64f14fae060d04": "", "-no-rays";
    0x002e_93a6_cc2a_a355 "002e93a6cc2aa355": "", "-no-rays";
    0xdbdb_f362_9872_7135 "dbdbf36298727135": "", "-no-rays";
    0x07c9_3bfb_77fe_cebb "07c93bfb77fecebb": "", "-no-rays";
    0xb1eb_5db3_61c1_0621 "b1eb5db361c10621": "-tabled", "";
    0xc078_2359_1d4c_66c0 "c07823591d4c66c0": "-tabled", "";
};

/// The same for Intel's cards, which are given no ray that comes from or goes to infinity, or goes nowhere (`shaders/replace/sound_rays.hlsli`), as the
/// pack's own are not (`LEONIDA_NATIVE_SHADER_RAY_SOUND`); and for AMD's without [`EXACT_LAMPS`].
static SOUND_LAMPS: [(u64, &[&[u8]]); 7] = lamps! {
    0x96cc_b14e_f981_fd85 "96ccb14ef981fd85": "-sound", "-no-rays";
    0x0e64_f14f_ae06_0d04 "0e64f14fae060d04": "-sound", "-no-rays";
    0x002e_93a6_cc2a_a355 "002e93a6cc2aa355": "-sound", "-no-rays";
    0xdbdb_f362_9872_7135 "dbdbf36298727135": "-sound", "-no-rays";
    0x07c9_3bfb_77fe_cebb "07c93bfb77fecebb": "-sound", "-no-rays";
    0xb1eb_5db3_61c1_0621 "b1eb5db361c10621": "-tabled", "";
    0xc078_2359_1d4c_66c0 "c07823591d4c66c0": "-tabled", "";
};

/// Those without the `fast` flag, which AMD's cards take unless `LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS` is off, as the pack's own there. (No pack
/// for them has the filters with their views at registers: that form is the usual one.)
static EXACT_LAMPS: [(u64, &[&[u8]]); 7] = lamps! {
    0x96cc_b14e_f981_fd85 "96ccb14ef981fd85": "-sound-exact", "-no-rays-exact";
    0x0e64_f14f_ae06_0d04 "0e64f14fae060d04": "-sound-exact", "-no-rays-exact";
    0x002e_93a6_cc2a_a355 "002e93a6cc2aa355": "-sound-exact", "-no-rays-exact";
    0xdbdb_f362_9872_7135 "dbdbf36298727135": "-sound-exact", "-no-rays-exact";
    0x07c9_3bfb_77fe_cebb "07c93bfb77fecebb": "-sound-exact", "-no-rays-exact";
    0xb1eb_5db3_61c1_0621 "b1eb5db361c10621": "-tabled", "-exact";
    0xc078_2359_1d4c_66c0 "c07823591d4c66c0": "-tabled", "-exact";
};

/// The converter's switch of that name, read as it does.
fn exact() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| asked("LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS"))
}

/// Likewise, for an Intel card.
fn sound() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| asked("LEONIDA_NATIVE_SHADER_RAY_SOUND"))
}

/// Whether a switch of the converter's is on, as it is unless turned off.
fn asked(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|v| v.trim().is_empty() || is_off(Some(&v)))
}

/// `LEONIDA_NATIVE_LAMP_SHADOWS=0`: the pack's own programs of the lamps' shadows run.
fn plain_lamps() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| {
        let is = !is_off(std::env::var("LEONIDA_NATIVE_LAMP_SHADOWS").ok().as_deref());
        if !is {
            tracing::info!("PC renderer: the lamps' shadows are the pack's own (LEONIDA_NATIVE_LAMP_SHADOWS=0)");
        }
        is
    })
}

fn is_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// The renderer's card is AMD's, and this is Wine.
static RADV: AtomicBool = AtomicBool::new(false);
/// It is AMD's, wherever this is.
static ON_AMD: AtomicBool = AtomicBool::new(false);
/// It is Intel's with Intel's own driver: not under Wine.
static ON_INTEL: AtomicBool = AtomicBool::new(false);

/// Says what the renderer draws with: the maker of its card, and whether this is Wine. Before the first program is asked for.
pub(super) fn drawn_with(vendor: u32, wine: bool) {
    RADV.store(is_radv(vendor, wine), Relaxed);
    ON_AMD.store(vendor == AMD, Relaxed);
    ON_INTEL.store(is_intels(vendor, wine), Relaxed);
    if is_radv(vendor, wine) {
        tracing::info!("PC renderer: an AMD card under Wine: the animation graphs' program is our own");
    }
}

fn is_radv(vendor: u32, wine: bool) -> bool {
    vendor == AMD && wine
}

fn is_intels(vendor: u32, wine: bool) -> bool {
    vendor == INTEL && !wine
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A part of a program's container.
pub(super) fn part<'a>(code: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let parts = word(code, 28)?.min(64) as usize;
    let part = (0..parts).filter_map(|i| word(code, 32 + 4 * i)).map(|at| at as usize).find(|&at| code.get(at..at + 4) == Some(name))?;
    code.get(part + 8..part + 8 + word(code, part + 4)? as usize)
}

/// Whether a program wants a card that traces rays out of it (`D3D_SHADER_REQUIRES_RAYTRACING_TIER_1_1`). A pack for a card without has none.
fn traces(code: &[u8]) -> bool {
    part(code, b"SFI0").and_then(|wants| word(wants, 0)).is_some_and(|wants| wants & 0x10_0000 != 0)
}

/// Kind, space, first and last register of everything a program declares to bind (the `PSV0` part of its container), in order.
pub(super) fn declared(code: &[u8]) -> Option<Vec<[u32; 4]>> {
    let data = part(code, b"PSV0")?;
    let list = 4 + word(data, 0)? as usize;
    let count = word(data, list)? as usize;
    if count == 0 {
        return Some(Vec::new());
    }
    let size = word(data, list + 4)? as usize;
    let mut all = (0..count)
        .map(|n| {
            let at = list + 8 + n * size;
            Some([word(data, at)?, word(data, at + 4)?, word(data, at + 8)?, word(data, at + 12)?])
        })
        .collect::<Option<Vec<_>>>()?;
    all.sort_unstable();
    Some(all)
}

/// The newer code for program `hash`, of which a pack has `code`.
pub(super) fn of(hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    on(all(RADV.load(Relaxed), lamps_now()), hash, stage, code)
}

/// Another name when other programs of ours run in the place of the pack's: what was compiled of those before is of no use, and the pack's file says
/// nothing of it.
pub(super) fn named() -> super::compiled::Name {
    named_by(all(RADV.load(Relaxed), lamps_now()))
}

type Program = (u64, &'static [&'static [u8]]);

/// Those of the lamps' shadows for this card, or none.
fn lamps_now() -> &'static [Program] {
    match plain_lamps() {
        // (On a Mac, whose card says it is one of AMD's, the pack's own are not `exact` either: `emit::exact_replacements`.)
        true => lamps_for(ON_AMD.load(Relaxed).then(|| exact() && !crate::panels::on_mac()), ON_INTEL.load(Relaxed) && sound()),
        false => &[],
    }
}

/// Those for an AMD card (`amds`: whether it takes the exact ones), an Intel one that is given sound rays alone (`intels`), or any other.
fn lamps_for(amds: Option<bool>, intels: bool) -> &'static [Program] {
    match (amds, intels) {
        (Some(true), _) => &EXACT_LAMPS,
        (Some(false), _) | (None, true) => &SOUND_LAMPS,
        (None, false) => &LAMPS,
    }
}

/// Those that run in the place of the pack's.
fn all(radv: bool, lamps: &'static [Program]) -> impl Iterator<Item = &'static Program> {
    RENEWED.iter().chain(radv.then_some(&ROUNDS_ON_RADV)).chain(lamps)
}

fn named_by<'a>(programs: impl Iterator<Item = &'a (u64, &'a [&'a [u8]])>) -> super::compiled::Name {
    use super::compiled::{NAMELESS, name};
    programs.fold(NAMELESS, |of, (hash, forms)| forms.iter().fold(name(of, &hash.to_le_bytes()), |of, form| name(of, blake3::hash(form).as_bytes())))
}

fn on(mut all: impl Iterator<Item = &'static Program>, hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    if stage != Stage::Compute {
        return None;
    }
    let forms = all.find(|r| r.0 == hash)?.1;
    let there = declared(code)?;
    forms.iter().copied().find(|new| declared(new).as_ref() == Some(&there) && (traces(code) || !traces(new)))
}

#[cfg(test)]
mod lamps;
#[cfg(test)]
mod leaves;
#[cfg(test)]
mod nearby;
#[cfg(test)]
mod rounds;
#[cfg(test)]
mod skin;
#[cfg(test)]
mod counts;
#[cfg(test)]
mod sound;
#[cfg(test)]
mod tiles;

#[cfg(test)]
mod tests {
    use super::*;

    /// A preparation counts for the programs it was made with ([`super::super::prepare`]).
    #[test]
    fn other_programs_of_ours_have_another_name() {
        let one = |hash, form: &'static [u8]| named_by([(hash, &[form][..])].iter());
        assert_eq!(named_by(RENEWED.iter()), named_by(RENEWED.iter()));
        assert_ne!(named_by(RENEWED.iter()), named_by([].iter()));
        assert_ne!(named_by(RENEWED.iter()), named_by(RENEWED.iter().chain([&ROUNDS_ON_RADV])));
        assert_ne!(one(1, b"a"), one(1, b"b"));
        assert_ne!(one(1, b"a"), one(2, b"a"));
    }

    #[test]
    fn a_newer_program_takes_the_place_of_one_that_binds_the_same() {
        for &(hash, forms) in all(false, &LAMPS) {
            for (n, form) in forms.iter().enumerate() {
                assert!(form.starts_with(b"DXBC") && u32::from_le_bytes(form[24..28].try_into().unwrap()) as usize == form.len(), "{hash:016x}");
                assert!(!declared(form).unwrap().is_empty());
                // Each form for its own kind of pack, whatever else is in the code there.
                assert_eq!(on(all(false, &LAMPS), hash, Stage::Compute, form).unwrap().as_ptr(), forms[n].as_ptr(), "{hash:016x}");
            }
            assert!(of(hash, Stage::Pixel, forms[0]).is_none());
        }
    }
}
