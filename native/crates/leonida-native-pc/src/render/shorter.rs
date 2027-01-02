//! Programs of the game in a shorter form that draws the same picture (origin: NOTICE.md).
//!
//! The pack has the translation of each of the game's programs. For those in `shorter/list.rs` there is a source in `shaders/shorter` that comes to
//! the same values with less work, and it runs in the translation's place. It reads by register, so all depends on the registers meaning what they
//! meant when it was written. Three things have to hold, or the pack's own runs ([`Shorter::fits`]):
//! * the binding data the pack has for the program is, byte for byte, what the source was written against (its BLAKE3 is in the list);
//! * both declare the same signatures: what a mesh program hands on is what the pixel program behind it takes;
//! * it declares nothing to bind, and asks nothing of the card, that the pack's own does not (one for NVIDIA alone may use waves: all of those cards have them).
//!
//! A pack of another kind of card, one made by another version, or a program of ours in the pack therefore keeps what it has. A driver that refuses
//! one gets the pack's ([`super::pack::Pack::own`]).
//!
//! On with NVIDIA's cards, where water, fog and the lights of the night were compared in the game (RTX 4060: the same pictures, no gain above the noise).
//! Two mesh programs were here once, 2ee026ab and 321d411b. With them huge triangles lay in the shadows a lamp keeps on an RTX 3090, and its light went out
//! by halves (21 of 33 pictures of one place, 0 of 34 without the two); two RTX 50 cards never had it. Likely, not proven: each wave of theirs said its own
//! count of vertices and triangles, and the card goes by the first thread of the whole group. A program here says one count that all of a group have.
//! Five of the compute programs, whose sources are the usual engine's (`shaders/replace` there), were timed beside the pack's own off the game, with
//! made-up inputs (RTX 4070 Laptop, `shorter/alike.rs`): the local exposure's grid (fd465200) -53 %, the sun's shadow outside the cascades (65de113e,
//! 804b342c) -35 to -67 %, the bins of rays (2809db6c, 9d1d228b) -69 to -88 %. The bins and the grid come out the same bit for bit. The shadow is what the
//! game's own arithmetic gives; the pack's has fast floats for these cards, and up to 0.07 % of its pixels end on other last bits.
//! Twelve more were timed in the same way, and come out the same bit for bit: 10efcf59 -92 %, 11eeb27c -73 %, 34d88edf -46 to -66 %, 3811b073 -54 %,
//! 17e73620 -49 %, d3e5b737 -42 to -48 %, 3d002bca -40 %, 764ca63d -35 %, 291822a2 -31 %, f753697c -19 %, 87bf9e3f -11 to -16 %, 51e19585 -12 to -17 %.
//! Two come out the same but where the pack's own cannot be held to its last bit. 7ddd1b51, -74 %: with a ball of fog bent by 0.00001 two cells of 786432,
//! within 0.07 % of its edge, went the other way. 8cb27ccf, -33 %: a light without end gives no number in the pack's own, and counts for nothing in ours,
//! as by the title's rule.
//! The sun's shadow in the tiles that are lit in part (be6ce5d8), -77 %, is the title's arithmetic where the pack's own is not: beside a pack made without fast
//! floats (`LEONIDA_NATIVE_FAST_FP=0`) every word is the same. Beside the usual one 1 to 3 % of the words end on other last bits, and up to 21 pixels of 131072
//! differ by more than a step of a half float. Its form for what stands behind things that let coloured light through (922e1d0e), -74 to -78 %, is the same
//! source with a switch, and of it all of this holds too (up to 32 pixels).
//! So are the two halvings of the picture for the glow (84cab312, -16 %, and 93cbd0fb, -14 %), which have the colour and the weight of a sample side by side.
//! The tiled lighting of most surfaces, with the sun and without it, and both with a layer that lets light through (1cd9bc63, 48e74d16; a9a0b814, 1702071f),
//! is written to hold few values at a time and asks a lamp first whether it reaches the pixel: -51 to -54 % with 32 lamps to a tile, -56 % with 96, -38 to -46 %
//! with 8, 3 % and more without any; for 48e74d16, of which the pack has a form of ours already, -26 to -28 % where there are lamps. Its sums are taken in another
//! order. Beside a pack made without fast floats up to 19 of a million pixels differ by more than a thousandth of themselves (the pack's own: up to 11), none by
//! more than 0.6 % (the pack's own: 1.4 %), and each has a number that has one there.
//! The clothes and skin of people (1b76b94a, 5ab3a670, 06d8cea6; 94d28115; addd6405, with holes; c51614f3; 62f761fb, 87649fe3) come from one source, which reads a layer
//! where it lies: -22 to -48 %. (Pairs with the last three ran packed, [`super::packed`], and are usual ones with these.) What is written is within a step of a 16-bit number of the
//! pack's own, in whole and in split quads (`front own` of a recipe hands them their values). Two more with holes (3847458f, ee8a4445) stay as they are: they leave at a
//! hole, and what stands beside it depends on values of pixels that are gone. They are built with -Gis: what keeps noughts from being divided by is asked as it stands. The pack's own, made
//! with fast floats, has lost some of those questions and writes no number where a pivot is nought or one or a thread has no direction; these do not
//! (`alike/c51614f3ef3daea4-noughts.txt`).
//! The paint of cars (b3d05023, 345dcf88, 81f23cdc with detail maps; 3bdb7917, 687c4d95, 166fb96b, 0d28ae16, 8866d7d1, 7333603e without) asks once what
//! kind of surface a pixel is, and not for each kind in turn: -35 %, with the same words as the pack's own in all six targets. (These pairs ran packed too.)
//! One light without a shadow (c94c4c7b) goes by its reach before it reads the surface: -23 % where it reaches every pixel, -64 % where it reaches some. What it
//! writes is as far from the pack's own as a pack made without fast floats.
//! A sixth (940c2635, the light from the probes for what light goes through) has the values of the game's own arithmetic too, for 7 to 12 % less where
//! surfaces are large and nothing less where every pixel is another one.
//! A seventh (34fb51b8, the light that bounces) is the pack's own source as it is now, for packs made before it: it reads the light round a point four
//! places at a time, for 4 to 18 % less, and writes the same words.
//! Two mesh programs, the foliage of props without and with bones (adc5c689, 89a62261), work the wind out once for a thing and not in every thread. They hand on the
//! triangles and vertices of the pack's, bit for bit (`alike/mesh.rs`; where a vertex was in the frame before is a last bit off in a few of ten thousand), for
//! a third to three fifths less than the pack's two-lane form where there is wind. (Of their layout, and of what they take beside the pack's plain one, see below.)
//! A third (da22b2ad, rigid things behind a clip plane) has four vertices to a thread and its reads in stages: 41 % less than the pack's, where the one before it
//! had 17 (other cards keep that one); places, clip distances and colours are bit for bit the pack's. Coordinates and directions end on other last bits, in fewer vertices than before.
//! Two more (0a2ea81c and 29f7805f, things hung on bones) ask for all they can at a time. They have a packed form as well ([`packed`]), for the pack's pairs run
//! packed and what is handed on weighs most: 3 to 37 % and 19 to 24 % less than the pack's packed form, with the same values bit for bit.
//! The shadows of the foliage with bones (9b330a4c, and ff2afa5e, whose leaves flutter) share the wind in the same way.
//! Seven more rigid ones have four vertices to a thread and all their reads in front: 9bfc2a16, 8f690b0f, 41746154, 3a087a87, 89036e16, ba8d52f4 and cf43bdbf take
//! 25 to 53 % less than the pack's, and packed 28 to 54 % less than its packed form, with the same words (made-up draws with a real pixel program behind, RTX 4070 Laptop).
//! Fifteen that draw rigid things into the depth and the shadow maps (`rigid_depth_one.hlsli`, `rigid_depth_many.hlsli`) keep back what cannot be in the picture they draw: a group
//! hands on nothing if the box of its thing, or all its vertices, lie beyond one side of that very picture, which for a shadow is the light's. What is merely in front or behind is
//! handed on, for a shadow falls from there. Of what the pack's hand on, every triangle whose corners are not all beyond one and the same side is there, word for
//! word (`beside` in `alike/mesh.rs`: views from anywhere, a light's far and near). 12 to 24 % less where nearly all is in the picture, 17 to 61 % where most is not.
//! Three more shadows of foliage do so too (55157e53 and 93b71eca, props that stand still; 910b4be0, with bones, by a lamp), and plants that sway in layers, in the
//! picture (903776ba), and that flutter or lean over as a whole (ca2eb17e).
//! All nine of them have groups of 32 threads that take four vertices each (`foliage_mesh.hlsli`), and what the group needs but once is read once, in front: 8 to
//! 34 % less than the pack's without wind, 46 to 86 % less in wind (one draw of 910b4be0 16 to 18 %, plants that lean as a whole 10 to 24 %), 32 to 81 % with sixteen things to a
//! group. With 32 things of three vertices it is 6 to 59 %, but for 9b330a4c, which takes 2 to 6 % more there.
//! Every place and every triangle is the same. Word for word the same are the seven of props; of 903776ba a direction ends on another last bit of its half in a few of ten
//! thousand vertices, and of ca2eb17e the place of the frame before on other last bits of its floats, in most draws in a few vertices, of plants that lean in one of twenty.
//! fd08d25a is 0a2ea81c with a second set of directions: 23 to 39 % less, packed 10 to 38 % less than the pack's packed form.
//! Rigid things in layers that fade with distance (`rigid_layers.hlsli`, four vertices to a thread): 3e6992c0, 34 % less, and 792314ea, 31 to 32 %, with the same words. Cards of
//! other makers keep the form 792314ea had before.
//!
//! With Intel's cards a few compute programs are on: those that count on nothing an NVIDIA card does (no number of lanes, no order among threads, no `fast` flag
//! by which a driver may take sums apart) and came out the same bit for bit as what the pack has there. Held against the pack of Intel's Arc A cards, on an RTX 4070
//! Laptop: 10efcf59 -89 to -92 %, 2809db6c -71 to -85 %, 9d1d228b -73 to -88 %, fd465200 -53 %. No Intel or AMD card was timed. The first three work with whole numbers and with the
//! least and greatest of some, and would do for AMD's cards too; that pack's own asks for waves of 64 lanes and did not run beside them here, two of the three are longer than what the
//! pack of an RX 6000 has, and nobody has run them on a Radeon: so none is on there (`ON_AMD`). Intel's cards have five more:
//! * d3e5b737, the lights of each cell, with what the program read in a street by night and by day (117 and 60 lights, most of them cones), and with made-up
//!   lights. The packs of NVIDIA's and Intel's cards part at one thing alone: a tube whose axis is nought, endless or no number. By the game's own rule it is in
//!   reach of every cell; the clean-up NVIDIA's pack gets has a least number before the root (`lean_simplify_legacy_muls`), and without its four such bounds that
//!   pack's program comes to what Intel's does. No light of the two scenes had such an axis. Each card's form goes as its pack (`AS_WRITTEN`);
//! * 2f03a2df, depth and what stands in a tile, with made-up pictures. It counts on waves of 32 as the pack's own does, and says so. NVIDIA's form and pack write
//!   a depth of nought with a sign where Intel's has none, so there are two forms here as well;
//! * b22a16a1, a matrix by a vector in numbers of 16 bits, with made-up ones: two barriers for the 20 of the pack's. NVIDIA's cards keep the pack's own, which
//!   rounds less often and ends on other last bits;
//! * 65de113e and 804b342c come to the game's own arithmetic bit for bit (a pack made with `LEONIDA_NATIVE_FAST_FP=0`). The pack's own has fast floats, with
//!   which a driver may end on other last bits: ours stays within what the pack leaves it.
//!
//! What the others are left out for:
//! * 3811b073, 4fb41636 and 7ddd1b51 come out otherwise for odd inputs (nought, endless, no number), 3811b073 with no number where the pack's has one;
//! * 3d002bca and f753697c do as the program in NVIDIA's pack, which leaves out what rounds to 16 bits on the way: that of other packs rounds;
//! * 940c2635 has other binding data there; 34fb51b8 is the pack's own already; 5c6224a6 and bfad8c67 want waves of 32, and 3e28ebd6 takes a table's place
//!   from the first lane;
//! * 3b471c12, 4e65e428, 565cc0b3, 68029c67, 84cab312, 8f9eb68d, 9146291b, 93cbd0fb and e6d8226a were never held against the pack's own off the game.
//!
//! A Mac's card (`ON_A_MAC`) has those compute programs that were set beside its own pack's on an M4 Max, under Wine and Apple's D3DMetal. The same words, but for numbers so small
//! that Metal makes nought of them: 10efcf59 -89 %, 11eeb27c -63 %, 2809db6c -80 to -91 %, 34d88edf -30 to -62 %, 3811b073 -50 %, 4fb41636 -24 %, 764ca63d -40 %, 7ddd1b51 -89 %,
//! 87bf9e3f -13 to -23 %, 9d1d228b -77 to -90 %, d3e5b737 -47 to -58 %. Others end on other last bits, and a few words in a hundred thousand are more than a step of a half float apart:
//! 17e73620 -63 %, 2f03a2df -55 %, 65de113e -62 to -69 %, 804b342c -61 to -72 %, 8cb27ccf -28 %, 922e1d0e -69 to -72 %, be6ce5d8 -64 %, fd465200 -47 %; of 291822a2, -39 %, it is one in
//! a hundred, all of them below 0.0002. Left out there: 84cab312 and 93cbd0fb are slower (+4 and +49 %), 3d002bca, 51e19585 and f753697c no quicker; the lighting in tiles
//! (1cd9bc63, 48e74d16, 1702071f, a9a0b814) has other binding data in that pack.
//!
//! So has all that draws: that pack gives no program the word of nought NVIDIA's have (`native/pack/README.md`, "Constants at rows the driver does not know"). With the word put in
//! between, 124 of these forms fit it, and they were tried there on 2 January 2027 by the same flight through the town, two passes each. The pack's own: 38.1 and 38.0 frames a second.
//! The pixel programs: 37.3 and 37.4, and 38.1 and 38.1 once they read their constants at rows that are known and are built without -Gis. The mesh programs: 37.4 and 37.1, and so built 37.3
//! and 37.5. Nothing is gained, so none of them is on there.
//!
//! Of many more of the game's programs the pack's code is, word for word, that of one of these, and so is what they bind. 31 have rows of their own; the others are found
//! in the pack by the digest it has of both (`Pack::shorter_name`), and with NVIDIA's cards ours runs in their place too. Left out are mesh programs the pack has a packed
//! form of where ours has none: what is handed on weighs more.
//!
//! The tiled lighting (1cd9bc63, 48e74d16, a9a0b814, 1702071f) has a form for the other cards too: the same source, with what the packs of AMD's and Intel's
//! cards bind, which is one and the same for all of them (`OTHER_CARDS`), and its sums as they stand there. It asks for no number of lanes, as those packs' own
//! does not: the pixels of a wave go through the lights of all of them together, and each takes its own. In the text it is 32 to 37 % shorter than the programs
//! in the packs of AMD's cards, 35 to 40 % than those in Intel's. That says nothing of its time: no such card has run it, so it is on with none by itself.
//! `LEONIDA_NATIVE_SHORTER=0` turns them off, `=1` on, `=<hash>[,...]` all but those named; `=lighting`: those that are on by themselves with the card, and the
//! tiled lighting, `=+<hash>[,...]`: and those named. Of what these two ask for the journal names each the first time it goes into a pipeline.
//! Anything else counts as if it were not set, and the journal says so.
use std::sync::{Mutex, OnceLock, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use super::desc::Stage;
use super::renewed::{declared, part};

const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;
const APPLE: u32 = 0x106b;

struct Shorter {
    hash: u64,
    stage: Stage,
    /// The first eight bytes of the BLAKE3 of the binding data, as they are read.
    binds: u64,
    /// It counts on waves of 32, or on how these cards round.
    nvidia: bool,
    code: &'static [u8],
    /// What it says of the pack's general mends: the name, and why it needs none.
    #[cfg(test)]
    mends: &'static [(&'static str, Option<&'static str>)],
}

macro_rules! shorter {
    (@why) => { None };
    (@why $why:literal) => { Some($why) };
    ($(($hash:literal, $stage:ident, $binds:literal, $nvidia:literal, $name:literal, $profile:literal, $source:literal, [$($more:literal),*] $(, [$($mend:ident $(: $why:literal)?),*])?)),* $(,)?) => {
        &[$(Shorter {
            hash: $hash,
            stage: Stage::$stage,
            binds: $binds,
            nvidia: $nvidia,
            code: include_bytes!(concat!(env!("OUT_DIR"), "/shorter-", $name, ".dxil")),
            #[cfg(test)]
            mends: &[$($((stringify!($mend), shorter!(@why $($why)?))),*)?],
        }),*]
    };
}

static ALL: &[Shorter] = include!("shorter/list.rs");
/// Mesh programs again, which hand on their 16-bit values two to a dword ([`super::packed`]).
static ALL_PACKED: &[Shorter] = include!("shorter/packed.rs");

/// Every program there is one for on an NVIDIA card.
#[cfg(test)]
pub(super) fn all() -> Vec<(u64, Stage)> {
    on_a_card(true, ALL).map(|s| (s.hash, s.stage)).collect()
}

/// Those that are on with AMD's cards where nothing is said: none yet. Three were meant to be from 1 January 2027 on and never ran there, for whose card it is
/// was said too late. Each comes back once somebody has timed it on a Radeon.
const ON_AMD: &[u64] = &[];
/// And with Intel's (see the module).
const ON_INTEL: &[u64] = &[
    0x10ef_cf59_eb60_cca7, 0x2809_db6c_31de_483d, 0x2f03_a2df_1050_3cef, 0x65de_113e_23fa_4fdd, 0x804b_342c_b4b9_d1e9, 0x9d1d_228b_02e5_6a96,
    0xb22a_16a1_7897_6e1b, 0xd3e5_b737_ea7c_c150, 0xfd46_5200_3220_8bed,
];
/// With a Mac's, which takes the rows made for NVIDIA's: its card has 32 lanes to a wave as well. Each was set beside the pack's own on an M4 Max (see the module).
const ON_A_MAC: &[u64] = &[
    0x10ef_cf59_eb60_cca7, 0x11ee_b27c_2d15_980d, 0x17e7_3620_4a05_a105, 0x2809_db6c_31de_483d, 0x2918_22a2_79c0_7067, 0x2f03_a2df_1050_3cef,
    0x34d8_8edf_583f_3778, 0x3811_b073_4e38_9cd6, 0x4fb4_1636_9fc5_0b6e, 0x65de_113e_23fa_4fdd, 0x764c_a63d_aec9_c616, 0x7ddd_1b51_1732_d145,
    0x804b_342c_b4b9_d1e9, 0x87bf_9e3f_2bf2_f052, 0x8cb2_7ccf_2d50_c606, 0x922e_1d0e_e1e1_9a85, 0x9d1d_228b_02e5_6a96, 0xbe6c_e5d8_49d5_1127,
    0xd3e5_b737_ea7c_c150, 0xfd46_5200_3220_8bed,
];
/// The tiled lighting: what `lighting` stands for.
const LIGHTING: [u64; 4] = [0x1cd9_bc63_4417_a981, 0x48e7_4d16_cbfa_45e3, 0xa9a0_b814_cd93_8ec0, 0x1702_071f_810b_ed34];
/// Those that are for other cards alone: the one in NVIDIA's pack ends on other last bits.
const NOT_ON_NVIDIA: &[u64] = &[0xb22a_16a1_7897_6e1b];

/// Those an RTX 50 does without where nothing is said: nobody has seen one compile them. Of the usual engine's versions of the same two, other sources, the
/// compiler of drivers 616.00 to 620.99 saw no end on these cards (`LEONIDA_NVIDIA_SHADOW_REPLACE`).
const NOT_ON_RTX50: &[u64] = &[0xbe6c_e5d8_49d5_1127, 0x922e_1d0e_e1e1_9a85];

/// The renderer's card takes the rows made for NVIDIA's: one of theirs, or a Mac's.
static ON_NVIDIA: AtomicBool = AtomicBool::new(false);
/// Whose it is.
static VENDOR: AtomicU32 = AtomicU32::new(0);
static ON_RTX50: AtomicBool = AtomicBool::new(false);

/// Says whose card the renderer draws with, before the first program is asked for. A `mac`'s says it is AMD's.
pub(super) fn drawn_with(vendor: u32, rtx50: bool, mac: bool) {
    ON_RTX50.store(rtx50, Relaxed);
    ON_NVIDIA.store(vendor == NVIDIA || mac, Relaxed);
    VENDOR.store(if mac { APPLE } else { vendor }, Relaxed);
}

/// Which are not to run.
#[derive(Debug, PartialEq, Eq)]
enum Off {
    None,
    All,
    Some(Vec<u64>),
    /// All but these.
    AllBut(&'static [u64]),
    /// All but these, which are on by themselves, and those that were asked for besides.
    With(&'static [u64], Vec<u64>),
}

impl Off {
    /// `vendor`: whose card, for where nothing is said.
    fn read(value: Option<&str>, vendor: u32, rtx50: bool) -> Self {
        match tidy(value.unwrap_or_default()).as_str() {
            "1" | "on" | "true" | "yes" => Self::None,
            "" if vendor == NVIDIA && rtx50 => Self::Some(NOT_ON_RTX50.to_vec()),
            "" if vendor == NVIDIA => Self::None,
            "" if vendor == AMD => Self::AllBut(ON_AMD),
            "" if vendor == INTEL => Self::AllBut(ON_INTEL),
            "" if vendor == APPLE => Self::AllBut(ON_A_MAC),
            "" | "0" | "off" | "false" | "no" => Self::All,
            "lighting" => Self::besides(LIGHTING.to_vec(), vendor, rtx50),
            named => match programs(named) {
                Some((true, more)) => Self::besides(more, vendor, rtx50),
                Some((false, out)) => Self::Some(out),
                None => Self::read(None, vendor, rtx50),
            },
        }
    }

    /// What is on by itself, and `more`.
    fn besides(more: Vec<u64>, vendor: u32, rtx50: bool) -> Self {
        match Self::read(None, vendor, rtx50) {
            Self::AllBut(on) => Self::With(on, more),
            Self::Some(mut out) => {
                out.retain(|hash| !more.contains(hash));
                if out.is_empty() { Self::None } else { Self::Some(out) }
            }
            Self::All => Self::With(&[], more),
            all => all,
        }
    }

    fn has(&self, hash: u64) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Some(named) => named.contains(&hash),
            Self::AllBut(on) => !on.contains(&hash),
            Self::With(on, more) => !on.contains(&hash) && !more.contains(&hash),
        }
    }
}

/// Whether it is known whose card draws ([`drawn_with`]).
#[cfg(test)]
pub(super) fn is_known() -> bool {
    VENDOR.load(Relaxed) != 0
}

/// What `LEONIDA_NATIVE_SHORTER` says, without what a hand leaves around it.
fn tidy(value: &str) -> String {
    value.trim_matches(|c: char| c == ',' || c.is_whitespace()).to_ascii_lowercase()
}

/// The programs of a list, and whether they are asked for besides those that are on (`+`) or are to be left out. `None` if anything in it is no program's 16
/// digits: "all but" a slip of the pen would be all there are, on a card that has run none of them.
fn programs(named: &str) -> Option<(bool, Vec<u64>)> {
    let besides = named.starts_with('+');
    let list = if besides { named.replace('+', "") } else { named.to_owned() };
    let hash = |n: &str| {
        let digits = n.trim().trim_start_matches("0x");
        u64::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 16)
    };
    Some((besides, list.split(',').map(hash).collect::<Option<_>>()?))
}

/// How many of the game's programs run in a shorter form on a card.
fn count_of(nvidia: bool, off: &Off) -> usize {
    on_a_card(nvidia, ALL).filter(|s| !off.has(s.hash)).map(|s| s.hash).collect::<std::collections::BTreeSet<_>>().len()
}

/// The same back, for the journal.
fn listed(hashes: &[u64]) -> String {
    hashes.iter().map(|hash| format!("{hash:016x}")).collect::<Vec<_>>().join(", ")
}

/// Whether a value is one of the words or a list of programs. What is neither counts as if nothing were said.
fn is_understood(value: &str) -> bool {
    let said = tidy(value);
    ["", "1", "on", "true", "yes", "0", "off", "false", "no", "lighting"].contains(&said.as_str()) || programs(&said).is_some()
}

fn off() -> &'static Off {
    static OFF: OnceLock<Off> = OnceLock::new();
    OFF.get_or_init(|| {
        debug_assert!(cfg!(test) || VENDOR.load(Relaxed) != 0, "asked before it is known whose card draws");
        let value = std::env::var("LEONIDA_NATIVE_SHORTER").unwrap_or_default();
        if !is_understood(&value) {
            tracing::warn!("PC renderer: LEONIDA_NATIVE_SHORTER={value:?} is neither one of its words nor a list of programs of 16 digits: it counts as if it were not set");
        }
        let off = Off::read(Some(&value), VENDOR.load(Relaxed), ON_RTX50.load(Relaxed));
        match &off {
            Off::All | Off::AllBut([]) => {}
            Off::AllBut(on) => tracing::info!("PC renderer: {} programs of the game in a shorter form, those that are on with this kind of card (LEONIDA_NATIVE_SHORTER=0: none, =1: all there are)", on.len()),
            Off::With(on, more) => {
                let all = on.len() + more.iter().filter(|hash| !on.contains(hash)).count();
                tracing::info!("PC renderer: {all} programs of the game in a shorter form: {} that are on with this kind of card, and {} that LEONIDA_NATIVE_SHORTER asks for ({})", on.len(), more.len(), listed(more));
            }
            // (A `+` forgotten before a list makes nearly all there are out of a few, on a card that may have run none: so it says how many.)
            Off::Some(out) => tracing::info!("PC renderer: {} programs of the game in a shorter form: ALL there are for this card, but for {} (with a + before a list LEONIDA_NATIVE_SHORTER asks for those alone, beside what is on by itself)", count_of(ON_NVIDIA.load(Relaxed), &off), listed(out)),
            Off::None => tracing::info!("PC renderer: {} programs of the game in a shorter form, all there are for this card", count_of(ON_NVIDIA.load(Relaxed), &off)),
        }
        off
    })
}

/// A program's signature: stream, name, index, meaning, type, register, components, precision of each entry.
type Signature = Vec<(u32, Vec<u8>, [u32; 6])>;

pub(super) fn signature(code: &[u8], name: &[u8; 4]) -> Option<Signature> {
    let Some(part) = part(code, name) else { return Some(Vec::new()) };
    let word = |at: usize| Some(u32::from_le_bytes(part.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let mut out = (0..word(0)? as usize)
        .map(|n| {
            let at = |field: usize| word(8 + 32 * n + 4 * field);
            let text = part.get(at(1)? as usize..)?;
            let text = text.split(|&b| b == 0).next()?.to_ascii_uppercase();
            // (Of the components those it has, not which of them are read: a shorter program may leave one out.)
            Some((at(0)?, text, [at(2)?, at(3)?, at(4)?, at(5)?, at(6)? & 0xff, at(7)?]))
        })
        .collect::<Option<Signature>>()?;
    out.sort_unstable();
    Some(out)
}

/// What a program asks of a card (`D3D_SHADER_REQUIRES_...`).
fn asks(code: &[u8]) -> u64 {
    part(code, b"SFI0").and_then(|p| p.first_chunk()).map_or(0, |b| u64::from_le_bytes(*b))
}

/// What every NVIDIA card with ray tracing can do, so a program for them alone may ask for it where the pack's own does not: waves
/// (`D3D_SHADER_REQUIRES_WAVE_OPS`).
const ALL_OF_NVIDIA: u64 = 0x4000;

impl Shorter {
    /// Whether it may run in the place of `code`, which binds what `bindings` says.
    fn fits(&self, bindings: &[u8], code: &[u8]) -> bool {
        self.why_not(bindings, code).is_none()
    }

    /// What keeps it from that.
    fn why_not(&self, bindings: &[u8], code: &[u8]) -> Option<&'static str> {
        if blake3::hash(bindings).as_bytes()[..8] != self.binds.to_be_bytes() {
            Some("other binding data")
        } else if asks(self.code) & !(asks(code) | if self.nvidia { ALL_OF_NVIDIA } else { 0 }) != 0 {
            Some("it asks more of the card")
        } else if ![b"ISG1", b"OSG1", b"PSG1"].iter().all(|name| signature(self.code, name).is_some_and(|own| Some(own) == signature(code, name))) {
            Some("another signature")
        } else if !declared(code).zip(declared(self.code)).is_some_and(|(there, own)| own.iter().all(|d| there.contains(d))) {
            Some("it binds what the pack's does not")
        } else {
            None
        }
    }
}

/// Every program there is one for on this card, for what the game has under further hashes (`Pack::shorter_name`). With other cards than NVIDIA's those stay as they are.
pub(super) fn names() -> impl Iterator<Item = (u64, Stage)> {
    let nvidia = ON_NVIDIA.load(Relaxed);
    on_a_card(nvidia, ALL).filter(move |_| nvidia).map(|s| (s.hash, s.stage))
}

/// Whether mesh program `hash` is there in a packed form too.
pub(super) fn has_packed(hash: u64) -> bool {
    ALL_PACKED.iter().any(|s| s.hash == hash)
}

/// The shorter code of program `hash`, of which a pack has `code` and `bindings`.
pub(super) fn of(hash: u64, stage: Stage, bindings: &[u8], code: &[u8]) -> Option<&'static [u8]> {
    let runs = on(ON_NVIDIA.load(Relaxed), off(), ALL, hash, stage, bindings, code)?;
    if let Some(line) = told_once(off(), hash, stage) {
        tracing::info!("{line}");
    }
    Some(runs)
}

/// What the journal says the first time a program that was asked for besides those that are on goes into a pipeline: who tries one is to see that it is
/// there.
fn told_once(off: &Off, hash: u64, stage: Stage) -> Option<String> {
    static TOLD: Mutex<Vec<(u64, Stage)>> = Mutex::new(Vec::new());
    let Off::With(_, more) = off else { return None };
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    (more.contains(&hash) && !told.contains(&(hash, stage))).then(|| {
        told.push((hash, stage));
        format!("PC renderer: {} program {hash:016x} goes into a pipeline in its shorter form (LEONIDA_NATIVE_SHORTER)", super::pack::name(stage))
    })
}

/// The same of mesh program `hash` with its 16-bit values two to a dword, of which a pack has `code` in that form.
pub(super) fn packed(hash: u64, bindings: &[u8], code: &[u8]) -> Option<&'static [u8]> {
    on(ON_NVIDIA.load(Relaxed), off(), ALL_PACKED, hash, Stage::Mesh, bindings, code)
}

/// Whether `code`, which runs as mesh program `hash`, is one of these that there is in a packed form too.
pub(super) fn is_also_packed(hash: u64, code: &[u8]) -> bool {
    let has = |all: &[Shorter], is: &dyn Fn(&Shorter) -> bool| all.iter().any(|s| s.hash == hash && s.stage == Stage::Mesh && is(s));
    has(ALL_PACKED, &|_| true) && has(ALL, &|s| s.code == code)
}

/// Says once which of those that are on the pack leaves aside, and why. `there`: the binding data and the code it has for a program, if a shorter one
/// would run in its place.
pub(super) fn say_left_out<'a>(there: impl Fn(u64, Stage) -> Option<(&'a [u8], &'a [u8])>) {
    let out = left_out(ON_NVIDIA.load(Relaxed), off(), ALL, there);
    if !out.is_empty() {
        tracing::info!("PC renderer: shorter forms left aside, the pack's programs are not those they were written for: {}", out.join(", "));
    }
}

fn left_out<'a>(nvidia: bool, off: &Off, all: &[Shorter], there: impl Fn(u64, Stage) -> Option<(&'a [u8], &'a [u8])>) -> Vec<String> {
    on_a_card(nvidia, all).filter(|s| !off.has(s.hash)).filter_map(|s| {
        let (bindings, code) = there(s.hash, s.stage)?;
        Some(format!("{:016x} {:?} ({})", s.hash, s.stage, s.why_not(bindings, code)?))
    }).collect()
}

/// Another name when others of these run: a preparation from before has their pipelines with other programs ([`super::prepare`]).
pub(super) fn named() -> super::compiled::Name {
    named_by(ON_NVIDIA.load(Relaxed), off(), &[ALL, ALL_PACKED])
}

fn named_by(nvidia: bool, off: &Off, lists: &[&[Shorter]]) -> super::compiled::Name {
    use super::compiled::{NAMELESS, name};
    let mut run = lists.iter().flat_map(|all| on_a_card(nvidia, all)).filter(|s| !off.has(s.hash)).peekable();
    // (The word is there since a program runs under all the hashes the game has it under.)
    let begins = if nvidia && run.peek().is_some() { name(NAMELESS, b"and its twins") } else { NAMELESS };
    run.fold(begins, |of, s| name(name(of, &s.hash.to_le_bytes()), blake3::hash(s.code).as_bytes()))
}

/// Those of `all` for a card. Of a program with two rows NVIDIA's cards have the first and others the second.
fn on_a_card(nvidia: bool, all: &[Shorter]) -> impl Iterator<Item = &Shorter> {
    let may = move |s: &Shorter| if nvidia { !NOT_ON_NVIDIA.contains(&s.hash) } else { !s.nvidia };
    all.iter().enumerate().filter(move |(n, s)| may(s) && !all[..*n].iter().any(|o| (o.hash, o.stage) == (s.hash, s.stage) && may(o))).map(|(_, s)| s)
}

fn on(nvidia: bool, off: &Off, all: &'static [Shorter], hash: u64, stage: Stage, bindings: &[u8], code: &[u8]) -> Option<&'static [u8]> {
    let one = on_a_card(nvidia, all).find(|s| s.hash == hash && s.stage == stage)?;
    (!off.has(hash) && one.fits(bindings, code)).then_some(one.code)
}

#[cfg(test)]
mod alike;
#[cfg(test)]
mod assembled;
#[cfg(test)]
mod front;
#[cfg(test)]
mod listing;
#[cfg(test)]
mod told;

#[cfg(test)]
mod tests {
    use super::listing::Listing;
    use super::*;

    #[test]
    fn each_is_there_once_and_whole() {
        for (n, s) in ALL.iter().enumerate() {
            assert!(s.code.starts_with(b"DXBC") && u32::from_le_bytes(s.code[24..28].try_into().unwrap()) as usize == s.code.len(), "{:016x}", s.hash);
            // (Twice only where the first is for NVIDIA's cards and the second for the others.)
            let before: Vec<bool> = ALL[..n].iter().filter(|o| (o.hash, o.stage) == (s.hash, s.stage)).map(|o| o.nvidia).collect();
            assert!(before.is_empty() || (before == [true] && !s.nvidia), "{:016x} twice", s.hash);
            // (A form for the quad mask compiled without its switch is the other form: it leaves no pixel out, and reads its words where that one has them.)
            assert!(ALL[..n].iter().all(|o| o.hash != s.hash || o.code != s.code), "{:016x}: {:?} has the code of its other form", s.hash, s.stage);
            assert!(declared(s.code).is_some_and(|d| !d.is_empty()), "{:016x}", s.hash);
        }
    }

    /// NVIDIA's driver returns stale values for some of the constants whose row it knows as it compiles a program of a mesh pipeline. So the pack's programs
    /// that draw read every one at its row plus a nought the renderer hands in, but for that nought itself (`pack/README.md`, "Constants at rows the driver
    /// does not know"). What runs in their place has to do the same. (But for what no NVIDIA card ever has: [`the_lighting_finds_its_words_on_other_cards`].)
    #[test]
    fn what_draws_reads_its_constants_as_the_packs_own_does() {
        let named = |s: &&Shorter| (s.stage != Stage::Compute).then(|| Listing::of(s.code).known_rows()).filter(|&n| n > 0).map(|n| format!("{:016x} {:?}: {n}", s.hash, s.stage));
        let wrong: Vec<String> = on_a_card(true, ALL).chain(ALL_PACKED).filter_map(|s| named(&s)).collect();
        assert!(wrong.is_empty(), "constants read at rows the driver knows: {wrong:?}");
    }

    /// The packs of other cards hand in no nought. Where NVIDIA's have it stand the shifts of the raw views, and who took them for a nought would read every
    /// constant at another row. So the lighting for those cards reads the words that are there, and NVIDIA's row those of NVIDIA's packs. (The two tables, the
    /// quad mask, the nought, the shifts. That each stands for what it is taken for shows `alike.rs`, with a pack of such a card.)
    #[test]
    fn the_lighting_finds_its_words_on_other_cards() {
        let words = |nvidia, hash, stage| Listing::of(on_a_card(nvidia, ALL).find(|s| (s.hash, s.stage) == (hash, stage)).expect("a row").code).handed_in();
        for hash in LIGHTING {
            let sun = [0x1cd9_bc63_4417_a981, 0xa9a0_b814_cd93_8ec0].contains(&hash);
            // (Without the sun and the mask everything has a register there, and it looks into no table.)
            assert_eq!(words(false, hash, Stage::Pixel), if sun { vec![Some(8), Some(15)] } else { vec![Some(15)] }, "{hash:016x}");
            assert_eq!(words(false, hash, Stage::Quad), if sun { vec![Some(8), Some(9), Some(15), Some(16)] } else { vec![Some(8), Some(15), Some(16)] }, "{hash:016x}, quad mask");
            // (The nought alone at a row that is named.)
            assert_eq!([Stage::Pixel, Stage::Quad].map(|stage| words(true, hash, stage)), [vec![None, Some(15)], vec![None, Some(16)]], "{hash:016x}, NVIDIA's");
        }
    }

    /// A mend the pack makes in whatever program has the fault does not reach what runs here in the place of one. So each says what it has of those
    /// (`general_mends.rs` of the pack), or why it needs none, and what can be told from its code is held against that.
    #[test]
    fn each_says_what_it_has_of_the_packs_general_mends() {
        macro_rules! general_mends {
            ($(($mend:ident, $since:literal, $cards:literal, $switch:literal, [$($stage:ident),*])),* $(,)?) => { [$((stringify!($mend), &[$(Stage::$stage),*][..])),*] };
        }
        let mends: &[(&str, &[Stage])] = &include!("../../../../pack/crates/leonida-native-pack/src/general_mends.rs");
        let mut wrong = Vec::new();
        for s in ALL.iter().chain(ALL_PACKED) {
            let of_its = |name: &str| mends.iter().any(|(mend, stages)| *mend == name && stages.contains(&s.stage));
            let mut say = |what: String| wrong.push(format!("{:016x} {:?} {what}", s.hash, s.stage));
            s.mends.iter().filter(|m| !of_its(m.0)).for_each(|m| say(format!("speaks of {}, which is no mend for its stage", m.0)));
            let listing = mends.iter().any(|m| m.1.contains(&s.stage)).then(|| Listing::of(s.code));
            for (mend, _) in mends.iter().filter(|m| of_its(m.0)) {
                let fault = listing.as_ref().and_then(|l| match *mend {
                    "Rows" => Some(l.known_rows() > 0),
                    "Level" => Some(l.split_reads() > 0),
                    _ => None,
                });
                let said: Vec<_> = s.mends.iter().filter(|m| m.0 == *mend).map(|m| m.1).collect();
                match (&said[..], fault) {
                    ([], _) => say(format!("says nothing of {mend}: look whether it has the fault, and name the mend in `shorter/list.rs`")),
                    ([None], Some(true)) => say(format!("says it has {mend}, and its code has the fault")),
                    ([Some(_)], Some(false)) => say(format!("says why it is without {mend}, and nothing in its code asks for that")),
                    ([Some(why)], _) if why.len() < 20 => say(format!("gives no reason why it is without {mend}")),
                    ([_], _) => {}
                    _ => say(format!("speaks of {mend} twice")),
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The logarithm of an opacity of nought is endless, and an exponent of nought times that is no number: `x == 0 ? 0 : x * r` keeps it away. Where such a
    /// power is a factor of what a program writes, a driver must not be free to leave that question out. The pack's own have it strict.
    ///
    /// Followed through products and powers alone. A guard behind a sum, or behind branches that join, is not met, though a no-number gets through those as well: on
    /// 2 January 2027 66 such were free, in the tiled lighting and in 9c4c292ae0e257c9.
    #[test]
    fn a_power_that_is_a_pictures_factor_is_strict() {
        let mut met = 0;
        let mut free: Vec<String> = Vec::new();
        for s in ALL.iter().filter(|s| matches!(s.stage, Stage::Pixel | Stage::Quad)) {
            let [guards, of_them_free] = Listing::of(s.code).guards_of_outputs();
            met += guards;
            if of_them_free != 0 {
                free.push(format!("{:016x} {:?}: {of_them_free} of {guards}", s.hash, s.stage));
            }
        }
        assert!(free.is_empty(), "guards in front of an output that a driver may leave out (`-Gis` and `@fused` in `shorter/list.rs`): {free:?}");
        assert!(met > 0, "such guards are found");
        // (Strict, and their `mad`s in one step all the same, as the pack's are.)
        for s in ALL.iter().filter(|s| [0xe5e9_af2b_bd2c_006a, 0xe819_d0b3_1c21_3166, 0xf5dc_2be6_1fb3_6c88].contains(&s.hash)) {
            let [guards, _] = Listing::of(s.code).guards_of_outputs();
            assert!(guards >= 6, "{:016x} {:?}: {guards} guards are found", s.hash, s.stage);
            let [mads, marked] = Listing::of(s.code).mads();
            assert!(mads > 0 && marked == 0, "{:016x} {:?}: {marked} of {mads} `mad`s are marked", s.hash, s.stage);
        }
    }

    /// One stands in for a program that binds and hands on the same, on its own cards, unless it is off.
    #[test]
    fn it_takes_the_place_of_what_binds_the_same_alone() {
        let bindings = b"what it was written against";
        let of = |s: &Shorter| Shorter { binds: u64::from_be_bytes(blake3::hash(bindings).as_bytes()[..8].try_into().unwrap()), ..*s };
        for s in ALL {
            let s = of(s);
            assert!(s.fits(bindings, s.code), "{:016x}", s.hash);
            assert!(!s.fits(&bindings[1..], s.code), "{:016x} with other binding data", s.hash);
        }
        // Another program's code: another interface.
        let (mesh, pixel) = (ALL.iter().find(|s| s.stage == Stage::Mesh).unwrap(), ALL.iter().find(|s| s.stage == Stage::Pixel).unwrap());
        assert!(!of(mesh).fits(bindings, pixel.code) && !of(pixel).fits(bindings, mesh.code));
        // Of a program whose binding data is not known, nothing runs in its place, whatever the card.
        for s in ALL {
            assert!([false, true].iter().all(|&nvidia| on(nvidia, &Off::None, ALL, s.hash, s.stage, bindings, s.code).is_none()), "{:016x}", s.hash);
        }
    }

    /// The light at the rim is a power of one less the cosine: nought where a surface is seen straight on, and the logarithm of that is endless. An exponent of
    /// nought times it is no number, and nothing behind it ends one on the way into the picture. The pack's own asks for that exponent strictly.
    #[test]
    fn the_rims_power_of_nought_is_no_drivers_to_leave_out() {
        for hash in [0x1702_071f_810b_ed34, 0x1cd9_bc63_4417_a981, 0x48e7_4d16_cbfa_45e3, 0xa9a0_b814_cd93_8ec0] {
            let forms: Vec<[usize; 2]> = ALL.iter().filter(|s| s.hash == hash).map(|s| Listing::of(s.code).guarded_powers()).collect();
            assert!(forms.len() >= 2 && forms.iter().all(|&powers| powers == [1, 0]), "{hash:016x}: of so many powers so many ask by a `fast` question: {forms:?}");
        }
    }

    /// The journal names what the pack leaves aside, with the reason: not what runs, what is off, nor what the pack has not.
    #[test]
    fn what_is_left_aside_is_named() {
        let bindings: &[u8] = b"what it was written against";
        let binds = u64::from_be_bytes(blake3::hash(bindings).as_bytes()[..8].try_into().unwrap());
        let (mesh, pixel) = (ALL.iter().find(|s| s.stage == Stage::Mesh).unwrap(), ALL.iter().find(|s| s.stage == Stage::Pixel && !s.nvidia).unwrap());
        let all = [Shorter { binds, nvidia: true, ..*mesh }, Shorter { binds, ..*pixel }];
        let own = |hash: u64, _| Some((bindings, all.iter().find(|s| s.hash == hash).unwrap().code));
        assert!(left_out(true, &Off::None, &all, own).is_empty());
        let other = |hash: u64, _| Some((&bindings[1..], own(hash, Stage::Mesh)?.1));
        let named = |s: &Shorter, why: &str| format!("{:016x} {:?} ({why})", s.hash, s.stage);
        assert_eq!(left_out(true, &Off::None, &all, other), all.each_ref().map(|s| named(s, "other binding data")));
        assert_eq!(left_out(false, &Off::None, &all, other), [named(pixel, "other binding data")]);
        assert_eq!(left_out(true, &Off::Some(vec![pixel.hash]), &all, other), [named(mesh, "other binding data")]);
        assert!(left_out(true, &Off::All, &all, other).is_empty() && left_out(true, &Off::None, &all, |_, _| None).is_empty());
        // The same binding data, but the code of the other of the two.
        let swapped = left_out(true, &Off::None, &all, |hash, _| Some((bindings, if hash == mesh.hash { pixel.code } else { mesh.code })));
        assert!(swapped.len() == 2 && swapped.iter().all(|s| !s.contains("binding data")), "{swapped:?}");
    }

    /// A preparation counts for the programs it was made with.
    #[test]
    fn others_have_another_name() {
        let all = named_by(true, &Off::None, &[ALL]);
        assert_eq!(all, named_by(true, &Off::None, &[ALL]));
        let other = [named_by(true, &Off::All, &[ALL]), named_by(false, &Off::None, &[ALL]), named_by(false, &Off::AllBut(ON_INTEL), &[ALL]), named_by(true, &Off::Some(vec![ALL[0].hash]), &[ALL]), named_by(true, &Off::None, &[&ALL[1..]])];
        assert!(other.iter().all(|o| *o != all));
    }

    /// Of a program with a row for NVIDIA's cards and one for the others each card has its own, and no word of the other's: not in the journal, nor in the
    /// name of what was prepared.
    #[test]
    fn two_rows_of_a_program_are_for_two_kinds_of_card() {
        let bindings: &[u8] = b"what it was written against";
        let binds = u64::from_be_bytes(blake3::hash(bindings).as_bytes()[..8].try_into().unwrap());
        let twice: Vec<[&Shorter; 2]> = ALL.iter().enumerate().filter_map(|(n, s)| Some([ALL[..n].iter().find(|o| (o.hash, o.stage) == (s.hash, s.stage))?, s])).collect();
        assert!(!twice.is_empty());
        for [first, second] in twice {
            let of = |s: &Shorter| Shorter { binds, ..*s };
            let both: &'static [Shorter] = vec![of(first), of(second)].leak();
            // (Each beside what its own cards' pack has: the lighting binds other registers on other cards.)
            let has = |nvidia| on(nvidia, &Off::None, both, first.hash, first.stage, bindings, if nvidia { first.code } else { second.code });
            assert!(has(true) == Some(first.code) && has(false) == Some(second.code), "{:016x}", first.hash);
            for (nvidia, alone) in [(true, &both[..1]), (false, &both[1..])] {
                assert_eq!(named_by(nvidia, &Off::None, &[both]), named_by(nvidia, &Off::None, &[alone]));
                assert_eq!(left_out(nvidia, &Off::None, both, |_, _| Some((&bindings[1..], first.code))).len(), 1);
            }
        }
    }

    #[test]
    fn the_switch_takes_words_and_programs() {
        const SOFTWARE: u32 = 0x1414;
        for vendor in [NVIDIA, AMD, INTEL, APPLE, SOFTWARE] {
            assert_eq!([Some("1"), Some(" ON ")].map(|v| Off::read(v, vendor, false)), [Off::None, Off::None]);
            assert_eq!([Some("0"), Some("off")].map(|v| Off::read(v, vendor, false)), [Off::All, Off::All]);
            let named = Off::read(Some("5c6224a6bc3a4066, 0x9e67b86ced357358"), vendor, false);
            assert!(named.has(0x5c62_24a6_bc3a_4066) && named.has(0x9e67_b86c_ed35_7358) && !named.has(1));
        }
        // What is neither a word nor a list of whole hashes is as if nothing were said, and not all there are.
        for vendor in [NVIDIA, AMD, INTEL, SOFTWARE] {
            for slip in ["ligthing", "+lighting", "lighting, 1cd9bc634417a981", "all", "2", "1cd9bc63", "1cd9bc634417a981, 48e7", "1cd9bc634417a981,,48e74d16cbfa45e3", "+"] {
                assert!(!is_understood(slip) && [false, true].iter().all(|&rtx50| Off::read(Some(slip), vendor, rtx50) == Off::read(None, vendor, rtx50)), "{vendor:x}: {slip}");
            }
            for [slip, meant] in [["Lighting, ", "lighting"], ["+1cd9bc634417a981, +0x48e74d16cbfa45e3,", "+1cd9bc634417a981,48e74d16cbfa45e3"], [" , ", ""]] {
                assert!(is_understood(slip) && Off::read(Some(slip), vendor, false) == Off::read(Some(meant), vendor, false), "{vendor:x}: {slip}");
            }
        }
        // A list leaves out what it names and has all others on; with a `+` it is those alone. The journal says how many.
        let on = |value| count_of(false, &Off::read(Some(value), AMD, false));
        assert_eq!([on(""), on("ligthing"), on("lighting"), on("+1cd9bc634417a981"), on("0")], [ON_AMD.len(), ON_AMD.len(), ON_AMD.len() + 4, ON_AMD.len() + 1, 0]);
        assert!(on("1") > 40 && on("1cd9bc634417a981") == on("1") - 1);
        // (Who asks an RTX 50 for both it goes without has all there are.)
        assert_eq!(Off::read(Some("+be6ce5d849d51127,922e1d0ee1e19a85"), NVIDIA, true), Off::None);
        // Where nothing is said it goes by the card.
        let unsaid = |vendor| [None, Some("")].map(|v| Off::read(v, vendor, false));
        assert_eq!(unsaid(NVIDIA), [Off::None, Off::None]);
        assert_eq!(unsaid(SOFTWARE), [Off::All, Off::All]);
        // An RTX 50 has all but the two nobody has tried there, and those too where somebody asks for them.
        let (rtx50, asked) = (Off::read(None, NVIDIA, true), Off::read(Some("1"), NVIDIA, true));
        let out: Vec<u64> = on_a_card(true, ALL).map(|s| s.hash).filter(|&hash| rtx50.has(hash)).collect();
        assert_eq!((out.len(), out.iter().all(|hash| NOT_ON_RTX50.contains(hash)), asked), (2, true, Off::None));
        for (vendor, grid) in [(AMD, false), (INTEL, true)] {
            assert!(unsaid(vendor).iter().all(|off| off.has(0x2809_db6c_31de_483d) != grid && off.has(0x3b47_1c12_2be7_9b3e) && off.has(0xfd46_5200_3220_8bed) != grid && off.has(0xd3e5_b737_ea7c_c150) != grid), "{vendor:x}");
        }
    }

    /// What runs by itself on a Mac is a compute program with a row among NVIDIA's, each named once; and by that card's number alone.
    #[test]
    fn a_mac_has_the_compute_programs_that_were_set_beside_its_own() {
        for (n, hash) in ON_A_MAC.iter().enumerate() {
            assert!(!ON_A_MAC[..n].contains(hash), "{hash:016x} twice");
            assert!(on_a_card(true, ALL).any(|s| s.hash == *hash && s.stage == Stage::Compute), "{hash:016x}");
        }
        let off = Off::read(None, APPLE, false);
        assert!(off == Off::AllBut(ON_A_MAC) && ON_AMD.iter().all(|hash| !off.has(*hash)) && off.has(0x93cb_d0fb_e56c_13e3) && !ON_A_MAC.iter().all(|hash| !Off::read(None, AMD, false).has(*hash)));
    }

    /// The lighting is on with no card but NVIDIA's until it is asked for, and then beside what the card has by itself.
    #[test]
    fn the_lighting_has_a_word_of_its_own() {
        const SOFTWARE: u32 = 0x1414;
        let (bins, grid) = (0x10ef_cf59_eb60_cca7, 0xfd46_5200_3220_8bed);
        for vendor in [AMD, INTEL, SOFTWARE] {
            let [unsaid, asked, both] = [None, Some(" Lighting "), Some("+3b471c122be79b3e, 0x1cd9bc634417a981")].map(|v| Off::read(v, vendor, false));
            assert!(LIGHTING.iter().all(|&hash| unsaid.has(hash) && !asked.has(hash)), "{vendor:x}");
            assert!(!both.has(0x3b47_1c12_2be7_9b3e) && !both.has(LIGHTING[0]) && both.has(LIGHTING[1]), "{vendor:x}");
            assert!([bins, grid, 0x3b47_1c12_2be7_9b3e].iter().all(|&hash| unsaid.has(hash) == asked.has(hash)), "{vendor:x}");
            // (A preparation counts for what it was made with.)
            let named = [&unsaid, &asked, &both].map(|off| named_by(false, off, &[ALL]));
            assert!(named[0] != named[1] && named[1] != named[2] && named[0] != named[2], "{vendor:x}");
        }
        assert_eq!([Some("lighting"), Some("+3b471c122be79b3e")].map(|v| Off::read(v, NVIDIA, false)), [Off::None, Off::None]);
        // (An RTX 50 goes without two until they are asked for.)
        assert_eq!([Some("lighting"), Some("+be6ce5d849d51127")].map(|v| Off::read(v, NVIDIA, true)), [Off::Some(NOT_ON_RTX50.to_vec()), Off::Some(vec![NOT_ON_RTX50[1]])]);
        // Of each there is a row for the plain form and one for the quad mask, with either kind of card.
        for hash in LIGHTING {
            for nvidia in [true, false] {
                let rows: Vec<(Stage, bool)> = on_a_card(nvidia, ALL).filter(|s| s.hash == hash).map(|s| (s.stage, s.nvidia)).collect();
                assert_eq!(rows, [(Stage::Pixel, nvidia), (Stage::Quad, nvidia)], "{hash:016x}");
            }
        }
    }

    /// A start on a PC with one of AMD's cards, with each `LEONIDA_NATIVE_SHORTER` in a process of its own, for what is on is settled once. `then` is told
    /// which programs were asked for.
    fn on_a_radeon(test: &str, then: impl Fn(&[u64])) {
        const ASKED: &str = "LEONIDA_NATIVE_SHORTER";
        const ALONE: &str = "LEONIDA_NATIVE_TEST_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let test = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
            for (first, asked) in ["card", "names"].into_iter().flat_map(|first| ["lighting", "+1cd9bc634417a981", "", "ligthing"].map(|asked| (first, asked))) {
                let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--include-ignored", "--nocapture"]).env(ALONE, first).env(ASKED, asked).output().unwrap();
                let said = String::from_utf8_lossy(&ran.stdout);
                assert!(ran.status.success() && said.contains("1 passed"), "\"{asked}\", the {first} first: {said}{}", String::from_utf8_lossy(&ran.stderr));
            }
            return;
        }
        // Whose card it is is said before the preparation of the pipelines asks for the names (`prepare.rs`), and again when the card is opened. It once was said
        // then alone. What was asked for runs either way.
        if std::env::var(ALONE).unwrap() == "card" {
            drawn_with(AMD, false, false);
        }
        let early = named();
        drawn_with(AMD, false, false);
        assert_eq!(named(), early, "prepared with other programs than run");
        let asked = std::env::var(ASKED).unwrap();
        then(&if asked == "lighting" { LIGHTING.to_vec() } else { programs(&asked).map_or_else(Vec::new, |(_, more)| more) });
    }

    /// From the card that says it is AMD's to the program that is taken. (As [`of`] does it, but with rows for binding data of ours: that of the packs is the
    /// game's. What is on by itself with AMD's cards, once there is something, is not looked at here.)
    #[test]
    fn a_radeon_takes_the_lighting_that_was_asked_for() {
        on_a_radeon("a_radeon_takes_the_lighting_that_was_asked_for", |asked| {
            let bindings = b"what it was written against";
            let binds = u64::from_be_bytes(blake3::hash(bindings).as_bytes()[..8].try_into().unwrap());
            let all: &'static [Shorter] = ALL.iter().map(|s| Shorter { binds, ..*s }).collect::<Vec<_>>().leak();
            let mut taken = 0;
            for s in on_a_card(false, all).filter(|s| !ON_AMD.contains(&s.hash)) {
                let runs = on(ON_NVIDIA.load(Relaxed), off(), all, s.hash, s.stage, bindings, s.code);
                assert!(runs == asked.contains(&s.hash).then_some(s.code), "{:016x} {:?}", s.hash, s.stage);
                taken += usize::from(runs.is_some());
                // (The journal says so once.)
                let told = [(); 2].map(|()| told_once(off(), s.hash, s.stage).is_some());
                assert_eq!(told, [asked.contains(&s.hash), false], "{:016x} {:?}", s.hash, s.stage);
            }
            assert_eq!(taken, 2 * asked.len());
        });
    }

    /// The same with the pack such a card has, which hands out the program: `LEONIDA_NATIVE_TEST_PACK=<file>`.
    #[test]
    #[ignore = "wants a pack of the game's programs, made for an AMD card"]
    fn a_radeons_pack_hands_out_the_lighting_that_was_asked_for() {
        on_a_radeon("a_radeons_pack_hands_out_the_lighting_that_was_asked_for", |asked| {
            let pack = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap();
            for s in on_a_card(false, ALL).filter(|s| LIGHTING.contains(&s.hash)) {
                let runs = pack.program(s.hash, s.stage).unwrap();
                assert_eq!(*runs.code == *s.code, asked.contains(&s.hash), "{:016x} {:?}", s.hash, s.stage);
                assert!(told_once(off(), s.hash, s.stage).is_none(), "{:016x} {:?}: not told", s.hash, s.stage);
            }
        });
    }

    #[test]
    fn what_is_not_for_nvidias_cards_is_on_others_alone() {
        for hash in NOT_ON_NVIDIA {
            assert!(ON_INTEL.contains(hash) && on_a_card(true, ALL).all(|s| s.hash != *hash) && on_a_card(false, ALL).any(|s| s.hash == *hash), "{hash:016x}");
        }
    }

    /// What runs by itself on AMD's and Intel's cards is a compute program there is a row for, and none whose numbers hang on the card: neither on how many
    /// lanes a wave has (but where it says how many it wants), nor on a driver that may take its sums apart (a `fast` flag).
    #[test]
    fn what_amds_and_intels_cards_have_hangs_on_no_card() {
        assert!(ON_AMD.iter().all(|hash| ON_INTEL.contains(hash)));
        for (n, hash) in ON_INTEL.iter().enumerate() {
            assert!(!ON_INTEL[..n].contains(hash), "{hash:016x} twice");
            let rows: Vec<&Shorter> = on_a_card(false, ALL).filter(|s| s.hash == *hash).collect();
            assert!(rows.len() == 1 && rows[0].stage == Stage::Compute, "{hash:016x}");
            let listing = super::listing::dumped(rows[0].code);
            let fast = listing.lines().filter(|l| l.contains(" fast ") && !l.trim_start().starts_with(';')).count();
            assert_eq!(fast, 0, "{hash:016x}: operations a driver may take apart");
            for lanes in ["waveGetLaneIndex", "waveGetLaneCount", "wavePrefix", "waveReadLaneAt", "waveReadLaneFirst", "waveActiveBallot", "waveMatch"] {
                assert!(!listing.contains(&format!("@dx.op.{lanes}")) || listing.contains("; WaveSize=32"), "{hash:016x} asks {lanes}");
            }
        }
    }

    /// With a real pack of another kind of card (`LEONIDA_NATIVE_TEST_PACK=<file>`): all that AMD's cards have run, and with one of Intel's all that those have,
    /// with the pack's own behind them. It says what keeps each of the others from it too.
    #[test]
    #[ignore = "wants a pack of the game's programs, made for an AMD or Intel card"]
    fn what_other_cards_have_stands_in_their_packs() {
        let pack = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap();
        // (The exposure's grid is another program in the packs of AMD's cards.)
        let grid = pack.parts(0xfd46_5200_3220_8bed, Stage::Compute).expect("the exposure's grid");
        let amd = on_a_card(false, ALL).find(|s| s.hash == 0xfd46_5200_3220_8bed).unwrap().why_not(grid.0, grid.1) == Some("other binding data");
        println!("a pack for {} cards", if amd { "AMD's" } else { "Intel's" });
        let (on, mut not) = (if amd { ON_AMD } else { ON_INTEL }, Vec::new());
        for s in on_a_card(false, ALL) {
            let there = pack.parts(s.hash, s.stage);
            let why = there.as_ref().map_or(Some("the pack has none"), |(bindings, code)| s.why_not(bindings, code));
            let same = there.as_ref().is_some_and(|there| *there.1 == *s.code);
            println!("{:016x} {:?}: {}{}", s.hash, s.stage, why.unwrap_or("fits"), if same { ", and is the pack's own" } else { "" });
            if (on.contains(&s.hash) || LIGHTING.contains(&s.hash)) && (why.is_some() || same) {
                not.push(format!("{:016x}", s.hash));
            }
        }
        assert!(not.is_empty(), "{not:?}");
    }

    /// With a real pack (`LEONIDA_NATIVE_TEST_PACK=<file>`, made for an NVIDIA card): every one runs.
    #[test]
    #[ignore = "wants a pack of the game's programs"]
    fn all_stand_in_a_real_pack() {
        let pack = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap();
        ON_NVIDIA.store(true, Relaxed);
        // (It is read once: another test may have asked before the card was said.)
        assert_eq!(*off(), Off::None, "to be run with LEONIDA_NATIVE_SHORTER=1");
        let runs = |s: &&Shorter| pack.program(s.hash, s.stage).is_ok_and(|p| *p.code == *s.code);
        let not: Vec<_> = on_a_card(true, ALL).filter(|s| !runs(s)).map(|s| format!("{:016x} {:?}", s.hash, s.stage)).collect();
        assert!(not.is_empty(), "{} of {} do not run: {not:?}", not.len(), ALL.len());
        // The packed ones too, in the place of the pack's packed ones.
        let whole = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap().with_packed(Some(&super::super::pack::tests::real().with_file_name(super::super::packed::FILE)));
        for s in on_a_card(true, ALL_PACKED) {
            let runs = whole.program(s.hash, s.stage).unwrap();
            assert!(whole.packed(s.hash, s.stage, &runs.code).is_some_and(|code| *code == *s.code), "{:016x}, packed", s.hash);
        }
        // A program the game has under several hashes runs under all of them, and only where the pack's two are the same bytes and bind the same.
        let named: std::collections::HashMap<(u64, Stage), &Shorter> = on_a_card(true, ALL).map(|s| ((s.hash, s.stage), s)).collect();
        let mut twins = Vec::new();
        for (hash, stage) in whole.programs().filter(|of| !named.contains_key(of)) {
            let code = whole.program(hash, stage).unwrap().code;
            let Some(ours) = whole.own(hash, stage, &code).and_then(|_| named.values().find(|s| s.stage == stage && *s.code == *code)) else { continue };
            let parts = pack.parts(hash, stage);
            assert!(named.values().any(|s| s.stage == stage && s.code == ours.code && pack.parts(s.hash, stage) == parts), "{hash:016x} runs as {:016x} and is another", ours.hash);
            // (What an RTX 50 does without has no other way in.)
            assert!(!NOT_ON_RTX50.iter().any(|out| pack.parts(*out, stage) == parts) || NOT_ON_RTX50.contains(&ours.hash), "{hash:016x}");
            twins.push(hash);
        }
        println!("{} programs, and {} more the game has under another hash", named.len(), twins.len());
        assert!(!twins.is_empty());
        // And the pack's own is there for a driver that refuses one.
        // (Unless it is the same: a pack made since has one of our sources itself.)
        let none = |s: &&Shorter| pack.own(s.hash, s.stage, s.code).is_none() && !pack.is_its_own(s.hash, s.stage, s.code);
        let not: Vec<_> = on_a_card(true, ALL).filter(none).map(|s| format!("{:016x} {:?}", s.hash, s.stage)).collect();
        assert!(not.is_empty(), "{} of {} have no other to fall back on: {not:?}", not.len(), ALL.len());
    }
}
