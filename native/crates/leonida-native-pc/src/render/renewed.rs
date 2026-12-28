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
//! And one that a single kind of PC runs ([`ROUNDS_ON_RADV`]): the program that works out animation graphs in rounds. On AMD cards under
//! vkd3d-proton RADV can read old values between two rounds, which deforms faces; ours keeps the first 4096 words in group memory. Nobody
//! has seen the fault on another PC, and the pack's stays there. Its source is beside it in `shaders/programs`.
//!
//! `build.rs` makes them, as `pack/crates/leonida-native-pack/build.rs` makes those of the pack.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::desc::Stage;

const AMD: u32 = 0x1002;

/// Compute programs by hash, each in the forms a pack may have it in.
static RENEWED: [(u64, &[&[u8]]); 1] = [(0x0e90_505e_ff27_4aa4, &[include_bytes!(concat!(env!("OUT_DIR"), "/0e90505eff274aa4.dxil"))])];

/// For AMD cards under Wine alone. (Of the size of a wave it asks nothing: it goes by the group's own numbers, and has no operation on waves.)
static ROUNDS_ON_RADV: (u64, &[&[u8]]) = (0x0aa7_9340_9479_4dbf, &[include_bytes!(concat!(env!("OUT_DIR"), "/0aa7934094794dbf.dxil"))]);

/// The renderer's card is AMD's, and this is Wine.
static RADV: AtomicBool = AtomicBool::new(false);

/// Says what the renderer draws with: the maker of its card, and whether this is Wine. Before the first program is asked for.
pub(super) fn drawn_with(vendor: u32, wine: bool) {
    RADV.store(is_radv(vendor, wine), Relaxed);
    if is_radv(vendor, wine) {
        tracing::info!("PC renderer: an AMD card under Wine: the animation graphs' program is our own");
    }
}

fn is_radv(vendor: u32, wine: bool) -> bool {
    vendor == AMD && wine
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
    on(RADV.load(Relaxed), hash, stage, code)
}

/// Another name when other programs of ours run in the place of the pack's: what was compiled of those before is of no use, and the pack's file says
/// nothing of it.
pub(super) fn named() -> super::compiled::Name {
    named_by(RENEWED.iter().chain(RADV.load(Relaxed).then_some(&ROUNDS_ON_RADV)))
}

fn named_by<'a>(programs: impl Iterator<Item = &'a (u64, &'a [&'a [u8]])>) -> super::compiled::Name {
    use super::compiled::{NAMELESS, name};
    programs.fold(NAMELESS, |of, (hash, forms)| forms.iter().fold(name(of, &hash.to_le_bytes()), |of, form| name(of, blake3::hash(form).as_bytes())))
}

fn on(radv: bool, hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    if stage != Stage::Compute {
        return None;
    }
    let forms = RENEWED.iter().chain(radv.then_some(&ROUNDS_ON_RADV)).find(|r| r.0 == hash)?.1;
    let there = declared(code)?;
    forms.iter().copied().find(|new| declared(new).as_ref() == Some(&there) && (traces(code) || !traces(new)))
}

#[cfg(test)]
mod leaves;
#[cfg(test)]
mod nearby;
#[cfg(test)]
mod rounds;
#[cfg(test)]
mod skin;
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
        for (hash, forms) in RENEWED {
            for (n, form) in forms.iter().enumerate() {
                assert!(form.starts_with(b"DXBC") && u32::from_le_bytes(form[24..28].try_into().unwrap()) as usize == form.len(), "{hash:016x}");
                assert!(!declared(form).unwrap().is_empty());
                // Each form for its own kind of pack, whatever else is in the code there.
                assert_eq!(of(hash, Stage::Compute, form).unwrap().as_ptr(), forms[n].as_ptr(), "{hash:016x}");
            }
            assert!(of(hash, Stage::Pixel, forms[0]).is_none());
        }
    }
}
