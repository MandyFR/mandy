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
//! And, where a player asks for it on an AMD card, three of the sun's ray traced shadows that do something else at a leaf ([`SunLeaves`]), to find out
//! whether a card that is lost there is lost in the test of the leaves. They are the pack's sources, too; nobody gets them unasked.
//!
//! Six of the reflections' look up the triangle a ray hit, and make nothing of its corners but the way it faces ([`FACES`]). Ours read that from the one word the
//! renderer keeps of a triangle then (`kept_normal.hlsli`), a ninth of the memory. All or none of these as well ([`keeps_faces`]): `LEONIDA_NATIVE_RAY_FACES=0`, or a
//! pack with one of them that none of ours can stand in for, has the corners kept and the pack's own run.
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

/// The sun's ray traced shadows in the tiles, an eighth, a quarter and a half of a ray a pixel.
const SUN: [u64; 3] = [0x7ec1_22fc_9eed_f367, 0x693d_1d78_7d4a_22eb, 0xffd9_788b_a9fe_c033];

macro_rules! sun {
    ($form:literal) => {
        [
            (SUN[0], &[include_bytes!(concat!(env!("OUT_DIR"), "/sun-7ec122fc9eedf367-", $form, ".dxil"))]),
            (SUN[1], &[include_bytes!(concat!(env!("OUT_DIR"), "/sun-693d1d787d4a22eb-", $form, ".dxil"))]),
            (SUN[2], &[include_bytes!(concat!(env!("OUT_DIR"), "/sun-ffd9788ba9fec033-", $form, ".dxil"))]),
        ]
    };
}

/// Those as an AMD card's pack has them, but for what they do at a leaf (`shaders/sun_leaves.hlsli`).
static SUN_CHECKED: [(u64, &[&[u8]]); 3] = sun!("checked");
static SUN_SOLID: [(u64, &[&[u8]]); 3] = sun!("solid");

/// `LEONIDA_NATIVE_SUN_LEAVES`, for an AMD card: what the sun's ray traced shadows do at a leaf, which is a card with its shape in a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SunLeaves {
    /// The leaf is cut out of its card, as the pack's own do: by itself.
    Cut,
    /// `checked`: the same, but the list of strides is asked first whether the three places the test reads show a buffer where it reads a buffer, and none
    /// where it reads the texture. Else the leaf is solid. (It tells a buffer from everything else, and no more.)
    Checked,
    /// `0`: the leaf is its whole card, as the title takes it. Nothing is opened for it.
    Solid,
}

impl SunLeaves {
    fn from(word: Option<&str>) -> Self {
        match word {
            _ if is_off(word) => Self::Solid,
            Some(word) if word.trim().eq_ignore_ascii_case("checked") => Self::Checked,
            _ => Self::Cut,
        }
    }

    /// A word that is none of these. (Nothing and `1` are what runs by itself.)
    fn unknown(word: Option<&str>) -> Option<&str> {
        word.map(str::trim).filter(|w| !matches!(*w, "" | "1") && Self::from(Some(w)) == Self::Cut)
    }

    /// What a preparation goes by of it. Nothing where nobody asked: what was prepared before is whole then.
    fn mark(self) -> &'static [u8] {
        match self {
            Self::Cut => b"",
            Self::Checked => b"the sun's leaves are asked for first",
            Self::Solid => b"the sun's leaves are solid",
        }
    }

    /// What `shaders/sun_leaves.hlsli` calls it.
    #[cfg(test)]
    fn define(self) -> &'static str {
        match self {
            Self::Cut => "",
            Self::Checked => "SUN_LEAVES_CHECKED",
            Self::Solid => "SUN_LEAVES_SOLID",
        }
    }

    /// What the log says of it, for an AMD card with exact programs (`amds`) or any other. Nothing where nobody asked and nothing is to be had.
    fn told(self, amds: bool) -> Option<&'static str> {
        match (self, amds) {
            (Self::Cut, true) => Some("the sun's ray traced shadows cut leaves out of their cards"),
            (Self::Checked, true) => Some("the sun's ray traced shadows cut leaves out of their cards where the places they are read from show what is read (LEONIDA_NATIVE_SUN_LEAVES=checked)"),
            (Self::Solid, true) => Some("the sun's ray traced shadows take leaves as solid (LEONIDA_NATIVE_SUN_LEAVES=0)"),
            (Self::Cut, false) => None,
            (_, false) => Some("LEONIDA_NATIVE_SUN_LEAVES changes nothing here: it is for AMD's cards, with the programs they have by themselves"),
        }
    }
}

fn sun_leaves() -> SunLeaves {
    static IS: OnceLock<SunLeaves> = OnceLock::new();
    *IS.get_or_init(|| {
        let word = std::env::var("LEONIDA_NATIVE_SUN_LEAVES").ok();
        if let Some(word) = SunLeaves::unknown(word.as_deref()) {
            tracing::warn!("PC renderer: LEONIDA_NATIVE_SUN_LEAVES={word} is not known (checked or 0): the sun's ray traced shadows stay as they are");
        }
        SunLeaves::from(word.as_deref())
    })
}

/// What a preparation goes by of the switch for the leaves, beside [`named`]: on AMD's cards it begins before [`drawn_with`] is told the maker, so that name
/// does not have their forms yet.
pub(super) fn leaves_asked_for() -> &'static [u8] {
    sun_leaves().mark()
}

macro_rules! faces {
    ($($form:literal),*) => {
        faces!(@each [$($form),*] 0x08e5_0a38_1bf0_a55d "08e50a381bf0a55d", 0x0fa0_a1fc_b90a_8d21 "0fa0a1fcb90a8d21", 0x381e_f164_94cc_782d "381ef16494cc782d",
            0x41d9_4341_5588_0e8a "41d9434155880e8a", 0x6d7f_e774_5ab9_c6d8 "6d7fe7745ab9c6d8", 0x8e5d_070d_8d47_93ea "8e5d070d8d4793ea")
    };
    (@each $forms:tt $($hash:literal $name:literal),*) => { [$(($hash, faces!(@of $name $forms))),*] };
    (@of $name:literal [$($form:literal),*]) => { &[$(include_bytes!(concat!(env!("OUT_DIR"), "/faces-", $name, $form, ".dxil"))),*] };
}

/// The programs that look up the triangle a ray hit, for what is kept as one word a triangle. Each is there with the title's counts raw and typed, and the pack's own
/// says by what it binds which of the two it is (Intel's cards have them typed, unless `LEONIDA_NATIVE_SHADER_TYPED_COUNTS` is off).
static FACES: [Program; 6] = faces!["", "-typed"];
/// The same with sound rays alone, as the pack's own for Intel's cards, and for AMD's without [`EXACT_FACES`].
static SOUND_FACES: [Program; 6] = faces!["-sound", "-sound-typed"];
/// Those without the `fast` flag, as AMD's cards have theirs.
static EXACT_FACES: [Program; 6] = faces!["-sound-exact"];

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
    if let Some(told) = sun_leaves().told(vendor == AMD && exact()) {
        tracing::info!("PC renderer: {told}");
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
    let new = on(now(), hash, stage, code);
    if new.is_none() && stage == Stage::Compute && leaves_now().iter().any(|p| p.0 == hash) && traces(code) {
        tracing::warn!("PC renderer: {hash:016x} binds other things than the form LEONIDA_NATIVE_SUN_LEAVES asks for: the pack's own runs");
    }
    new
}

/// Another name when other programs of ours run in the place of the pack's: what was compiled of those before is of no use, and the pack's file says
/// nothing of it.
///
/// (Those for one word a triangle are in it where they are asked for. Whether a pack keeps them out nobody knows yet where this is asked; its own pipelines are
/// kept under names of their own either way.)
pub(super) fn named() -> super::compiled::Name {
    named_by(now().chain(if faces_asked() { faces_now() } else { &[] }))
}

type Program = (u64, &'static [&'static [u8]]);

/// Those of the lamps' shadows for this card, or none.
fn lamps_now() -> &'static [Program] {
    match plain_lamps() {
        true => lamps_for(ON_AMD.load(Relaxed).then(exact), ON_INTEL.load(Relaxed) && sound()),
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

/// Those that run in the place of the pack's on this card, whatever is kept of triangles ([`faces_now`]).
fn now() -> impl Iterator<Item = &'static Program> {
    all(RADV.load(Relaxed), lamps_now()).chain(leaves_now())
}

/// Those of the sun's shadows that [`SunLeaves`] asks for on this card, or none.
fn leaves_now() -> &'static [Program] {
    leaves_for(ON_AMD.load(Relaxed).then(exact), sun_leaves())
}

/// Those for an AMD card that takes the exact programs (`amds`, as for [`lamps_for`]): they are its pack's forms.
fn leaves_for(amds: Option<bool>, leaves: SunLeaves) -> &'static [Program] {
    match (amds, leaves) {
        (Some(true), SunLeaves::Checked) => &SUN_CHECKED,
        (Some(true), SunLeaves::Solid) => &SUN_SOLID,
        _ => &[],
    }
}

/// `LEONIDA_NATIVE_RAY_FACES=0`: the three corners of each triangle are kept beside structures for rays, and the pack's own programs look them up.
fn faces_asked() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| super::stays_on("LEONIDA_NATIVE_RAY_FACES"))
}

/// As [`lamps_for`].
fn faces_for(amds: Option<bool>, intels: bool) -> &'static [Program] {
    match (amds, intels) {
        (Some(true), _) => &EXACT_FACES,
        (Some(false), _) | (None, true) => &SOUND_FACES,
        (None, false) => &FACES,
    }
}

fn faces_now() -> &'static [Program] {
    faces_for(ON_AMD.load(Relaxed).then(exact), ON_INTEL.load(Relaxed) && sound())
}

/// Ours of program `hash` that reads one word a triangle, if it can stand in for `code`, which a pack has of it. Only where that is what is kept
/// ([`super::pack::Pack::keeps_faces`]).
pub(super) fn face(hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    on(faces_now().iter(), hash, stage, code)
}

/// Whether `hash` is one of those that look triangles up.
pub(super) fn looks_up_triangles(hash: u64) -> bool {
    FACES.iter().any(|of| of.0 == hash)
}

/// Whether one word is kept of a triangle with a pack that has `theirs`: of a program nothing where it is not there, else its code, or none where something runs in
/// its place that is neither the pack's nor ours. A single one that ours cannot stand in for would look for corners and find no triangle: its reflections would have
/// another light. So then the corners are kept for all, as they were.
pub(super) fn keeps_faces<C: std::ops::Deref<Target = [u8]>>(theirs: impl Fn(u64) -> Option<Option<C>>) -> bool {
    if !faces_asked() {
        tracing::info!("PC renderer: the three corners of each triangle are kept beside structures for rays (LEONIDA_NATIVE_RAY_FACES=0)");
        return false;
    }
    keeps(faces_now(), theirs)
}

fn keeps<C: std::ops::Deref<Target = [u8]>>(ours: &'static [Program], theirs: impl Fn(u64) -> Option<Option<C>>) -> bool {
    let (mut fit, mut others) = (0, Vec::new());
    for &(hash, _) in ours {
        match theirs(hash) {
            // (One that traces nothing finds nothing, and looks nothing up.)
            Some(Some(code)) if !traces(&code) => {}
            Some(Some(code)) if on(ours.iter(), hash, Stage::Compute, &code).is_some() => fit += 1,
            Some(_) => others.push(format!("{hash:016x}")),
            None => {}
        }
    }
    if !others.is_empty() {
        tracing::warn!("PC renderer: no program of ours can stand in for {} of this pack, so the three corners of each triangle are kept beside structures for rays, 36 bytes and not 4", others.join(", "));
    } else if fit != 0 {
        tracing::info!("PC renderer: one word is kept of each triangle beside structures for rays, the way it faces (LEONIDA_NATIVE_RAY_FACES=0: its three corners)");
    }
    others.is_empty() && fit != 0
}

/// Those that run in the place of the pack's, but for the sun's ([`leaves_now`]) and those that look triangles up ([`faces_now`]).
fn all(radv: bool, lamps: &'static [Program]) -> impl Iterator<Item = &'static Program> {
    RENEWED.iter().chain(radv.then_some(&ROUNDS_ON_RADV)).chain(lamps)
}

/// Whether what a form declares (`new`) is served where the pack's own declares `there`: the same, but for the four lists every program shares. Those come in
/// one table, so a program with one of them may read all.
fn binds_as(there: &[[u32; 4]], new: &[[u32; 4]]) -> bool {
    const RAW_TO_READ: u32 = 4;
    let shared = |b: &&[u32; 4]| matches!(**b, [RAW_TO_READ, 1, 252..=255, 252..=255]);
    let others = |all: &'_ [[u32; 4]]| all.iter().filter(|b| !shared(b)).copied().collect::<Vec<_>>();
    others(there) == others(new) && (there.iter().any(|b| shared(&b)) || !new.iter().any(|b| shared(&b)))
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
    let binds = |new: &Vec<[u32; 4]>| if SUN.contains(&hash) { binds_as(&there, new) } else { *new == there };
    forms.iter().copied().find(|new| declared(new).as_ref().is_some_and(binds) && (traces(code) || !traces(new)))
}

#[cfg(test)]
pub(super) mod faces;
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

    /// The word of the leaves in the sun's ray traced shadows: as they were without one, and with one nobody knows.
    #[test]
    fn leaves_in_the_suns_rays_go_by_their_word() {
        let of = |word: Option<&str>| SunLeaves::from(word);
        assert_eq!([None, Some(""), Some("1"), Some("on"), Some("cut"), Some("chekced")].map(of), [SunLeaves::Cut; 6]);
        assert_eq!([Some("checked"), Some(" Checked ")].map(of), [SunLeaves::Checked; 2]);
        assert_eq!([Some("0"), Some("off"), Some("no")].map(of), [SunLeaves::Solid; 3]);
        // Who writes another word is told, and who asks for nothing is not.
        assert_eq!([Some(" chekced"), Some("on"), Some("2")].map(SunLeaves::unknown), [Some("chekced"), Some("on"), Some("2")]);
        assert_eq!([None, Some(""), Some("1"), Some("checked"), Some("CHECKED "), Some("0"), Some("off")].map(SunLeaves::unknown), [None; 7]);
        let told = |amds| [SunLeaves::Cut, SunLeaves::Checked, SunLeaves::Solid].map(|leaves| leaves.told(amds));
        assert!(told(true).iter().zip(["cut leaves out of their cards", "LEONIDA_NATIVE_SUN_LEAVES=checked", "LEONIDA_NATIVE_SUN_LEAVES=0"]).all(|(said, what)| said.is_some_and(|said| said.contains(what))));
        assert!(told(false)[0].is_none() && told(false)[1..].iter().all(|said| said.is_some_and(|said| said.contains("changes nothing here"))));
    }

    /// The whole way: from the word and the maker of the card to what runs, and to what a preparation goes by before anybody knows that maker. Each in a
    /// process of its own, which asks for both once, as the game does.
    #[test]
    fn the_word_and_the_cards_maker_say_what_the_suns_rays_do_at_leaves() {
        const MAKER: &str = "LEONIDA_NATIVE_TEST_MAKER";
        if let Some(maker) = std::env::var(MAKER).ok().and_then(|maker| maker.parse().ok()) {
            let before = blake3::hash(&super::super::prepare::goes_by(b"a card"));
            drawn_with(maker, false);
            let run = |forms: &[Program]| forms.iter().all(|of| now().filter(|p| p.0 == of.0).map(|p| p.1[0]).eq([of.1[0]]));
            let runs = if run(&SUN_CHECKED) { "checked" } else if run(&SUN_SOLID) { "solid" } else if now().any(|p| SUN.contains(&p.0)) { "some" } else { "the pack's" };
            println!("\nRUNS {runs}, {before}, {:032x}", named());
            return;
        }
        let of = |word: Option<&str>, maker: u32, exact: &str| {
            let mut other = std::process::Command::new(std::env::current_exe().unwrap());
            other.args(["--exact", "render::renewed::tests::the_word_and_the_cards_maker_say_what_the_suns_rays_do_at_leaves", "--nocapture", "--test-threads=1"]);
            other.env(MAKER, maker.to_string()).env("LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS", exact).env_remove("LEONIDA_NATIVE_SUN_LEAVES");
            other.envs(word.map(|word| ("LEONIDA_NATIVE_SUN_LEAVES", word)));
            let said = other.output().unwrap();
            let said = String::from_utf8_lossy(&said.stdout).into_owned();
            let line = said.lines().find_map(|l| l.strip_prefix("RUNS ")).unwrap_or_else(|| panic!("{word:?}, {maker:x}: {said}"));
            <[String; 3]>::try_from(line.split(", ").map(str::to_owned).collect::<Vec<_>>()).unwrap()
        };
        let [by_itself, checked, solid, mistyped] = [None, Some("checked"), Some("0"), Some("chekced")].map(|word| of(word, AMD, "1"));
        assert_eq!([&by_itself[0], &checked[0], &solid[0], &mistyped[0]], ["the pack's", "checked", "solid", "the pack's"]);
        for n in [1, 2] {
            assert!(checked[n] != by_itself[n] && solid[n] != by_itself[n] && checked[n] != solid[n], "looked at once more with another word, and kept apart");
            assert_eq!(by_itself[n], mistyped[n]);
        }
        // Nobody else has other forms: no other maker's card, and no AMD card that has other programs than by itself.
        for (maker, exact) in [(0x10de, "1"), (INTEL, "1"), (AMD, "0")] {
            let [without, with] = [None, Some("0")].map(|word| of(word, maker, exact));
            assert_eq!([&without[0], &with[0], &with[2]], ["the pack's", "the pack's", &without[2]], "{maker:x}, {exact}");
        }
    }

    /// The other forms are those of an AMD card's pack. Every other card, one without exact programs among them, keeps the pack's, whatever the word.
    #[test]
    fn leaves_in_the_suns_rays_have_other_forms_on_amds_cards_alone() {
        let hashes = |amds, leaves| leaves_for(amds, leaves).iter().map(|p| p.0).collect::<Vec<_>>();
        let three = vec![0x7ec1_22fc_9eed_f367, 0x693d_1d78_7d4a_22eb, 0xffd9_788b_a9fe_c033];
        for leaves in [SunLeaves::Checked, SunLeaves::Solid] {
            assert_eq!([Some(true), Some(false), None].map(|amds| hashes(amds, leaves)), [three.clone(), vec![], vec![]], "{leaves:?}");
        }
        assert!([Some(true), Some(false), None].into_iter().all(|amds| hashes(amds, SunLeaves::Cut).is_empty()));
        // (Solid leaves are not looked at: a form of theirs is the shorter one by far.)
        let long = |leaves| leaves_for(Some(true), leaves).iter().map(|p| p.1[0].len()).collect::<Vec<_>>();
        assert!(long(SunLeaves::Solid).iter().zip(long(SunLeaves::Checked)).all(|(solid, checked)| solid + 40_000 < checked));
        let named = |leaves| named_by(all(false, &EXACT_LAMPS).chain(leaves_for(Some(true), leaves)));
        assert!(named(SunLeaves::Cut) != named(SunLeaves::Checked) && named(SunLeaves::Checked) != named(SunLeaves::Solid) && named(SunLeaves::Cut) != named(SunLeaves::Solid));
        assert_eq!(named(SunLeaves::Cut), named_by(RENEWED.iter().chain(&EXACT_LAMPS)), "as without the switch: nothing compiled before is lost");
    }

    /// The four lists every program shares come in one table: who has one of them may read all. Anything else has to be the same.
    #[test]
    fn a_form_may_read_another_of_the_shared_lists() {
        let (raw, tree, list) = (|r: u32| [4, 1, r, r], [5, 1, 248, 248], [2, 0, 0, 0]);
        let packs = [list, raw(252), raw(253), tree];
        assert!(binds_as(&packs, &packs) && binds_as(&packs, &[list, raw(252), raw(253), raw(255), tree]) && binds_as(&packs, &[list, raw(252), tree]));
        assert!(!binds_as(&packs, &[list, raw(251), raw(252), raw(253), tree]) && !binds_as(&packs, &[list, raw(252), raw(253)]) && !binds_as(&packs, &[list, [4, 2, 255, 255], raw(252), raw(253), tree]));
        assert!(!binds_as(&[list, tree], &[list, raw(255), tree]) && !binds_as(&packs, &[list, [4, 1, 252, 300], tree]) && binds_as(&[list, tree], &[list, tree]));
    }

    /// Both forms run in the place of the pack's: they are its source, compiled as its is for an AMD card, but for the test. (Of the shortest of the three.)
    #[test]
    fn the_forms_with_other_leaves_bind_what_the_packs_does() {
        let Some(packs) = leaves::packs_form("693d1d787d4a22eb") else { return };
        let there = declared(&packs).unwrap();
        for leaves in [SunLeaves::Checked, SunLeaves::Solid] {
            let forms = leaves_for(Some(true), leaves);
            let one = on(all(false, &EXACT_LAMPS).chain(forms), 0x693d_1d78_7d4a_22eb, Stage::Compute, &packs).unwrap_or_else(|| panic!("{leaves:?}: {there:?}"));
            assert!(traces(one) && one != &packs[..] && one.len() < packs.len() + 20_000, "{leaves:?}: {} and {} bytes", one.len(), packs.len());
        }
        // (A pack for a card without rays keeps its own.)
        assert!(on(all(false, &EXACT_LAMPS).chain(leaves_for(Some(true), SunLeaves::Solid)), 0x693d_1d78_7d4a_22eb, Stage::Compute, EXACT_LAMPS[0].1[1]).is_none());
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
