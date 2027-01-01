//! Rules for single programs, keyed by hash: what the general forms cannot give a program, and
//! what in its console code justifies the exception. The title is never updated, so a program's
//! code never changes and a rule here is for good. A rule belongs here when only that program
//! needs it; what many programs need is a rule of the translation itself.
//!
//! Three kinds of rule, each with the key available where it is consulted:
//!
//! - Replaced code ([`CODE`]): a stretch of the program's GFX10 code is swapped for other
//!   GFX10 code before the program is decoded (a program may have several such stretches),
//!   on a host of 32-lane waves or on every host as the rule says ([`replace_code`],
//!   consulted from [`crate::native::NativeProgram::patched_code`], which every translation
//!   path builds its IR from). What follows – IR, structurisation, lowering – then treats the
//!   program like any other. The key is the length and FNV-1a of the code, the only bytes
//!   that path holds.
//! - Lowering rules ([`Rules`], [`TABLE`]): what the lowering does differently for the
//!   program ([`rules`], entered in `emit` for every form tried). The key is the first 8
//!   bytes of the BLAKE3 hash of the container's `DXIL` part (the console code and its stage
//!   data): the 16 hex digits whose first 8 the `translate` tool prints as `~code` beside a
//!   container's `#hash`.
//!
//! - Rules by the program's own hash ([`Rule`], [`WHOLE`], [`IDLE_LDS_READS`], and the
//!   lowering lists [`ALIKE`], [`HALF_WAVE_LDS`], [`BATCHED_LANE_READS`], [`COUNTED_VIEWS`],
//!   [`CHOSEN_SAMPLERS`], [`OWN_BARRIERS`], [`ORDERED_VIEWS`], [`EXCHANGED_ADDS`],
//!   [`BOUNDED_SCALAR_READS`], [`STRIPPED_GONE`]): a
//!   form chosen for the program in `emit`, or a lowering detail ([`rule`], [`idle_lds_reads`],
//!   [`lowering`], [`stripped_gone`]: the lists' analyses are general, the lists say for which
//!   programs they are on). The key is the hash a program is known by ([`hash`]): the first 16 hex digits of the BLAKE3 of
//!   its container, which the saved shaders, the logs and the crash reports name it with.
//!
//! Containers that differ only around the code share either of the first two keys, so such a
//! rule holds for each of them; a rule of the third kind is for the one container.

use crate::dxbc::{Container, FourCC};
use crate::ir::Reg;

/// A stretch of one program's code replaced by other code.
pub(crate) struct Code {
    /// The key: the length in bytes and the FNV-1a (64-bit) of the program's GFX10 code as
    /// stored, which is what is replaced. (Containers that differ only around the code share a
    /// rule.)
    pub len: usize,
    pub fnv: u64,
    /// The bytes replaced, `from..to`: `words`, then `s_nop` up to `to`.
    pub from: usize,
    pub to: usize,
    pub words: &'static [u32],
    /// Whether the rule holds on every host, or only on one of 32-lane waves (code that has
    /// no form there; a host with the console's waves runs the title's code as it is).
    pub every_host: bool,
}

/// The table.
pub(crate) const CODE: &[Code] = include!("by_hash/code.rs");

/// A stretch of one program's code, on every host, whose new code is the program's own but for a few words: it is said by
/// where its own words lie, so that only the new ones stand here.
pub(crate) struct Moved {
    /// The key, as [`Code`]'s.
    pub len: usize,
    pub fnv: u64,
    /// The bytes replaced: `parts` one after another, then `s_nop` up to `to`.
    pub from: usize,
    pub to: usize,
    pub parts: &'static [Part],
}

pub(crate) enum Part {
    /// The program's own words from the first number up to the second, counted from its beginning.
    Own(usize, usize),
    New(&'static [u32]),
}
use Part::{New, Own};

/// The table. (A program in it is not in [`CODE`].)
pub(crate) const MOVED: &[Moved] = include!("by_hash/moved.rs");

impl Moved {
    /// The new words of `code`, the program as stored.
    fn words(&self, code: &[u8]) -> Vec<u32> {
        let own = |at: usize| u32::from_le_bytes([code[4 * at], code[4 * at + 1], code[4 * at + 2], code[4 * at + 3]]);
        self.parts.iter().flat_map(|part| match *part {
            Own(from, to) => (from..to).map(own).collect(),
            New(words) => words.to_vec(),
        }).collect()
    }
}

/// The rule of [`MOVED`] for a program's code as stored.
fn moved_rule(code: &[u8]) -> Option<&'static Moved> {
    let mut alike = MOVED.iter().filter(|m| m.len == code.len()).peekable();
    alike.peek()?;
    let fnv = code_key(code);
    alike.find(|m| m.fnv == fnv)
}

/// `words` written over `from..to` of `code`, padded with `s_nop`.
fn put(code: &mut [u8], from: usize, to: usize, words: &[u32]) {
    let words = words.iter().copied().chain(std::iter::repeat(S_NOP));
    for (at, word) in (from..to).step_by(4).zip(words) {
        code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// The replacement of CS_DefragHeap_ComputeRelocations' scan (0xcc..0x5dc), for the two builds
/// of the program in [`CODE`]: see the comment of the first.
const DEFRAG_SCAN: &[u32] = include!("by_hash/defrag_scan.rs");

const S_NOP: u32 = 0xBF80_0000;

/// The sun shadow tiles' flag packer (2f03a2df10503cef): two words of its code, after which the
/// upper field of each tile's packed byte no longer spills into the next one. The OR reduction
/// read at 0xbe8 sits in s20 until the load at 0x1334 replaces it: its low nibble is kept in s9
/// first (s9 is not read before the pack), and the pack at 0x1354 adds it to s8 shifted by 4.
/// s8 is `s21 & 15` or 2 (through a readfirstlane), so neither field carries into the other; no
/// SCC of the two is read before the shift at 0x1390, and s46 feeds the image_store at 0x13e4.
/// Without it, 16x16 squares of the sun's shadow come out black. `LEONIDA_SUN_TILE_PACK=0`
/// leaves the title's code; only this program's key depends on the switch.
const SUN_TILE_PACK: &[Code] = &[
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1330,
        to: 0x1334,
        words: &[0x8709_8F14], // s_and_b32 s9, s20, 15
        every_host: true,
    },
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1354,
        to: 0x1358,
        words: &[0x98AE_0809], // s_lshl4_add_u32 s46, s9, s8
        every_host: true,
    },
];

/// `LEONIDA_SUN_TILE_PACK`: on unless `0`.
fn sun_tile_pack() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sun_tile_pack_asked(std::env::var("LEONIDA_SUN_TILE_PACK").ok().as_deref()))
}

fn sun_tile_pack_asked(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// The see-through surfaces' reflections, the temporal resolve (34992f2b65a789a5): a pane of glass a few pixels wide
/// keeps its reflection.
///
/// These reflections are traced at half the size, each texel for one of its 2 x 2 pixels, another one every frame. In
/// a narrow pane far away the pick often misses the glass, and that texel has no ray. Where fewer than five of a
/// group's sixteen 2 x 2 blocks have glass the program reads every second texel only, on a grid that moves with the
/// frame, so that a neighbour's ray passes for the pixel's own; with fewer than five it also took the filter meant for
/// more than eight, as five less than their count is not below nought to an unsigned test. The pane went dark for a
/// frame or a few. With these words such a group is read and filtered as one with five to eight blocks.
///
/// (A pixel without a ray of its own is held to the colours around it, as in the title. It once kept its last picture as
/// it was, which was meant for narrow panes and held for all glass: while the camera moved, the dark of a door's frame
/// stayed on the glass beside it as dotted lines.)
///
/// `LEONIDA_GLASS_STEADY=0` leaves the title's code; only this program's key depends on the switch. The cache of texels
/// (this program's rules in [`CODE`]) holds what either grid reads.
// Adapted: see docs/credits.md.
const GLASS_STEADY: &[Code] = &[
    // "Fewer than five blocks" is never true: compared with 0 in place of 5.
    glass(0x184, &[0x0002_1A80]),
    // "More than eight blocks" is a signed test.
    glass(0x928, &[0xD481_0008]),
];

const fn glass(from: usize, words: &'static [u32]) -> Code {
    Code { len: 9728, fnv: 0x4a91_3b36_d8c4_f41d, from, to: from + 4 * words.len(), words, every_host: true }
}

/// `LEONIDA_GLASS_STEADY`: on unless `0`.
fn glass_steady() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sun_tile_pack_asked(std::env::var("LEONIDA_GLASS_STEADY").ok().as_deref()))
}

/// Power cables: a cable keeps all of its pixels.
///
/// The title draws a thin cable up to half again as wide as it is, and says how much of that is cable. The pixels of the main picture then go by a noise
/// that is another in every frame, as many as are too many, and the title's own filter over the frames makes a thin line of what is left. An upscaler
/// gets loose pixels in place of a line, and makes a frayed rope of them. Here no pixel goes. The width stays the title's: without what it adds a near
/// cable came out thinner than the title's picture has it, with a broken dark line along its lit side. There are two kinds, one of straight pieces and
/// one the card rounds, each with its pixel program. The passes for shadows, mirrors and see-through cables are the title's: no noise takes pixels there.
///
/// `LEONIDA_CABLES_WHOLE=0` leaves the title's code, and so does a start without an upscaler (`LEONIDA_UPSCALER=off`): its own filter is made for the noise.
/// `1` does it there too. Only the keys of these programs depend on it.
// Adapted: see native/NOTICE.md.
const CABLES: &[Code] = &[
    // The pixel goes when the noise is above its share of cable: `v_cmpx_gt_f32 v4, v7`. Above itself it never is.
    cable(2240, 0x9843_5f7c_a605_b139, 0x9C, &[0x7C28_0904]),
    cable(2240, 0x3391_05b6_bb65_7ffe, 0x9C, &[0x7C28_0904]),
];

const fn cable(len: usize, fnv: u64, from: usize, words: &'static [u32]) -> Code {
    Code { len, fnv, from, to: from + 4 * words.len(), words, every_host: true }
}

fn cables_whole() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        cables_asked(var("LEONIDA_CABLES_WHOLE").as_deref(), var("LEONIDA_UPSCALER").as_deref())
    })
}

/// [`cables_whole`] by its own variable, or where that says nothing by the upscaler's (as `leonida-gpu`'s `dlss::wanted` reads it).
fn cables_asked(own: Option<&str>, upscaler: Option<&str>) -> bool {
    match own.map(str::trim) {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => upscaler.map(str::trim).is_none_or(|v| !(v.eq_ignore_ascii_case("off") || v == "0")),
    }
}

/// The rules of [`CODE`] (and [`SUN_TILE_PACK`], [`GLASS_STEADY`] and [`CABLES`] when on) for a program's GFX10 code as stored,
/// on this host, in the table's order: a program may have several, each a stretch of its own.
pub(super) fn code_rules(code: &[u8]) -> impl Iterator<Item = &'static Code> {
    let (len, fnv) = (code.len(), code_key(code));
    let cables = if cables_whole() { CABLES } else { &[] };
    code_rules_with(len, fnv, sun_tile_pack(), glass_steady()).chain(cables.iter().filter(move |r| r.len == len && r.fnv == fnv))
}

fn code_rules_with(len: usize, fnv: u64, sun_tiles: bool, glass: bool) -> impl Iterator<Item = &'static Code> {
    let sun = if sun_tiles { SUN_TILE_PACK } else { &[] };
    let glass = if glass { GLASS_STEADY } else { &[] };
    CODE.iter()
        .chain(sun)
        .chain(glass)
        .filter(|r| r.every_host || super::host_uses_wave32())
        .filter(move |r| r.len == len && r.fnv == fnv)
}

/// `code` (a program's GFX10 code as stored) with what [`CODE`] replaces in that program on
/// this host.
pub(crate) fn replace_code(code: &mut [u8]) {
    if let Some(moved) = moved_rule(code) {
        let words = moved.words(code);
        return put(code, moved.from, moved.to, &words);
    }
    let rules: Vec<&Code> = code_rules(code).collect();
    apply_rules(code, rules);
}

/// `rules`' words written into `code`, each stretch padded with `s_nop`.
fn apply_rules(code: &mut [u8], rules: Vec<&Code>) {
    for rule in rules {
        put(code, rule.from, rule.to, rule.words);
    }
}

/// The FNV-1a (64-bit) of a program's code as stored: with the code's length, the key of a
/// [`Code`] rule.
pub fn code_key(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Compute programs that get more LDS than their header allocates
/// (`native::ComputeIo::lds_bytes`): (the length and the FNV-1a of the program's code as
/// stored, the bytes of thread-group shared memory the program has on the host). For code that
/// [`CODE`] changes, on every host, to keep more in LDS than the title's build of the program
/// does, and keyed as those rules are so that the two cannot part: the lowering takes an LDS
/// address to be inside the program's LDS (the shortcut at `lower`'s `ds_*` instructions). What
/// each program keeps there: with the entries.
const LDS_BYTES: &[(usize, u64, u32)] = include!("by_hash/lds_bytes.rs");

/// [`LDS_BYTES`]' entry for a program's code as stored.
fn lds_rule(code: &[u8]) -> Option<u32> {
    let len = code.len();
    if !LDS_BYTES.iter().any(|e| e.0 == len) {
        return None;
    }
    lds_rule_for_key(len, code_key(code))
}

/// [`lds_rule`] of a program whose code has `len` bytes and [`code_key`] `fnv`.
fn lds_rule_for_key(len: usize, fnv: u64) -> Option<u32> {
    LDS_BYTES.iter().find(|e| e.0 == len && e.1 == fnv).map(|e| e.2)
}

/// The LDS of a compute program, in bytes: [`LDS_BYTES`]' for its code (as stored), or what
/// its header allocates.
pub(super) fn lds_bytes(code: &[u8], cs: &crate::native::ComputeIo) -> u32 {
    lds_rule(code).unwrap_or_else(|| cs.lds_bytes())
}

/// What is overridden for one program. The default overrides nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Rules {
    /// `ds_swizzle_b32` gives 0 for a source lane outside EXEC, as the ISA has it (the
    /// instruction reads `thread_valid[j] ? data[j] : 0`), where every lane of the wave walks
    /// the code and EXEC is each lane's guard. Without the rule a swizzle reads whatever the
    /// source lane's register holds.
    pub swizzle_exec: bool,
    /// Registers whose values coming into a join over one of its edges the console never
    /// reads ([`Unread`]): the lowering takes those edges for dead (`Lower::live_edges`), so a
    /// value without a host form there stops nothing. The entry's comment says why no lane
    /// that comes that way reads them.
    pub unread: &'static [Unread],
}

/// Registers no lane carries to a read over one edge into a join: the join's and the
/// predecessor's block, each by the offset of its first instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unread {
    pub join: usize,
    pub from: usize,
    pub regs: &'static [Reg],
}

/// (code hash, the saved container and the program's name, what is overridden).
const TABLE: &[(u64, &str, Rules)] = include!("by_hash/rules.rs");

/// The key of the program in `c`: see the module notes. None without a `DXIL` part.
fn key(c: &Container) -> Option<u64> {
    let code = c.part(FourCC::DXIL)?.data;
    let hash = blake3::hash(code);
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    Some(u64::from_be_bytes(first))
}

/// The rules of the program in `c`.
pub(super) fn rules(c: &Container) -> Rules {
    let Some(key) = key(c) else {
        return Rules::default();
    };
    let Some(row) = TABLE.iter().find(|row| row.0 == key) else {
        return Rules::default();
    };
    row.2
}

/// The programs whose legacy multiplies are translated soundly
/// ([`super::passes::with_sound_legacy_muls`]) where `LEONIDA_FAST_MATH` is not `0`: they multiply zero
/// factors read from memory with HDR values that can be infinite (bloom, spatial and temporal
/// filters, screen probes, shadow masks and their denoising, the final gathers of global
/// illumination, two decal programs), and went wrong in another port without the zero test.
// Adapted: see docs/credits.md.
const SOUND_LEGACY_MULS: &[u64] = &[
    0x03546d9c50d82518,
    0x0a5ecfee6b79e13b,
    0x0b922bb75dab88ed,
    0x0ea6fac38d096770,
    0x1069ceb574bc92ca,
    0x16a299aaa23d8bfb,
    0x17e736204a05a105,
    0x24da8a76ee9d2bda,
    0x27eda70a9b51b1b7,
    0x2c3592e9bbad543f,
    0x2d16a9b30ad8b6bb,
    0x2da4beb386509b77,
    0x2dc364df5d3278b8,
    0x2f0101814913d7df,
    0x2fc5d11ece80c884,
    0x34992f2b65a789a5,
    0x349b369241a4a2c0,
    0x34fb51b8a0312e82,
    0x3e55d5ea47dbcfb1,
    0x4031c6c05fa7ec48,
    0x441c0b3940ddfa2d,
    0x488b12f581b37bfc,
    0x5053352ac4370ca1,
    0x51b2cf55e244b3f5,
    0x53f242cb822600f4,
    0x559fb027c6d5b1db,
    0x58eaf4a171102e0a,
    0x5964b734c70b91eb,
    0x5cf00dc39042edaf,
    0x63381c3250b287fa,
    0x6547aeeef562cc81,
    0x6fad2980c2774c90,
    0x71883e40620a567a,
    0x773e5dd5d74eba77,
    0x78f54f95839e3adf,
    0x81c535cf85fd9fd5,
    0x84cab312955c0693,
    0x8cb27ccf2d50c606,
    0x93cbd0fbe56c13e3,
    0x940c2635dc1312f4,
    0x9a33a94e28209a2f,
    0xa1f08b8b7d514a39,
    0xaa234683ca380edb,
    0xac0a990d1e4100f9,
    0xb8b848e6fed7f700,
    0xb92705a8d54e0bdc,
    0xb96880482a17f632,
    0xc256ba4a5ae07ebe,
    0xc4183d3cbee28e8e,
    0xc89f7bd38af4f529,
    0xca51795af843817e,
    0xd101b70715dbf2ce,
    0xdce085c07b9414b6,
    0xdf5831eb7400953d,
    0xe57ca0144ecd8f70,
    0xefb3e6d88a347c60,
    0xff6fdf23ce0b9048,
];

/// Whether the legacy multiplies of `c` are translated soundly ([`SOUND_LEGACY_MULS`]).
pub(super) fn sound_legacy_muls(c: &Container) -> bool {
    SOUND_LEGACY_MULS.binary_search(&hash(c)).is_ok()
}

/// The programs `LEONIDA_FAST_MATH=full` translates as `flm3` does, beside
/// [`SOUND_LEGACY_MULS`] ([`super::passes::with_own_rounding`]): a rule of this module changes
/// what they do at the edge of a tile or of a cell, where a last bit decides, or their tiles are
/// read by a program that must find them where the writer put them.
const OWN_ROUNDING: &[u64] = &[
    0x2f03_a2df_1050_3cef, // the sun shadow tiles' flags ([`SUN_TILE_PACK`])
    0x4e9b_58cc_637d_9272, // CS_WriteRTClassificationResults ([`Lowering::uint_buffer`])
    0x6735_3810_417f_6c19, // CS_CalcRTClassificationListCounts (the same flags)
    0x926c_46ba_b3b8_6bd6, // the submerged volume, its columns cut at borders groups share
    0x9991_e29f_eaa2_6e3e, // CS_ShadowTileClassify (the same flags)
    0xb8f3_f797_9d6b_bc50, // CS_WriteRasterClassificationResults (the same flags)
    0xeae3_498e_6553_afa8, // CS_CalcRasterClassificationListCounts (the same flags)
];

/// Whether `c` is one of [`OWN_ROUNDING`].
pub(super) fn own_rounding(c: &Container) -> bool {
    OWN_ROUNDING.binary_search(&hash(c)).is_ok()
}

thread_local! {
    /// The rules of the program being emitted on this thread ([`enter`]).
    static CURRENT: std::cell::Cell<Rules> =
        const { std::cell::Cell::new(Rules { swizzle_exec: false, unread: &[] }) };
}

/// Restores the rules that held before [`enter`] when dropped.
pub(super) struct Entered(Rules);

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Makes `rules` the current ones on this thread until the result is dropped: the lowering
/// reads them ([`current`]) for every form of the program it tries.
pub(super) fn enter(rules: Rules) -> Entered {
    Entered(CURRENT.replace(rules))
}

/// The rules of the program being emitted on this thread; none outside [`enter`].
pub(super) fn current() -> Rules {
    CURRENT.get()
}

thread_local! {
    /// The hash of the program being emitted on this thread ([`enter_hash`]).
    static HASH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Restores the hash that held before [`enter_hash`] when dropped.
pub(super) struct EnteredHash(u64);

impl Drop for EnteredHash {
    fn drop(&mut self) {
        HASH.set(self.0);
    }
}

/// Makes `hash` ([`hash`]) the current program's on this thread until the result is dropped.
pub(super) fn enter_hash(hash: u64) -> EnteredHash {
    EnteredHash(HASH.replace(hash))
}

/// The hash of the program being emitted on this thread; 0 outside [`enter_hash`].
pub(super) fn current_hash() -> u64 {
    HASH.get()
}

/// What is done differently for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form. For a program whose wave is its unit of work (a tile, a probe):
    /// each half-wave on its own would compute half-tile results.
    WaveWide,
    /// A console wave64 compute program on a host of 32-lane waves: before any other form
    /// for such a host, the program as the console runs it with every thread carrying two
    /// console lanes (`lane_pairs` in the parent module). A host wave then is a whole console
    /// wave and gives the wave-wide values itself: no group barrier, no group memory but the
    /// dword the host waves count themselves with. The entry's comment names the wave-wide
    /// values and why each half-wave's own would be wrong.
    LanePairs,
    /// [`Rule::LanePairs`], also where the program's first form is a 32-lane one (`LanePairs` is
    /// tried only where that form still needs 64 lanes or is refused). For a program that reads the
    /// first lane of a value where not every lane runs: the first form gives each half its own
    /// first lane there (`v_readfirstlane_b32` in `lower`), which is the console's only where both
    /// halves hold the same.
    LanePairsFirst,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: before any approximate form, the program as the console runs it. The
    /// per-lane branches around its wave-wide values are taken by the whole console wave
    /// (`widen` in the parent module, on the program with every skip left in), and the two
    /// host waves exchange those values through group memory. The entry's comment names the
    /// wave-wide values and why each half-wave's own would be wrong.
    ///
    /// Unlike [`Rule::WaveWide`] it is tried after the exact forms, with the resources
    /// (waterfall proofs) tracked on the per-lane form of the program and with the lowering's
    /// rules for console branches (`lower::with_console_branches`: lane loops kept whole in
    /// their regions, values made of scalars read without an exchange).
    ConsoleBranches,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form – and its first-lane reads of values made of scalars alone
    /// given as what each thread's scalars make (`lower::with_made`, `made`), with no
    /// exchange. For a program whose wave is its unit of work: each half-wave on its own would
    /// compute half-wave results.
    ///
    /// Not `emit`'s own wave-wide form, which starts from the program with its skips left
    /// out: there a wave with no lane in EXEC walks into loops the console never enters with
    /// EXEC empty, and a loop left by a VCC test (`s_cbranch_vccz` back while no lane's compare
    /// holds) never ends, since no lane's compare can hold. It runs to the iteration limit
    /// with every group barrier inside it, which is what stood on the card in four runs
    /// (`ptfx_CS_lightAtlas_Sprite`, 0x3898..0x612c, entered with the skip at 0x377c gone).
    WaveWideMade,
    /// A console wave64 compute program on a host of 32-lane waves whose only wave-wide values
    /// are the allocation idiom's (`lower::wave_local` proves it, or the rule does nothing):
    /// before any other form, each host wave as a wave of its own (`lower::with_local_waves`).
    /// Each host wave counts its own lanes and reserves its own slots with its own atomic add:
    /// no group barrier and no group memory but the dword the host waves count themselves with.
    /// For a program whose first form translates, with the two host waves exchanging lane masks
    /// and the reservation's base through group memory, and loses one host wave's slots on a
    /// host: the entry's comment says what was seen.
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("by_hash/whole.rs");

/// Programs whose LDS reads stay inside the group's memory in the lanes outside EXEC
/// (`lower::with_idle_lds_reads`). Each of them runs on a host of 32-lane waves in a form that
/// leaves skips or early-outs out, so that every lane walks to the group barriers its LDS
/// accesses need; the lanes the console keeps out of a region then stand at its `ds_read`s
/// with whatever their address registers last held (the places of each program with its
/// entries).
// The same holds for every program that reads LDS under a guard; the rule is by hash only so
// that the other programs' translations stay as they are.
const IDLE_LDS_READS: &[u64] = include!("by_hash/idle_lds_reads.rs");

/// Whether the program in `c` is one of [`IDLE_LDS_READS`].
pub(super) fn idle_lds_reads(c: &Container) -> bool {
    idle_lds_reads_of(hash(c))
}

fn idle_lds_reads_of(h: u64) -> bool {
    IDLE_LDS_READS.contains(&h)
}

/// Programs that are one console wave per group and keep wave-uniform data in VGPRs: the
/// lowering asks [`super::alike`] what every lane of the console wave holds alike and which
/// blocks the wave reaches together, instead of the plainer `lower::lane_uniform` and
/// `lower::all_lane_blocks`. A first-lane read of a value alike in every lane is then the
/// lane's own value (no exchange), and a branch on such values is one the wave takes
/// together (the two host waves can meet behind it).
const ALIKE: &[u64] = include!("by_hash/alike.rs");

/// Programs whose LDS is read and written in one lane-branch region that only lanes of one
/// half of the console wave enter (`lower::lds_meetings` with the lane's number): one host wave
/// holds all of them, and the halves meet before and after the region.
const HALF_WAVE_LDS: &[u64] = include!("by_hash/half_wave_lds.rs");

/// Programs whose lane reads (`v_readlane_b32` at a lane of the other host wave, in a block
/// every lane runs) that stand together in one block share their two group barriers, one LDS
/// dword each (`Lower::lane_reads`).
const BATCHED_LANE_READS: &[u64] = include!("by_hash/batched_lane_reads.rs");

/// Programs that load a 4-dword buffer view from their table only to read its record count
/// (dword 2) as a number, and use the view for nothing else (`Lower::descriptor_data`): the
/// count is the host view's size over the stride of the program's used-resource entry, as for
/// a view an instruction uses.
const COUNTED_VIEWS: &[u64] = include!("by_hash/counted_views.rs");

/// Programs whose immediate sampler is one of two constants by the branch the wave took
/// (`Lower::chosen_samplers`): each constant gets a static sampler of its own, the sample is made
/// with each at the same place and coordinates, and each channel is taken from the sample of the
/// edge the wave came into the join by. The host has no sampler handle that control flow picks
/// (neither a phi nor a select of handles), so the program does not translate otherwise. What
/// the console code does, and the places of each program: with the entries.
const CHOSEN_SAMPLERS: &[u64] = include!("by_hash/chosen_samplers.rs");

/// Programs of several console waves per group, on a host of 32-lane waves, whose LDS needs no
/// barrier beyond the console's own when each host wave runs as a wave of its own (local waves,
/// `lower::with_local_waves`): between two of the console's `s_barrier`s, every LDS dword that
/// one lane writes and another lane reads is touched only by atomics, or by one lane alone. The
/// two host waves of a console wave then keep every order the program relies on without the
/// group barriers a console wave split in two otherwise gets before its LDS accesses
/// (`lower::lds_meetings`), and the wave-wide values are the allocation idiom's, whose
/// reservation may be an atomic add on a counter in LDS (`lower::wave_local`), shared by the
/// whole group as a buffer counter is by every group. These programs' local waves reserve no
/// exchange dwords. (The host waves' own count, `wave_base`, keeps its barrier in the prologue.)
///
/// The number is the LDS the program's own arrays take, in dwords (the console allocates in
/// 512-byte steps): the dword the host waves count themselves with (`wave_base`) goes after it,
/// inside the 32 KiB a host group may have. Every form of the program gets its LDS cut to that
/// number, so the program must not reach past it: say in the entry what bounds its addresses.
const OWN_BARRIERS: &[(u64, u32)] = include!("by_hash/own_barriers.rs");

/// Pixel programs whose unordered views are all rasterizer ordered on the console (its
/// primitive-ordered section, which waits for the earlier overlapping waves before it reads
/// and writes them): every UAV handle of the program is declared rasterizer ordered
/// (`Shader::heap_handle`). What in the console code shows which views the section orders:
/// with the entries.
const ORDERED_VIEWS: &[u64] = include!("by_hash/ordered_views.rs");

/// Compute programs whose LDS atomic adds (`ds_add_u32`, `ds_add_rtn_u32`) are emitted as a
/// compare-exchange loop on the dword (`lower::Lower::lds_exchanged_add`) instead of an
/// `atomicrmw add`: the same value stored, the same old value returned, for a host driver that
/// refuses the pipeline of the program with the atomic add. What the program adds and what
/// the driver refuses: with the entries.
const EXCHANGED_ADDS: &[u64] = include!("by_hash/exchanged_adds.rs");

/// Programs whose point samples through an immediate sampler that rounds (truncation bit clear)
/// move their coordinates up by 1/512 of a texel, half the 1/256 grid read back on PC RDNA2 (the
/// console's own is not measured), so the host reads the texel that grid rounds to at an edge
/// (`lower`, `point_rounds`). Each entry's comment says which samples read at texel edges and
/// what reading the texel before them breaks.
const ROUNDED_POINT_SAMPLES: &[u64] = include!("by_hash/rounded_point_samples.rs");

/// The translated local shadow-atlas programs whose byte layout is rewritten in IR from
/// `class << 6 | value` to `value << 2 | class` so all nine shadow-atlas shaders stay
/// layout-consistent with the two `code.rs` translated writers (0xeb9a057a81d18c42,
/// 0xe6ac855a4cddb16d).
const SHADOW_ATLAS_LAYOUT: &[u64] = &[
    0x002e_93a6_cc2a_a355,
    0x07c9_3bfb_77fe_cebb,
    0x0e64_f14f_ae06_0d04,
    0x96cc_b14e_f981_fd85,
    0xdbdb_f362_9872_7135,
    0xb1eb_5db3_61c1_0621,
    0xc078_2359_1d4c_66c0,
];

/// Submerged volume transmission compute pass that partitions 3D volume XY columns by dispatch
/// group using shared half-open cell boundaries for non-native render/volume aspect ratios.
const SUBMERGED_VOLUME_COLUMNS: u64 = 0x926c_46ba_b3b8_6bd6;

/// Decal passes that guard square roots against non-finite outputs: `1` guards
/// `v_rsq_f32`/`v_sqrt_f32`. Reciprocals are guarded only at the sites of
/// [`DECAL_GUARDED_RECIPROCALS`].
const DECAL_FINITE_MATH: &[(u64, u8)] = &[
    (0xb968_8048_2a17_f632, 1),
    (0xc418_3d3c_bee2_8e8e, 1),
];

/// Decal passes whose `v_rcp_f32` at these machine offsets (bytes into the program) gives 0
/// where its input is 0 or not finite, or its quotient is not finite. Only these sites: the
/// vectorized decal resolve has 15 reciprocals, and the other 12 are its mask ramps, which
/// need the console's own IEEE `1/x` (an infinite slope that saturates); zeroing them, as
/// guarding every reciprocal did, cut the decals out.
const DECAL_GUARDED_RECIPROCALS: &[(u64, &[usize])] = &[(0xc418_3d3c_bee2_8e8e, &[0x33c, 0x2e64, 0x2ed0])];

/// A read of radiance that keeps its texel only where the ray ID read at the same place says a
/// ray wrote it ([`RAY_CHECKED_TAPS`], `lower::Lower::ray_written`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RayChecked {
    /// The radiance view: (root table slot, dword in the table), as `Lower::table_place` gives it.
    pub radiance: (u8, u32),
    /// The ray ID view, an unsigned 2D texture in the same table: (slot, dword) likewise.
    pub ray_id: (u8, u32),
    /// The ID's bit that marks a texel no ray wrote: such a texel reads as black.
    pub no_ray: u32,
    /// The machine offsets (bytes into the program) of the radiance `image_load`s checked.
    pub taps: &'static [usize],
}

/// The water's temporal resolve (`CS_TemporalResolve2_Water`, `9a33a94e28209a2f`): its centre and
/// its depth-guided neighbours mask bit 29 of the ray ID before they take a radiance texel (a
/// texel with it set, the "no ray" mark among them, is skipped), but the ten taps of its two
/// five-tap fallback searches (from `0x12244` and `0x1246c`) take radiance unchecked. Where no
/// ray was traced the radiance texel is left unwritten (memory another pass aliases), and those
/// taps take what was there: light fringes along the water's edges at night. Here the ten taps
/// read the ray ID at the same coordinates and level and give black where bit 29 is set, as the
/// checked taps never take it.
const RAY_CHECKED_TAPS: &[(u64, RayChecked)] = &[(
    0x9a33_a94e_2820_9a2f,
    RayChecked {
        radiance: (1, 13 * 8),
        ray_id: (1, 6 * 8),
        no_ray: 1 << 29,
        taps: &[
            0x12244, 0x12294, 0x122d0, 0x12314, 0x1236c, // the first search
            0x1246c, 0x124bc, 0x124f8, 0x1253c, 0x12594, // the second
        ],
    },
)];

/// Programs behind the traced reflections (the upscales of the opaque, the water's and the glass', and the temporal resolves of the last
/// two) that take the colour of a ray nobody traced this frame. They read a texel's ray and then, at the same texel, its colour. A ray of
/// all ones is none, and bit 29 ([`NOT_TRACED`]) marks one the ray budget left out: nobody wrote its colour, which is an earlier frame's or
/// what else lay in that memory. Everywhere else these programs ask for the bit; at the one compare named here each asks for all ones
/// alone. There such a ray now counts as none, and the program goes on as it does without a ray.
/// Adapted from a GPL-3.0-or-later port (native/NOTICE.md).
const UNTRACED_RAYS: &[(u64, usize)] = &[
    (0x5bd8_c98d_531f_1ffb, 0x1170),
    (0xc2e7_9432_ea3a_a5fe, 0x34cc),
    (0xb1ef_93ea_4cf2_4e66, 0x1328),
    (0xc6e2_5bcb_f786_246b, 0x369c),
    (0xefa0_8e9c_39dd_660b, 0x1394),
    (0xa1e3_9804_6e06_4c21, 0x0398),
    (0x70b2_05a9_bd63_b9f0, 0x1254),
    (0xcdaa_46da_629c_a631, 0x0268),
    (0x441c_0b39_40dd_fa2d, 0x03cc),
    (0x1069_ceb5_74bc_92ca, 0x03d4),
    (0x3499_2f2b_65a7_89a5, 0x0350),
];

/// The mark of a ray that was not traced this frame (all ones, no ray at all, has it too).
pub(super) const NOT_TRACED: u32 = 1 << 29;

/// `LEONIDA_UNTRACED_RAYS`: on unless `0`, which leaves [`UNTRACED_RAYS`] out. The key of each listed program takes it.
fn untraced_rays_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_UNTRACED_RAYS").ok().as_deref().map(str::trim) != Some("0"))
}

/// Programs whose raw buffer loads by lanes outside EXEC stay at byte 0
/// (`lower::with_idle_raw_loads`): such a lane's address register holds anything.
const IDLE_RAW_LOADS: &[u64] = include!("by_hash/idle_raw_loads.rs");

/// Whether the program in `c` is one of [`IDLE_RAW_LOADS`].
pub(super) fn idle_raw_loads(c: &Container) -> bool {
    idle_raw_loads_of(hash(c))
}

fn idle_raw_loads_of(h: u64) -> bool {
    IDLE_RAW_LOADS.contains(&h)
}

/// Programs whose scalar buffer reads (`s_buffer_load_dword*`) of a table's SRV at an offset
/// the code computes must stop at the title's view (`Lower::smem`): each such entry is taken
/// as a slot alone (`HostShader::slot_views`), so the host binds a raw view with the title's
/// bounds and D3D12 gives zero past it, as the console's range check does. Elsewhere the
/// entry may be served from the whole-heap view (`BYTES_IN_HEAP`), which keeps the view's
/// start but not its end. What the program reads past its view: with the entries.
const BOUNDED_SCALAR_READS: &[u64] = include!("by_hash/bounded_scalar_reads.rs");

/// Programs whose samples of the console's 2D array dimension read a cube array (`lower`,
/// `array_kind`): the code works out a face (`v_cubeid`) and adds 8 times the slice, and the title
/// binds a cube array's view. Read as a 2D array, the sample gives nothing (black).
/// What each reads: with the entries.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
const CUBE_ARRAYS: &[u64] = include!("by_hash/cube_arrays.rs");

/// `LEONIDA_CUBE_ARRAYS`: on unless `0`, which leaves [`CUBE_ARRAYS`] out (those samples come back
/// black, as before). The key of each listed program takes it ([`rules_for`]); no other reads it.
fn cube_arrays_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_CUBE_ARRAYS").ok().as_deref().map(str::trim) != Some("0"))
}

/// Pixel programs that read the words of their tables' lists through root constant buffers, as
/// every compute program does (`shader::root_lists`). The constant cache serves a word every pixel
/// reads at one place faster than a memory load does, but each draw sets the buffers and the cache is
/// small, so not every pixel program gains: those here do, or are of a kind that does (with the
/// entries). `LEONIDA_ROOT_TABLES_PIXEL=0` leaves them all out.
const ROOT_LISTS: &[u64] = include!("by_hash/root_lists.rs");

/// Where the two halves of a console wave must meet, in programs whose group is that one wave and
/// whose code relies on its lanes moving together (`lower`, `Lower::view_barrier`): the byte offset
/// of each instruction the group waits ahead of. What one half reads and the other replaces: with
/// the entries. Only where the host's waves are of 32 lanes; one of 64 is the console's.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
const HALVES_MEET: &[(u64, &[usize])] = include!("by_hash/halves_meet.rs");

/// Programs that write a value to group memory under a branch and read it where the lanes have
/// come together again, with nothing between the two: on the console the wave does one after the
/// other, but a driver may read first. A fence of the group's memory goes ahead of each access, as
/// it does for every program of an Intel card (`LDS_WAVE_FENCE`); no thread waits.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
const GROUP_FENCES: &[u64] = include!("by_hash/group_fences.rs");

/// Compute programs whose loops are left after fewer turns than the general limit (4,096, `lower::LOOP_LIMIT`), and after
/// how many: only the loops not proved to end by themselves (`bitcode::opt`'s `bounded_loops`).
///
/// Fire on a burning car, thing or person: for every pixel of a tile the programs walk a list of fire volumes. The walk
/// ends at record 0xFFFF, or once the pixel is as bright as it gets, and nothing else bounds it. A list without an end
/// (its records not written yet, or noughts: record 0 names itself) is walked by every pixel up to the limit, each turn
/// giving what the first gave.
///
/// Particles that begin on a model's surface: the programs take work from counters in group memory until every lane says
/// that none is left, with a dozen group waits a turn.
///
/// Off unless `LEONIDA_FIRE_ROUNDS=1`: that these walks reach the limit was said of another port, and is not seen here yet
/// (a diagnostics build with `LEONIDA_LOOP_REPORT=1` names the program and the loop that does). A tile with more fires
/// than this would lose the last ones.
// Adapted: see docs/credits.md.
const ROUNDS: &[(u64, u32)] = &[
    (0x2e92_491c_2ae5_472b, 64),
    (0xda90_3250_b26c_2b55, 64),
    (0xe5ac_0f57_2b96_838e, 64),
    (0xe906_7a02_d77c_7de4, 64),
    (0xe99d_19aa_c5b0_bcb4, 64),
    (0xf8b9_b39e_20d5_9780, 64),
    (0xff8f_e948_b132_510f, 64),
    (0x18d9_57e6_2926_ed3e, 256),
    (0x407e_ca66_9212_d400, 256),
    (0x57f1_b81d_e55c_2842, 256),
    (0x5e3d_d99e_0f06_7aee, 256),
    (0x9fe7_1156_6bec_0d0a, 256),
    (0xae0d_eeaf_e219_c15c, 256),
];

/// `LEONIDA_FIRE_ROUNDS`: off unless `1`. Only the keys of the programs of [`ROUNDS`] depend on it.
fn fire_rounds() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_FIRE_ROUNDS").is_ok_and(|v| v.trim() == "1"))
}

fn rounds_of(h: u64, on: bool) -> Option<u32> {
    ROUNDS.iter().find(|r| on && r.0 == h).map(|r| r.1)
}

/// The lowering details switched on for one program. The default switches nothing on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lowering {
    /// [`ALIKE`].
    pub alike: bool,
    /// [`HALF_WAVE_LDS`].
    pub halves: bool,
    /// [`BATCHED_LANE_READS`].
    pub batch: bool,
    /// [`COUNTED_VIEWS`].
    pub counted: bool,
    /// [`CHOSEN_SAMPLERS`].
    pub chosen_samplers: bool,
    /// [`OWN_BARRIERS`]: the dwords of LDS the program's own arrays take.
    pub own_barriers: Option<u32>,
    /// [`ORDERED_VIEWS`].
    pub ordered_views: bool,
    /// [`EXCHANGED_ADDS`].
    pub exchanged_adds: bool,
    /// [`ROUNDED_POINT_SAMPLES`].
    pub rounded_points: bool,
    /// [`BOUNDED_SCALAR_READS`].
    pub bounded_scalar_reads: bool,
    /// [`CUBE_ARRAYS`].
    pub cube_arrays: bool,
    /// Table view containing a scalar unsigned UAV: user-data index and table dword.
    pub uint_buffer: Option<(u8, u32)>,
    /// [`SHADOW_ATLAS_LAYOUT`]: rewrite shadow-atlas packing/unpacking to `value << 2 | class`.
    pub shadow_atlas: bool,
    /// [`SUBMERGED_VOLUME_COLUMNS`]: partition 3D volume XY columns by dispatch group.
    pub submerged_volume_columns: bool,
    /// [`DECAL_FINITE_MATH`]: 0 off, 1 guard `rsq`/`sqrt`.
    pub decal_finite_math: u8,
    /// [`DECAL_GUARDED_RECIPROCALS`]: the machine offsets of the `v_rcp_f32` to guard.
    pub decal_guarded_reciprocals: &'static [usize],
    /// [`RAY_CHECKED_TAPS`].
    pub ray_checked: Option<RayChecked>,
    /// [`UNTRACED_RAYS`].
    pub untraced_ray: Option<usize>,
    /// [`ROOT_LISTS`].
    pub root_lists: bool,
    /// [`HALVES_MEET`].
    pub halves_meet: &'static [usize],
    /// [`GROUP_FENCES`].
    pub group_fence: bool,
    /// [`ROUNDS`].
    pub rounds: Option<u32>,
    /// The program's hash and the ray-tracing diagnostics switched on for it
    /// (`sites::rt_diagnostics`): only where one is on and its sites give the corners
    /// (`sites::gives_corners`).
    pub rt_diagnostics: Option<(u64, u8)>,
}

#[cfg(test)]
thread_local! {
    /// For tests: the details [`lowering_of`] gives every program on this thread.
    static LOWERING_TEST: std::cell::Cell<Option<Lowering>> = const { std::cell::Cell::new(None) };
}

/// The lowering details of the program in `c`.
pub(super) fn lowering(c: &Container) -> Lowering {
    lowering_of(hash(c))
}

fn lowering_of(h: u64) -> Lowering {
    #[cfg(test)]
    if let Some(l) = LOWERING_TEST.get() {
        return l;
    }
    Lowering {
        alike: ALIKE.contains(&h),
        halves: HALF_WAVE_LDS.contains(&h),
        batch: BATCHED_LANE_READS.contains(&h),
        counted: COUNTED_VIEWS.contains(&h),
        chosen_samplers: CHOSEN_SAMPLERS.contains(&h),
        own_barriers: OWN_BARRIERS.iter().find(|e| e.0 == h).map(|e| e.1),
        ordered_views: ORDERED_VIEWS.contains(&h),
        exchanged_adds: EXCHANGED_ADDS.contains(&h),
        rounded_points: ROUNDED_POINT_SAMPLES.contains(&h),
        bounded_scalar_reads: BOUNDED_SCALAR_READS.contains(&h),
        cube_arrays: CUBE_ARRAYS.contains(&h) && cube_arrays_on(),
        // The shadow and raster classifiers access packed tile flags through R32_UINT.
        uint_buffer: matches!(
            h,
            0x9991e29feaa26e3e | 0x67353810417f6c19 | 0x4e9b58cc637d9272 | 0xeae3498e6553afa8 | 0xb8f3f7979d6bbc50
        )
            .then_some((4, 480)),
        shadow_atlas: SHADOW_ATLAS_LAYOUT.contains(&h),
        submerged_volume_columns: h == SUBMERGED_VOLUME_COLUMNS,
        decal_finite_math: DECAL_FINITE_MATH.iter().find(|e| e.0 == h).map_or(0, |e| e.1),
        decal_guarded_reciprocals: DECAL_GUARDED_RECIPROCALS.iter().find(|e| e.0 == h).map_or(&[], |e| e.1),
        ray_checked: RAY_CHECKED_TAPS.iter().find(|e| e.0 == h).map(|e| e.1),
        untraced_ray: UNTRACED_RAYS.iter().find(|e| e.0 == h && untraced_rays_on()).map(|e| e.1),
        root_lists: ROOT_LISTS.contains(&h) && super::shader::root_tables_pixel(),
        halves_meet: HALVES_MEET
            .iter()
            .find(|e| e.0 == h && super::host_uses_wave32() && super::passes::halves_meet())
            .map_or(&[], |e| e.1),
        group_fence: GROUP_FENCES.contains(&h) && super::passes::halves_meet(),
        rounds: rounds_of(h, fire_rounds()),
        rt_diagnostics: rt_diagnostics_of(h, super::sites::rt_diagnostics()),
    }
}

/// [`Lowering::rt_diagnostics`] of the program with hash `h` for the diagnostics `on`.
fn rt_diagnostics_of(h: u64, on: u8) -> Option<(u64, u8)> {
    (on != 0 && super::sites::gives_corners(h)).then_some((h, on))
}

thread_local! {
    /// The lowering details of the program being emitted on this thread ([`enter_lowering`]).
    static LOWERING: std::cell::Cell<Lowering> =
        const { std::cell::Cell::new(Lowering {
            alike: false,
            halves: false,
            batch: false,
            counted: false,
            chosen_samplers: false,
            own_barriers: None,
            ordered_views: false,
            exchanged_adds: false,
            rounded_points: false,
            bounded_scalar_reads: false,
            cube_arrays: false,
            uint_buffer: None,
            shadow_atlas: false,
            submerged_volume_columns: false,
            decal_finite_math: 0,
            decal_guarded_reciprocals: &[],
            ray_checked: None,
            untraced_ray: None,
            root_lists: false,
            halves_meet: &[],
            group_fence: false,
            rounds: None,
            rt_diagnostics: None,
        }) };
}

/// Restores the details that held before [`enter_lowering`] when dropped.
pub(super) struct EnteredLowering(Lowering);

impl Drop for EnteredLowering {
    fn drop(&mut self) {
        LOWERING.set(self.0);
    }
}

/// Makes `l` the current details on this thread until the result is dropped: the lowering
/// reads them ([`current_lowering`]) for every form of the program it tries.
pub(super) fn enter_lowering(l: Lowering) -> EnteredLowering {
    EnteredLowering(LOWERING.replace(l))
}

/// The lowering details of the program being emitted on this thread; none outside
/// [`enter_lowering`].
pub(super) fn current_lowering() -> Lowering {
    LOWERING.get()
}

/// Programs whose stripped forms (`ir::without_early_outs`, `ir::without_skips`, alone or under
/// the wave-wide branches) keep each `s_cbranch_execz` they leave out as a mark, and keep a wave
/// that has no lane left there from what the console does not run behind it (`ir::gone_on`,
/// `lower::Lower::gone`): at an early-out it ends; behind a skip it loads and stores nothing and
/// leaves every loop at its next test. What in the console code asks for it: with the entries.
///
/// Keyed by hash so that no other program reaches the code: CS_ClusterLightsWorldSpace
/// (d3e5b737ea7cc150), whose APPROXIMATE local-waves form also leaves early-outs out, chose
/// another form with it and stays as it was.
pub(super) const STRIPPED_GONE: &[u64] = include!("by_hash/stripped_gone.rs");

/// Whether the program in `c` is one of [`STRIPPED_GONE`].
pub(super) fn stripped_gone(c: &Container) -> bool {
    stripped_gone_of(hash(c))
}

fn stripped_gone_of(h: u64) -> bool {
    STRIPPED_GONE.contains(&h)
}

/// The hash `c` is known by, as a number (its 16 hex digits).
pub(super) fn hash(c: &Container) -> u64 {
    let h = blake3::hash(c.raw);
    u64::from_be_bytes(h.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// The rule for the program in `c`, if it has one.
pub(super) fn rule(c: &Container) -> Option<Rule> {
    #[cfg(test)]
    if let Some(rule) = TEST_RULE.get() {
        return Some(rule);
    }
    rule_of(hash(c))
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the rule of every program, whatever its hash.
    pub(super) static TEST_RULE: std::cell::Cell<Option<Rule>> = const { std::cell::Cell::new(None) };
}

fn rule_of(h: u64) -> Option<Rule> {
    WHOLE.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// [`rules_for`] of a program no table names.
pub const NO_RULES: [u8; 32] = [0; 32];

fn scoped_digest(cell: &'static std::sync::OnceLock<[u8; 32]>, text: &'static str) -> &'static [u8; 32] {
    cell.get_or_init(|| *blake3::hash(text.as_bytes()).as_bytes())
}

fn scoped_rayquery_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_RAYQUERY)
}

fn scoped_alike_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_ALIKE)
}

fn scoped_own_bits_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_OWN_BITS)
}

fn scoped_sites_derive_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_SITES_DERIVE)
}

fn scoped_pairs_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_PAIRS)
}

fn scoped_intersect_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_INTERSECT)
}

fn scoped_perm_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_PERM)
}

fn scoped_counted_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_COUNTED)
}

pub(super) fn tag13_gate(program: &crate::native::NativeProgram, host_wave32: bool) -> bool {
    host_wave32
        && program.wave64
        && matches!(
            program.io,
            crate::native::StageIo::Cs(cs) if cs.threads.iter().product::<u32>() > 32
        )
}

/// The rules by hash and optional subsystem sources that apply to `container`,
/// as one digest (tags 1–7 for rules/tables, and tags 11–17 for scoped
/// subsystems: `rayquery.rs` + `sites/derive.rs` for `sites`, `alike.rs` for
/// `ALIKE`, `own_bits.rs` for wave64 CS > 32 threads on wave32 hosts,
/// `bitcode/pairs.rs` for `Rule::LanePairs` on wave64 CS targeting wave32,
/// `intersect.rs` for BVH ops, `lower/perm.rs` for `v_perm_b32`/`v_movrel*`,
/// and `counted.rs` for backward branches); [`NO_RULES`] when none applies.
pub fn rules_for(container: &[u8]) -> [u8; 32] {
    let Ok(c) = Container::parse(container) else {
        return NO_RULES;
    };
    let h = hash(&c);
    let program = super::translated_program(&c).ok();
    let r = rules(&c);
    let digest = rules_digest(
        h,
        program.as_ref(),
        r,
        super::host_uses_wave32(),
        #[cfg(test)]
        None,
    );
    // And `LEONIDA_POINT_ROUNDING` where it moves samples of this program
    // (`point_round::moved_of`): every other program keeps its key.
    let digest = super::point_round::keyed(digest, super::point_round::moved_of(&c, h, program.as_ref()));
    // And the bits of `LEONIDA_CONSTANTS_CBV` this program is translated with
    // (`shader::constants_cbv_for`), where there are any: a program they leave
    // out keeps its key.
    let digest = match super::shader::constants_cbv_for(h) {
        0 => digest,
        bits => {
            let mut f = blake3::Hasher::new();
            f.update(&digest);
            f.update(b"LEONIDA_CONSTANTS_CBV=");
            f.update(&bits.to_le_bytes());
            *f.finalize().as_bytes()
        }
    };
    // And the form a replacement takes, for the programs that have one.
    let digest = super::shader::replaced_keyed(digest, h);
    // (the code is scanned only with the switch on)
    let on = super::lower::cube_grad_sample();
    let cube_grads = on
        && program
            .as_ref()
            .is_none_or(|p| crate::gfx10::scan_features(&p.patched_code()).cube_grads);
    let digest = cube_grads_keyed(digest, on, cube_grads);
    // And `LEONIDA_RT_DEGENERATE_NORMAL` where the program's sites give the committed
    // triangle's corners (`sites::gives_corners`): every other program keeps its key.
    let on = super::sites::degenerate_normal();
    let digest = degenerate_normal_keyed(digest, on, on && super::sites::gives_corners(h));
    // And `LEONIDA_RT_STAND_IN_CORNERS` for those programs too.
    let on = super::sites::stand_in_corners();
    let digest = stand_in_corners_keyed(digest, on, on && super::sites::gives_corners(h));
    // option-only: begin
    // And `LEONIDA_CLASS_BITS` for the programs with a float class test against a constant.
    let digest = super::class_bits::keyed(digest, program.as_ref());
    // And the forms of a Radeon's that take some programs only (`amd::keyed`): every other program keeps its key.
    let digest = super::amd::keyed(digest, h, program.as_ref());
    // And a limit that is lifted (`lifted_limits::LIMITS`).
    let digest = super::lifted_limits::keyed(digest, h);
    // And products made without a 64-bit number (`halved_products::PROGRAMS`).
    let digest = super::halved_products::keyed(digest, h);
    // And corners held within bounds (`bounded_positions::PROGRAMS`).
    let digest = super::bounded_positions::keyed(digest, h);
    // And a group's number put together from two (`folded_groups::PROGRAMS`).
    let digest = super::folded_groups::keyed(digest, h);
    // option-only: end
    // And the ray-tracing diagnostics switched on, for those programs too.
    rt_diagnostics_keyed(digest, rt_diagnostics_of(h, super::sites::rt_diagnostics()))
}

/// `digest` ([`rules_for`]) with the ray-tracing diagnostics a program is lowered with
/// ([`Lowering::rt_diagnostics`]): marked with their bits where there are any, as it was
/// elsewhere.
fn rt_diagnostics_keyed(digest: [u8; 32], diagnostics: Option<(u64, u8)>) -> [u8; 32] {
    let Some((_, bits)) = diagnostics else {
        return digest;
    };
    let mut f = blake3::Hasher::new();
    f.update(&digest);
    f.update(b"LEONIDA_RT_DIAGNOSTICS=");
    f.update(&[bits]);
    *f.finalize().as_bytes()
}

/// `digest` ([`rules_for`]) with `LEONIDA_RT_STAND_IN_CORNERS` (`sites::stand_in_corners`, `on`
/// or not) for a program whose sites give the committed triangle's corners (`corners`):
/// marked where the switch is on and changes the program, as it was elsewhere.
fn stand_in_corners_keyed(digest: [u8; 32], on: bool, corners: bool) -> [u8; 32] {
    if !(on && corners) {
        return digest;
    }
    let mut f = blake3::Hasher::new();
    f.update(&digest);
    f.update(b"LEONIDA_RT_STAND_IN_CORNERS=1");
    *f.finalize().as_bytes()
}

/// `digest` ([`rules_for`]) with `LEONIDA_RT_DEGENERATE_NORMAL` (`sites::degenerate_normal`,
/// `on` or not) for a program whose sites give the committed triangle's corners (`corners`):
/// marked where the switch is on and changes the program, as it was elsewhere.
fn degenerate_normal_keyed(digest: [u8; 32], on: bool, corners: bool) -> [u8; 32] {
    if !(on && corners) {
        return digest;
    }
    let mut f = blake3::Hasher::new();
    f.update(&digest);
    f.update(b"LEONIDA_RT_DEGENERATE_NORMAL=1");
    *f.finalize().as_bytes()
}

/// `digest` ([`rules_for`]) with `LEONIDA_CUBE_GRAD_SAMPLE` (`lower::cube_grad_sample`, `on` or
/// not) for a program that samples a cube with explicit gradients (`cube_grads`, or one whose
/// code does not decode): marked where the switch is on and changes the program, as it was
/// elsewhere.
fn cube_grads_keyed(digest: [u8; 32], on: bool, cube_grads: bool) -> [u8; 32] {
    if !(on && cube_grads) {
        return digest;
    }
    let mut f = blake3::Hasher::new();
    f.update(&digest);
    f.update(b"LEONIDA_CUBE_GRAD_SAMPLE=1");
    *f.finalize().as_bytes()
}

fn rules_digest(
    h: u64,
    program: Option<&crate::native::NativeProgram>,
    r: Rules,
    host_wave32: bool,
    #[cfg(test)] tags: Option<&mut Vec<u64>>,
) -> [u8; 32] {
    rules_digest_with_scoped(
        h,
        program,
        r,
        host_wave32,
        scoped_rayquery_digest(),
        scoped_sites_derive_digest(),
        scoped_alike_digest(),
        scoped_own_bits_digest(),
        scoped_pairs_digest(),
        scoped_intersect_digest(),
        scoped_perm_digest(),
        scoped_counted_digest(),
        #[cfg(test)]
        tags,
    )
}

#[allow(clippy::too_many_arguments)]
fn rules_digest_with_scoped(
    h: u64,
    program: Option<&crate::native::NativeProgram>,
    r: Rules,
    host_wave32: bool,
    scoped_rayquery: &[u8; 32],
    scoped_sites_derive: &[u8; 32],
    scoped_alike: &[u8; 32],
    scoped_own_bits: &[u8; 32],
    scoped_pairs: &[u8; 32],
    scoped_intersect: &[u8; 32],
    scoped_perm: &[u8; 32],
    scoped_counted: &[u8; 32],
    #[cfg(test)] mut tags: Option<&mut Vec<u64>>,
) -> [u8; 32] {
    let mut f = Feed(blake3::Hasher::new());
    let mut any = false;
    macro_rules! push_tag {
        ($tag:expr) => {{
            f.u64($tag);
            #[cfg(test)]
            if let Some(log) = tags.as_deref_mut() {
                log.push($tag);
            }
        }};
    }
    // [`CODE`], by the code of the program `translate` builds from
    // (`NativeProgram::patched_code`), on this host
    for rule in program.into_iter().flat_map(|p| code_rules(&p.code)) {
        let Code { len, fnv, from, to, words, every_host } = rule;
        push_tag!(1);
        f.usize(*len);
        f.u64(*fnv);
        f.usize(*from);
        f.usize(*to);
        f.list(words, |f, &w| f.u32(w));
        f.bool(*every_host);
        any = true;
    }
    // [`MOVED`], as the rule of [`CODE`] it comes to
    if let Some((code, moved)) = program.and_then(|p| Some((&p.code, moved_rule(&p.code)?))) {
        push_tag!(1);
        f.usize(moved.len);
        f.u64(moved.fnv);
        f.usize(moved.from);
        f.usize(moved.to);
        f.list(&moved.words(code), |f, &w| f.u32(w));
        f.bool(true);
        any = true;
    }
    // [`LDS_BYTES`], by the same key
    if let Some(bytes) = program.and_then(|p| lds_rule(&p.code)) {
        push_tag!(23);
        f.u32(bytes);
        any = true;
    }
    // [`TABLE`], by the code's key
    if r != Rules::default() {
        let Rules { swizzle_exec, unread } = r;
        push_tag!(2);
        f.bool(swizzle_exec);
        f.list(unread, |f, u| {
            let Unread { join, from, regs } = u;
            f.usize(*join);
            f.usize(*from);
            f.list(regs, |f, &r| f.reg(r));
        });
        any = true;
    }
    // [`WHOLE`]
    if let Some(rule) = rule_of(h) {
        push_tag!(3);
        f.u64(match rule {
            Rule::WaveWide => 0,
            Rule::LanePairs => 1,
            Rule::ConsoleBranches => 2,
            Rule::WaveWideMade => 3,
            Rule::LocalWaves => 4,
            Rule::LanePairsFirst => 5,
        });
        any = true;
    }
    // the lowering lists
    let l = lowering_of(h);
    if l != Lowering::default() {
        let Lowering {
            alike, halves, batch, counted, chosen_samplers, own_barriers, ordered_views, exchanged_adds,
            rounded_points, bounded_scalar_reads, cube_arrays, uint_buffer, shadow_atlas, submerged_volume_columns,
            decal_finite_math, decal_guarded_reciprocals, ray_checked, untraced_ray, root_lists, halves_meet, group_fence,
            rounds,
            // keyed by `rt_diagnostics_keyed`, only where on
            rt_diagnostics: _,
        } = l;
        push_tag!(4);
        for on in [alike, halves, batch, counted, chosen_samplers] {
            f.bool(on);
        }
        match own_barriers {
            None => f.u64(0),
            Some(dwords) => {
                f.u64(1);
                f.u32(dwords);
            }
        }
        f.bool(ordered_views);
        f.bool(exchanged_adds);
        if let Some((user_data, dword)) = uint_buffer {
            f.u64(8);
            f.u64(u64::from(user_data));
            f.u32(dword);
        }
        // Only when on, so that the digest of every program the list does not name stays
        // as it was.
        if bounded_scalar_reads {
            f.u64(9);
        }
        if rounded_points {
            f.u64(10);
        }
        if cube_arrays {
            f.u64(26);
        }
        if shadow_atlas {
            f.u64(19);
        }
        if submerged_volume_columns {
            f.u64(20);
        }
        if decal_finite_math != 0 {
            f.u64(21);
            f.u8(decal_finite_math);
        }
        if !decal_guarded_reciprocals.is_empty() {
            f.u64(23);
            f.u32(decal_guarded_reciprocals.len() as u32);
            for &at in decal_guarded_reciprocals {
                f.u64(at as u64);
            }
        }
        if let Some(RayChecked { radiance, ray_id, no_ray, taps }) = ray_checked {
            f.u64(24);
            for (slot, dword) in [radiance, ray_id] {
                f.u8(slot);
                f.u32(dword);
            }
            f.u32(no_ray);
            f.list(taps, |f, &at| f.usize(at));
        }
        if root_lists {
            f.u64(25);
        }
        if !halves_meet.is_empty() {
            f.u64(27);
            f.list(halves_meet, |f, &at| f.usize(at));
        }
        if group_fence {
            f.u64(28);
        }
        if let Some(rounds) = rounds {
            f.u64(29);
            f.u32(rounds);
        }
        if let Some(at) = untraced_ray {
            f.u64(30);
            f.usize(at);
        }
        any = true;
    }
    if idle_lds_reads_of(h) {
        push_tag!(5);
        any = true;
    }
    if idle_raw_loads_of(h) {
        push_tag!(22);
        any = true;
    }
    if stripped_gone_of(h) {
        push_tag!(6);
        any = true;
    }
    // (tag 7 + tag 11 for scoped `emit/rayquery.rs` and `emit/sites/derive.rs`)
    let has_site = super::sites::feed(h, &mut f);
    if has_site {
        #[cfg(test)]
        if let Some(log) = tags.as_deref_mut() {
            log.push(7);
        }
        push_tag!(11);
        f.bytes(scoped_rayquery);
        f.bytes(scoped_sites_derive);
        f.bool(super::sites::skip_procedural());
        f.bool(super::sites::committed_guard());
        any = true;
    }
    if l.alike {
        push_tag!(12);
        f.bytes(scoped_alike);
        any = true;
    }
    if program.is_some_and(|p| tag13_gate(p, host_wave32)) {
        push_tag!(13);
        f.bytes(scoped_own_bits);
        any = true;
    }
    if host_wave32
        && matches!(rule_of(h), Some(Rule::LanePairs | Rule::LanePairsFirst))
        && program.is_none_or(|p| p.stage == crate::native::HwStage::Cs && p.wave64)
    {
        push_tag!(14);
        f.bytes(scoped_pairs);
        any = true;
    }
    let features = program.map_or(crate::gfx10::CodeFeatures::ALL, |p| {
        crate::gfx10::scan_features(&p.patched_code())
    });
    if features.bvh {
        push_tag!(15);
        f.bytes(scoped_intersect);
        any = true;
    }
    if features.perm_or_indexed_vgpr {
        push_tag!(16);
        f.bytes(scoped_perm);
        any = true;
    }
    if features.backward_branch || has_site {
        push_tag!(17);
        f.bytes(scoped_counted);
        any = true;
    }
    if any { *f.0.finalize().as_bytes() } else { NO_RULES }
}

/// The encoding [`rules_for`] digests: every number as 8 bytes little-endian, a list with its
/// length first, a choice by a number of its own.
pub(super) struct Feed(blake3::Hasher);

impl Feed {
    pub(super) fn u64(&mut self, v: u64) {
        self.0.update(&v.to_le_bytes());
    }

    pub(super) fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    pub(super) fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }

    pub(super) fn u8(&mut self, v: u8) {
        self.u64(u64::from(v));
    }

    pub(super) fn bool(&mut self, v: bool) {
        self.u64(u64::from(v));
    }

    pub(super) fn reg(&mut self, r: Reg) {
        match r {
            Reg::S(n) => {
                self.u64(0);
                self.u8(n);
            }
            Reg::Scc => self.u64(1),
            Reg::V(n) => {
                self.u64(2);
                self.u8(n);
            }
        }
    }

    pub(super) fn list<T>(&mut self, items: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            each(self, item);
        }
    }

    pub(super) fn bytes(&mut self, v: &[u8]) {
        self.usize(v.len());
        self.0.update(v);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_programs_of_sound_legacy_products_are_sorted() {
        assert!(super::SOUND_LEGACY_MULS.is_sorted_by(|a, b| a < b));
    }

    use super::*;

    /// `LEONIDA_CUBE_GRAD_SAMPLE` marks the key only where it is on and the program samples a
    /// cube with explicit gradients: every other key stays as it was.
    #[test]
    fn the_cube_gradient_switch_keys_only_the_programs_it_changes() {
        let digest = [7u8; 32];
        assert_eq!(cube_grads_keyed(digest, false, false), digest);
        assert_eq!(cube_grads_keyed(digest, false, true), digest);
        assert_eq!(cube_grads_keyed(digest, true, false), digest);
        let marked = cube_grads_keyed(digest, true, true);
        assert_ne!(marked, digest);
        assert_ne!(cube_grads_keyed(NO_RULES, true, true), NO_RULES);
        assert_ne!(cube_grads_keyed(NO_RULES, true, true), marked);
    }

    /// `LEONIDA_RT_DEGENERATE_NORMAL` marks the key only where it is on and the program's sites
    /// give the committed triangle's corners: every other key stays as it was.
    #[test]
    fn the_degenerate_normal_switch_keys_only_the_programs_it_changes() {
        let digest = [7u8; 32];
        assert_eq!(degenerate_normal_keyed(digest, false, false), digest);
        assert_eq!(degenerate_normal_keyed(digest, false, true), digest);
        assert_eq!(degenerate_normal_keyed(digest, true, false), digest);
        let marked = degenerate_normal_keyed(digest, true, true);
        assert_ne!(marked, digest);
        assert_ne!(marked, cube_grads_keyed(digest, true, true));
    }

    /// `LEONIDA_RT_STAND_IN_CORNERS` marks the key only where it is on and the program's sites
    /// give the committed triangle's corners, and not as the degenerate-normal switch does.
    #[test]
    fn the_stand_in_corners_switch_keys_only_the_programs_it_changes() {
        let digest = [7u8; 32];
        assert_eq!(stand_in_corners_keyed(digest, false, false), digest);
        assert_eq!(stand_in_corners_keyed(digest, false, true), digest);
        assert_eq!(stand_in_corners_keyed(digest, true, false), digest);
        let marked = stand_in_corners_keyed(digest, true, true);
        assert_ne!(marked, digest);
        assert_ne!(marked, degenerate_normal_keyed(digest, true, true));
        assert_ne!(stand_in_corners_keyed(degenerate_normal_keyed(digest, true, true), true, true), marked);
    }

    /// The ray-tracing diagnostics mark the key only where one is on for the program (its sites
    /// give the corners), each set of them in its own way.
    #[test]
    fn the_rt_diagnostics_key_only_the_programs_they_change() {
        use super::super::sites::{RT_ALPHA_LOD0, RT_GLOBAL_LOAD_CHECK, RT_STORE_SCRUB, gives_corners, program_hash};
        let digest = [7u8; 32];
        assert_eq!(rt_diagnostics_keyed(digest, None), digest);
        let marks: Vec<_> = [RT_STORE_SCRUB, RT_ALPHA_LOD0, RT_GLOBAL_LOAD_CHECK, RT_STORE_SCRUB | RT_ALPHA_LOD0]
            .into_iter()
            .map(|bits| rt_diagnostics_keyed(digest, Some((1, bits))))
            .collect();
        for (k, m) in marks.iter().enumerate() {
            assert_ne!(*m, digest);
            assert!(marks[k + 1..].iter().all(|o| o != m));
            assert_ne!(*m, stand_in_corners_keyed(digest, true, true));
        }
        // Off, no program takes them; on, only those whose sites give the corners.
        let corners = (0..).map_while(program_hash).find(|&h| gives_corners(h)).expect("a program");
        let other = (0..).map_while(program_hash).find(|&h| !gives_corners(h)).expect("a program");
        assert_eq!(rt_diagnostics_of(corners, 0), None);
        assert_eq!(rt_diagnostics_of(corners, RT_STORE_SCRUB), Some((corners, RT_STORE_SCRUB)));
        assert_eq!(rt_diagnostics_of(other, RT_STORE_SCRUB | RT_ALPHA_LOD0 | RT_GLOBAL_LOAD_CHECK), None);
        assert_eq!(rt_diagnostics_of(0, RT_STORE_SCRUB), None);
        assert_eq!(lowering_of(0).rt_diagnostics, None);
    }

    /// The candidate bodies are found by machine offset, from the first instruction up to J.
    #[test]
    fn a_candidate_body_is_found_by_offset() {
        use super::super::sites::{in_candidate_body, program_hash, rt_diagnostic_programs};
        let n = rt_diagnostic_programs();
        assert!(n > 0 && n < (0..).map_while(program_hash).count());
        let (h, c, j) = (0..)
            .map_while(program_hash)
            .find_map(|h| {
                super::super::sites::candidate_body_of(h).map(|(c, j)| (h, c, j))
            })
            .expect("a program with a candidate body");
        assert!(in_candidate_body(h, c));
        assert!(in_candidate_body(h, j - 4));
        assert!(!in_candidate_body(0, c));
    }

    /// Each program once per table: of a hash [`TABLE`], [`WHOLE`] or [`OWN_BARRIERS`] names
    /// twice only the first entry would be read, and a list that names one twice holds a copy
    /// meant for another program. ([`CODE`] may hold several stretches of one program's code.)
    /// The tables are grouped by program family, not sorted; lookups and [`rules_for`] do not
    /// depend on the order.
    #[test]
    fn tables_name_each_program_once() {
        let tables: [(&str, Vec<u64>); 15] = [
            ("TABLE", TABLE.iter().map(|e| e.0).collect()),
            ("WHOLE", WHOLE.iter().map(|e| e.0).collect()),
            ("OWN_BARRIERS", OWN_BARRIERS.iter().map(|e| e.0).collect()),
            ("IDLE_LDS_READS", IDLE_LDS_READS.to_vec()),
            ("ALIKE", ALIKE.to_vec()),
            ("HALF_WAVE_LDS", HALF_WAVE_LDS.to_vec()),
            ("BATCHED_LANE_READS", BATCHED_LANE_READS.to_vec()),
            ("COUNTED_VIEWS", COUNTED_VIEWS.to_vec()),
            ("CHOSEN_SAMPLERS", CHOSEN_SAMPLERS.to_vec()),
            ("ORDERED_VIEWS", ORDERED_VIEWS.to_vec()),
            ("EXCHANGED_ADDS", EXCHANGED_ADDS.to_vec()),
            ("BOUNDED_SCALAR_READS", BOUNDED_SCALAR_READS.to_vec()),
            ("STRIPPED_GONE", STRIPPED_GONE.to_vec()),
            ("ROOT_LISTS", ROOT_LISTS.to_vec()),
            ("CUBE_ARRAYS", CUBE_ARRAYS.to_vec()),
        ];
        for (name, table) in tables {
            let mut seen = std::collections::HashSet::new();
            let twice: Vec<String> = table
                .iter()
                .filter(|&&h| !seen.insert(h))
                .map(|h| format!("{h:016x}"))
                .collect();
            assert!(twice.is_empty(), "{name} names {twice:?} more than once");
        }
    }

    #[test]
    fn scoped_and_core_sources_are_disjoint_and_unparsed_rules_stay_empty() {
        let core = crate::sources();
        let scoped = crate::scoped_sources();
        let aux = crate::aux_sources();
        assert!(!core.is_empty());
        // option-only: begin
        // (and the options' own file, `emit::postfx`, in the key of what it changes alone)
        // (and the reflections' second translation, `emit::raw_reflections`, and `emit::class_bits`, likewise)
        // (and the nested joins of a Radeon's one program, `emit::amd::NESTS`)
        // (and the counts of an Intel card's rays, `emit::amd::JOINED_ADDS`)
        // (and the products without a 64-bit number, `emit::halved_products`)
        // (and the corners held within bounds, `emit::bounded_positions`)
        // (and a group's number put together from two, `emit::folded_groups`)
        assert_eq!(scoped.len(), 19);
        assert!(scoped[8..].iter().all(|s| !core.contains(s) && !aux.contains(s)));
        // Their tests are an auxiliary source more. The count of those below stands in the key of an AMD host, where a
        // new number would cost its players every translation: the file is looked at here, and not counted there.
        let tests = include_str!("lower/joined_adds_tests.rs");
        assert_eq!(aux.iter().filter(|&&s| s == tests).count(), 1);
        assert!(!core.contains(&tests) && !scoped.contains(&tests));
        let aux: Vec<&str> = aux.iter().copied().filter(|&s| s != tests).collect();
        let aux = aux.as_slice();
        let scoped = &scoped[..8];
        // option-only: end
        assert_eq!(scoped.len(), 8);
        // amd-only: begin
        assert_eq!(aux.len(), 10);
        // amd-only: end
        // amd-key: assert_eq!(aux.len(), 8);
        for s in scoped {
            assert!(!core.contains(s), "scoped source leaked into core sources");
            assert!(!aux.contains(s), "scoped source overlapped aux sources");
        }
        for s in aux {
            assert!(!core.contains(s), "aux source leaked into core sources");
        }
        assert_eq!(rules_for(b"not-a-dxbc"), NO_RULES);
    }

    /// Each program's key takes the bits of `LEONIDA_CONSTANTS_CBV` its translation
    /// takes: the default (15, bits 1 and 8 on), the default before bit 8 (7), the one
    /// before bit 1 (6) and none (0) give four keys, so a translation kept under one
    /// setting (a cache made before the default took bit 8, say) is never served under
    /// another.
    /// (A header-only container, built here: it parses and translates to nothing.)
    #[test]
    fn each_constants_cbv_setting_keys_a_program_apart() {
        use super::super::shader::{CONSTANTS_CBV_DEFAULT, CONSTANTS_CBV_TEST};
        let mut container = Vec::new();
        container.extend_from_slice(b"DXBC");
        container.extend_from_slice(&[0x5a; 16]);
        container.extend_from_slice(&1u32.to_le_bytes());
        container.extend_from_slice(&32u32.to_le_bytes());
        container.extend_from_slice(&0u32.to_le_bytes());
        assert!(Container::parse(&container).is_ok());
        let key = |bits: u32| {
            CONSTANTS_CBV_TEST.set(Some(bits));
            let key = rules_for(&container);
            CONSTANTS_CBV_TEST.set(None);
            key
        };
        let (default, before_8, earlier, none) = (key(CONSTANTS_CBV_DEFAULT), key(7), key(6), key(0));
        assert_eq!(CONSTANTS_CBV_DEFAULT, 15);
        assert_ne!(default, before_8, "the default and the one before bit 8 share a key");
        assert_ne!(before_8, earlier, "bit 1 on and off share a key");
        for (a, b) in [(default, earlier), (default, none), (before_8, none), (earlier, none)] {
            assert_ne!(a, b);
        }
        assert_eq!(default, key(15), "the key is the same for the same bits");
    }

    fn cs_program(wave64: bool, threads: [u32; 3]) -> crate::native::NativeProgram {
        crate::native::NativeProgram {
            stage: crate::native::HwStage::Cs,
            wave64,
            vgprs: 0,
            layout: Vec::new(),
            used: Vec::new(),
            io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 0, threads }),
            code: 0xBF81_0000u32.to_le_bytes().to_vec(),
        }
    }

    #[test]
    fn tag13_gate_respects_wave64_cs_threads_and_host() {
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0001;
        assert_eq!(rule_of(UNLISTED), None);
        for threads in [[64, 1, 1], [8, 8, 1], [128, 1, 1]] {
            let p = cs_program(true, threads);
            let mut tags = Vec::new();
            let d = rules_digest(UNLISTED, Some(&p), Rules::default(), true, Some(&mut tags));
            assert!(tags.contains(&13), "threads {threads:?} on wave32 host must emit tag 13");
            assert_ne!(d, NO_RULES);

            tags.clear();
            let d_off = rules_digest(UNLISTED, Some(&p), Rules::default(), false, Some(&mut tags));
            assert!(!tags.contains(&13), "wave64 host must not emit tag 13");
            assert_eq!(d_off, NO_RULES);
        }

        let small = cs_program(true, [32, 1, 1]);
        let mut tags = Vec::new();
        let d_small = rules_digest(UNLISTED, Some(&small), Rules::default(), true, Some(&mut tags));
        assert!(!tags.contains(&13));
        assert_eq!(d_small, NO_RULES);

        let w32 = cs_program(false, [64, 1, 1]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&w32), Rules::default(), true, Some(&mut tags));
        assert!(!tags.contains(&13));

        for stage in [crate::native::HwStage::Ps, crate::native::HwStage::Vs] {
            let mut gfx = cs_program(true, [64, 1, 1]);
            gfx.stage = stage;
            gfx.io = crate::native::StageIo::None;
            tags.clear();
            let _ = rules_digest(UNLISTED, Some(&gfx), Rules::default(), true, Some(&mut tags));
            assert!(!tags.contains(&13), "{stage:?} must not emit tag 13");
        }
    }

    #[test]
    fn tag13_includes_local_waves() {
        // `0x1aa247ed3653b616` has `Rule::LocalWaves` which falls back to `own_bits::find`.
        const H: u64 = 0x1aa247ed3653b616;
        assert_eq!(rule_of(H), Some(Rule::LocalWaves));
        let p = cs_program(true, [128, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(H, Some(&p), Rules::default(), true, Some(&mut tags));
        assert!(tags.contains(&3));
        assert!(tags.contains(&13), "LocalWaves fallback must keep tag 13");
    }

    #[test]
    fn tag12_iff_alike() {
        let p = cs_program(true, [32, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(ALIKE[0], Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&4));
        assert!(tags.contains(&12), "ALIKE entry must emit tag 12: {tags:?}");

        tags.clear();
        let _ = rules_digest(0xDEAD_BEEF_CAFE_0002, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&12));
    }

    #[test]
    fn tag11_iff_sites() {
        let h_site = super::super::sites::first_table_hash();
        let p = cs_program(false, [64, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(h_site, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(
            tags.contains(&7) && tags.contains(&11) && tags.contains(&17),
            "sites entry must emit tags 7, 11, and 17: {tags:?}"
        );

        tags.clear();
        let _ = rules_digest(0xDEAD_BEEF_CAFE_0003, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&7) && !tags.contains(&11) && !tags.contains(&17));
    }

    #[test]
    fn tags_14_to_17_gate_by_rule_and_code_features() {
        let to_bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0004;

        // Tag 14: Rule::LanePairs only on wave64 CS targeting wave32 host.
        let h_pairs = WHOLE
            .iter()
            .find(|(_, r)| *r == Rule::LanePairs)
            .expect("LanePairs rule entry")
            .0;
        let cs64 = cs_program(true, [64, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(h_pairs, Some(&cs64), Rules::default(), true, Some(&mut tags));
        assert!(tags.contains(&14), "LanePairs wave64 CS on wave32 must emit tag 14: {tags:?}");
        tags.clear();
        let _ = rules_digest(h_pairs, Some(&cs64), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&14), "wave64 host must not emit tag 14: {tags:?}");

        // Tag 15: BVH opcode (`image_bvh64_intersect_ray`: MIMG op 0xE7 => bit 7 in bit 0).
        let mut p_bvh = cs_program(false, [64, 1, 1]);
        p_bvh.code = to_bytes(&[0xF000_0000 | (0x67u32 << 18) | 1, 0x0000_0000, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_bvh), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&15) && !tags.contains(&16) && !tags.contains(&17), "{tags:?}");

        // Tag 16: v_perm_b32 / v_movrel*.
        let mut p_perm = cs_program(false, [64, 1, 1]);
        p_perm.code = to_bytes(&[0xD400_0000 | (0x344 << 16), 0x0402_0000, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_perm), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&16) && !tags.contains(&15) && !tags.contains(&17), "{tags:?}");

        // Tag 17: backward branch.
        let mut p_loop = cs_program(false, [64, 1, 1]);
        p_loop.code = to_bytes(&[0x0600_0200, 0xBF82_FFFE, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_loop), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&17) && !tags.contains(&15) && !tags.contains(&16), "{tags:?}");

        // None program fails closed on code feature tags (15..=17).
        tags.clear();
        let _ = rules_digest(UNLISTED, None, Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&15) && tags.contains(&16) && tags.contains(&17), "{tags:?}");
    }

    #[test]
    fn flipping_each_scoped_digest_changes_only_matching_programs() {
        let to_bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0011;
        let h_site = super::super::sites::first_table_hash();
        let h_alike = ALIKE[0];
        let h_pairs = WHOLE.iter().find(|(_, r)| *r == Rule::LanePairs).unwrap().0;

        let p_plain = cs_program(false, [64, 1, 1]);
        let p_own_off = cs_program(true, [32, 1, 1]);
        let p_own_on = cs_program(true, [64, 1, 1]);
        let p_pairs = {
            let mut p = cs_program(true, [32, 1, 1]);
            p.code = vec![0x00, 0x00, 0x81, 0xBF]; // s_endpgm
            p
        };
        let mut p_bvh = cs_program(false, [64, 1, 1]);
        p_bvh.code = to_bytes(&[0xF000_0000 | (0x67u32 << 18) | 1, 0x0000_0000, 0xBF81_0000]);
        let mut p_perm = cs_program(false, [64, 1, 1]);
        p_perm.code = to_bytes(&[0xD400_0000 | (0x344 << 16), 0x0402_0000, 0xBF81_0000]);
        let mut p_loop = cs_program(false, [64, 1, 1]);
        p_loop.code = to_bytes(&[0x0600_0200, 0xBF82_FFFE, 0xBF81_0000]);

        let base: [[u8; 32]; 8] = std::array::from_fn(|i| [0x10 + i as u8; 32]);
        let eval = |d: &[[u8; 32]; 8]| -> Vec<[u8; 32]> {
            vec![
                rules_digest_with_scoped(h_site, Some(&p_plain), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(h_alike, Some(&p_own_off), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(UNLISTED, Some(&p_own_on), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(h_pairs, Some(&p_pairs), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(UNLISTED, Some(&p_bvh), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(UNLISTED, Some(&p_perm), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(UNLISTED, Some(&p_loop), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                rules_digest_with_scoped(UNLISTED, Some(&p_plain), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
            ]
        };

        let ref_out = eval(&base);
        // Expected changed indices when each scoped module digest flips:
        // 0:rayquery -> [0], 1:sites/derive -> [0], 2:alike -> [1], 3:own_bits -> [2],
        // 4:pairs -> [3], 5:intersect -> [4], 6:perm -> [5], 7:counted -> [0, 6]
        let expected: [&[usize]; 8] = [&[0], &[0], &[1], &[2], &[3], &[4], &[5], &[0, 6]];
        for (slot, want_changed) in expected.iter().enumerate() {
            let mut mutated = base;
            mutated[slot][0] ^= 1;
            let got = eval(&mutated);
            for (idx, (g, r)) in got.iter().zip(ref_out.iter()).enumerate() {
                assert_eq!(
                    g != r,
                    want_changed.contains(&idx),
                    "slot {slot} flip mismatched at program index {idx}"
                );
            }
        }
    }

    /// #3683's three-bucket flip test, kept beside #3875's eight-bucket one (merge of
    /// both): the other five scoped digests are held fixed.
    #[test]
    fn flipping_rayquery_alike_own_bits_changes_only_matching_programs() {
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0010;
        let h_site = super::super::sites::first_table_hash();
        let h_alike = ALIKE[0];
        let p_w32 = cs_program(false, [64, 1, 1]);
        let p_own_off = cs_program(true, [32, 1, 1]);
        let p_own_on = cs_program(true, [64, 1, 1]);

        let d_rq0 = [0x11u8; 32];
        let d_al0 = [0x22u8; 32];
        let d_ob0 = [0x33u8; 32];
        let flip = |mut d: [u8; 32]| {
            d[0] ^= 1;
            d
        };
        let compute = |h, p: &crate::native::NativeProgram, hw32, rq: &[u8; 32], al: &[u8; 32], ob: &[u8; 32]| {
            let k = [0x44u8; 32];
            rules_digest_with_scoped(h, Some(p), Rules::default(), hw32, rq, &k, al, ob, &k, &k, &k, &k, None)
        };
        let baseline = [
            compute(h_site, &p_w32, true, &d_rq0, &d_al0, &d_ob0),
            compute(h_alike, &p_own_off, true, &d_rq0, &d_al0, &d_ob0),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &d_al0, &d_ob0),
            compute(UNLISTED, &p_w32, true, &d_rq0, &d_al0, &d_ob0),
        ];

        let after_rq = [
            compute(h_site, &p_w32, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(h_alike, &p_own_off, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(UNLISTED, &p_own_on, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(UNLISTED, &p_w32, true, &flip(d_rq0), &d_al0, &d_ob0),
        ];
        assert_ne!(after_rq[0], baseline[0]);
        assert_eq!(after_rq[1..], baseline[1..]);

        let after_al = [
            compute(h_site, &p_w32, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(h_alike, &p_own_off, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(UNLISTED, &p_w32, true, &d_rq0, &flip(d_al0), &d_ob0),
        ];
        assert_ne!(after_al[1], baseline[1]);
        assert_eq!(after_al[0], baseline[0]);
        assert_eq!(after_al[2..], baseline[2..]);

        let after_ob = [
            compute(h_site, &p_w32, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(h_alike, &p_own_off, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(UNLISTED, &p_w32, true, &d_rq0, &d_al0, &flip(d_ob0)),
        ];
        assert_ne!(after_ob[2], baseline[2]);
        assert_eq!(after_ob[..2], baseline[..2]);
        assert_eq!(after_ob[3], baseline[3]);

        let w64_base = compute(UNLISTED, &p_own_on, false, &d_rq0, &d_al0, &d_ob0);
        let w64_flip = compute(UNLISTED, &p_own_on, false, &d_rq0, &d_al0, &flip(d_ob0));
        assert_eq!(w64_flip, w64_base);
    }

    /// An entry of [`LDS_BYTES`] goes with code [`CODE`] replaces on every host (the header's
    /// LDS is right for the title's own code), in a header's 512-byte steps and inside the
    /// 32 KiB a host group may have.
    #[test]
    fn lds_bytes_go_with_replaced_code() {
        for &(len, fnv, bytes) in LDS_BYTES {
            assert!(
                CODE.iter().any(|r| r.len == len && r.fnv == fnv && r.every_host),
                "{len} bytes, {fnv:#018x}: LDS for code no rule of CODE replaces on every host"
            );
            assert!(
                bytes.is_multiple_of(512) && bytes <= 32 * 1024,
                "{fnv:#018x}: {bytes} bytes of LDS"
            );
            assert_eq!(LDS_BYTES.iter().filter(|e| e.0 == len && e.1 == fnv).count(), 1);
            assert_eq!(lds_rule_for_key(len, fnv), Some(bytes));
        }
        let s_endpgm_s_nop = [0x00, 0x00, 0x81, 0xBF, 0x00, 0x00, 0x80, 0xBF];
        assert_eq!(lds_rule(&s_endpgm_s_nop), None);
        let header = crate::native::ComputeIo { rsrc2: 3 << 15, threads: [8, 8, 1] };
        assert_eq!(lds_bytes(&s_endpgm_s_nop, &header), 1536);
    }

    /// A list's word holds its slot and the shift of the slot's raw view; one that names bytes by
    /// their place, and one whose slot shows no raw view, are left as they are.
    #[test]
    fn a_word_holds_the_shift_of_its_slot() {
        use crate::emit::{BYTES_IN_HEAP, PACKED_SHIFT_BITS, SHIFT_STRUCTURE, pack_shift};
        for slot in [0, 606_783, 999_999, (1 << 21) - 1] {
            for shift in [0, 4, 8, 12] {
                let word = pack_shift(slot, |s| if s == slot { shift } else { 99 });
                assert_eq!((word & !PACKED_SHIFT_BITS, word >> 27 & 12), (slot, shift));
            }
            assert_eq!(pack_shift(slot, |_| SHIFT_STRUCTURE), slot);
        }
        assert_eq!(pack_shift(BYTES_IN_HEAP | 42, |_| 12), BYTES_IN_HEAP | 42);
    }

    /// The programs of the shadow atlas, the submerged volume, the decals and the sun shadow's
    /// pyramid reach the lowering, each with a key of its own.
    #[test]
    fn the_image_rules_reach_the_lowering() {
        assert_eq!(SHADOW_ATLAS_LAYOUT.len(), 7);
        assert!(SHADOW_ATLAS_LAYOUT.iter().all(|&h| lowering_of(h).shadow_atlas));
        assert!(lowering_of(SUBMERGED_VOLUME_COLUMNS).submerged_volume_columns);
        assert!(DECAL_FINITE_MATH.iter().all(|&(h, n)| lowering_of(h).decal_finite_math == n));
        assert!(ROUNDED_POINT_SAMPLES.iter().all(|&h| lowering_of(h).rounded_points));
        assert_eq!(lowering_of(0), Lowering::default());
        for h in SHADOW_ATLAS_LAYOUT.iter().chain(ROUNDED_POINT_SAMPLES).chain(IDLE_RAW_LOADS).chain([&SUBMERGED_VOLUME_COLUMNS]) {
            assert_ne!(rules_digest(*h, None, Rules::default(), false, None), rules_digest(0, None, Rules::default(), false, None));
        }
    }

    /// The water resolve's ray ID check: one program, its ten fallback taps in two searches of
    /// five at the same steps, the two views in one table, the "no ray" bit; and a key of its
    /// own.
    #[test]
    fn ray_checked_taps_name_ten_loads_of_one_program() {
        assert_eq!(RAY_CHECKED_TAPS.len(), 1);
        let (h, r) = RAY_CHECKED_TAPS[0];
        assert_eq!(h, 0x9a33_a94e_2820_9a2f);
        assert_eq!(lowering_of(h).ray_checked, Some(r));
        assert_eq!(lowering_of(h ^ 1).ray_checked, None);
        assert_eq!(r.taps.len(), 10);
        for (search, base) in [0x12244, 0x1246c].into_iter().enumerate() {
            for (k, step) in [0, 0x50, 0x8c, 0xd0, 0x128].into_iter().enumerate() {
                assert_eq!(r.taps[search * 5 + k], base + step, "search {search}, tap {k}");
            }
        }
        // Machine offsets of instructions: dword-aligned.
        assert!(r.taps.iter().all(|at| at % 4 == 0));
        assert_eq!((r.radiance.0, r.ray_id.0), (1, 1), "one table");
        assert_eq!((r.radiance.1 % 8, r.ray_id.1 % 8), (0, 0), "whole 8-dword image views");
        assert_eq!(r.no_ray, 1 << 29);
        // The program's key records the rule: without it, the key would be no rule's.
        assert_ne!(
            rules_digest(h, None, Rules::default(), false, None),
            rules_digest(0, None, Rules::default(), false, None)
        );
    }

    #[test]
    fn digest_injective_over_tables() {
        let mut all_hashes: Vec<u64> = WHOLE
            .iter()
            .map(|e| e.0)
            .chain(OWN_BARRIERS.iter().map(|e| e.0))
            .chain(IDLE_LDS_READS.iter().copied())
            .chain(ALIKE.iter().copied())
            .chain(HALF_WAVE_LDS.iter().copied())
            .chain(BATCHED_LANE_READS.iter().copied())
            .chain(COUNTED_VIEWS.iter().copied())
            .chain(CHOSEN_SAMPLERS.iter().copied())
            .chain(ORDERED_VIEWS.iter().copied())
            .chain(EXCHANGED_ADDS.iter().copied())
            .chain(STRIPPED_GONE.iter().copied())
            .chain([0x9991e29feaa26e3e, 0x67353810417f6c19, 0x4e9b58cc637d9272])
            .chain(super::super::sites::table_hashes())
            .collect();
        all_hashes.sort_unstable();
        all_hashes.dedup();

        let site_digest = |h: u64| -> Option<[u8; 32]> {
            let mut f = Feed(blake3::Hasher::new());
            super::super::sites::feed(h, &mut f).then(|| *f.0.finalize().as_bytes())
        };
        let mut rows: Vec<(u64, [u8; 32])> = all_hashes
            .into_iter()
            .map(|h| (h, rules_digest(h, None, Rules::default(), false, None)))
            .collect();
        for i in 0..rows.len() {
            for j in (i + 1)..rows.len() {
                let (h1, d1) = rows[i];
                let (h2, d2) = rows[j];
                let eq_vals = rule_of(h1) == rule_of(h2)
                    && lowering_of(h1) == lowering_of(h2)
                    && idle_lds_reads_of(h1) == idle_lds_reads_of(h2)
                    && idle_raw_loads_of(h1) == idle_raw_loads_of(h2)
                    && stripped_gone_of(h1) == stripped_gone_of(h2)
                    && site_digest(h1) == site_digest(h2);
                assert_eq!(d1 == d2, eq_vals, "digest equality mismatch for {h1:#018x} vs {h2:#018x}");
            }
        }
        rows.clear();
    }

    /// The decoration blur's two programs, and no other, read their table's SRV with bounds.
    #[test]
    fn bounded_scalar_reads_name_the_decoration_blur_only() {
        for h in [0xfd67_a8f1_ed9d_bd52, 0x99c7_7b68_6a2d_332c] {
            let on = Lowering { bounded_scalar_reads: true, ..Lowering::default() };
            assert_eq!(lowering_of(h), on, "{h:016x}");
        }
        assert!(!lowering_of(0xfd67_a8f1_ed9d_bd53).bounded_scalar_reads);
        assert_eq!(BOUNDED_SCALAR_READS.len(), 2);
    }

    /// The cache keeps apart a program that samples a cube array, one that reads its lists through
    /// the root, one that does both and one that does neither, whichever lists name it.
    #[test]
    fn cube_arrays_and_root_lists_are_told_apart_in_a_programs_key() {
        let of = |cube_arrays: bool, root_lists: bool| {
            LOWERING_TEST.set(Some(Lowering { cube_arrays, root_lists, ..Lowering::default() }));
            let digest = rules_digest(1, None, Rules::default(), false, None);
            LOWERING_TEST.set(None);
            digest
        };
        let forms = [of(false, false), of(true, false), of(false, true), of(true, true)];
        for (k, form) in forms.iter().enumerate() {
            assert!(!forms[..k].contains(form), "form {k} has another's key");
        }
        assert!(CUBE_ARRAYS.iter().all(|h| !ROOT_LISTS.contains(h)), "no program is in both today");
    }

    /// The fire's and the particles' programs, no other, have loops of fewer turns, only where asked for, and a key that
    /// says so.
    #[test]
    fn the_rounds_are_the_fires_and_the_particles_where_asked_for() {
        assert_eq!(ROUNDS.iter().filter(|r| r.1 == 64).count(), 7);
        assert_eq!(ROUNDS.len(), 13);
        for &(h, rounds) in ROUNDS {
            assert_eq!((rounds_of(h, true), rounds_of(h, false)), (Some(rounds), None), "{h:016x}");
        }
        assert_eq!(rounds_of(0x2e92_491c_2ae5_472a, true), None);
        let of = |rounds| {
            LOWERING_TEST.set(Some(Lowering { rounds, ..Lowering::default() }));
            let digest = rules_digest(1, None, Rules::default(), false, None);
            LOWERING_TEST.set(None);
            digest
        };
        let keys = [of(None), of(Some(64)), of(Some(256))];
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
    }

    /// The far lamps' six programs, and no other, sample a cube array.
    #[test]
    fn cube_arrays_name_the_far_lamps_only() {
        assert_eq!(CUBE_ARRAYS.len(), 6);
        for &h in CUBE_ARRAYS {
            let on = Lowering { cube_arrays: true, ..Lowering::default() };
            assert_eq!(lowering_of(h), on, "{h:016x}");
        }
        assert!(!lowering_of(0).cube_arrays);
    }
}

#[cfg(test)]
mod tiled_shadow_tests {
    use super::stripped_gone_of;

    /// The nine tiled shadow programs this test names: a stripped form of any of them keeps its
    /// marks. On a 32-lane host three (`d7db57731ada919b`, `b4b0427232707598`,
    /// `abd7a22106898c66`) take lane pairs first (`Rule::LanePairs` in `WHOLE`), so for them a
    /// stripped form, and the whole stall guard in it, runs only if lane pairs refuse the
    /// program.
    const SHADOWS: [u64; 9] = [
        0xd7db57731ada919b,
        0xb4b0427232707598,
        0xabd7a22106898c66,
        0xf133e35efed2a48a,
        0x20b78ee12ecdb57d,
        0xce79e9eba7ae0348,
        0xfa0bd10a35bfef3c,
        0x922e1d0ee1e19a85,
        0xbe6ce5d849d51127,
    ];

    #[test]
    fn every_shadow_program_is_stripped_gone() {
        for h in SHADOWS {
            assert!(stripped_gone_of(h), "{h:#018x}");
        }
    }
}

#[cfg(test)]
mod cables_tests {
    use super::{CABLES, CODE, cables_asked};

    /// The word the title has there: the same instruction, but for the one register.
    const TITLES: [u32; 2] = [0x7C28_0F04; 2];

    fn text(word: u32) -> String {
        // (the decoder reads up to an s_endpgm)
        let code: Vec<u8> = [word, 0xBF81_0000].iter().flat_map(|w| w.to_le_bytes()).collect();
        crate::gfx10::decode(&code).unwrap()[0].text(true)
    }

    #[test]
    fn a_cable_keeps_all_of_its_pixels() {
        let said: Vec<_> = CABLES.iter().zip(TITLES).map(|(rule, title)| (text(title), text(rule.words[0]))).collect();
        for (title, ours) in &said {
            assert!(title.ends_with("v4, v7") && *ours == title.replace("v7", "v4"), "{title}: {ours}");
        }
        // On with an upscaler, which is what there is if nobody says otherwise.
        assert!(cables_asked(None, None) && cables_asked(None, Some("dlss")) && cables_asked(Some("1"), Some("off")));
        assert!(!cables_asked(None, Some(" OFF ")) && !cables_asked(None, Some("0")) && !cables_asked(Some("0"), None));
        for rule in CABLES {
            assert!(rule.every_host && rule.to == rule.from + 4 && rule.to <= rule.len);
            assert!(!CODE.iter().any(|r| (r.len, r.fnv) == (rule.len, rule.fnv)), "another rule's program");
        }
    }
}

#[cfg(test)]
mod reflection_words_tests {
    use super::{CODE, Code, GLASS_STEADY, code_rules_with};

    const GLASS: (usize, u64) = (9728, 0x4a91_3b36_d8c4_f41d); // 34992f2b65a789a5
    const FADE: (usize, u64) = (16512, 0xdba2_8495_e5b3_36c0); // f0c91b4d2578f5bf

    /// The instruction(s) `words` are, as text.
    fn text(words: &[u32], n: usize) -> Vec<String> {
        // (the decoder reads up to an s_endpgm)
        let code: Vec<u8> = words.iter().chain(&[0xBF81_0000]).flat_map(|w| w.to_le_bytes()).collect();
        crate::gfx10::decode(&code).unwrap()[..n].iter().map(|i| i.text(true)).collect()
    }

    #[test]
    fn a_group_with_little_glass_is_read_in_full() {
        let of = |glass| code_rules_with(GLASS.0, GLASS.1, true, glass).collect::<Vec<&Code>>();
        let (on, off) = (of(true), of(false));
        assert_eq!(on.len(), off.len() + GLASS_STEADY.len());
        // No stretch is another rule's.
        for rule in GLASS_STEADY {
            assert_eq!(rule.to - rule.from, 4 * rule.words.len());
            assert!(off.iter().all(|r| r.to <= rule.from || r.from >= rule.to), "{:#x}", rule.from);
        }
        assert_eq!(code_rules_with(GLASS.0, GLASS.1 ^ 1, true, true).count(), 0);
        // A pixel without a ray is held to the colours around it as in the title: nothing of that is replaced.
        assert!(on.iter().all(|r| r.to <= 0x224c || r.from >= 0x232c));
        // Each is half of a test of two words: the count of blocks is in v13.
        assert_eq!(text(&[0xD4C4_0034, GLASS_STEADY[0].words[0]], 1), ["v_cmp_gt_u32 s[52:53], 0, v13"]);
        assert_eq!(text(&[GLASS_STEADY[1].words[0], 0x0002_1A83], 1), ["v_cmp_lt_i32 s[8:9], 3, v13"]);
    }

    #[test]
    fn the_fade_of_half_rough_floors_reads_the_whole_frame_number() {
        let rules: Vec<&Code> = CODE.iter().filter(|r| (r.len, r.fnv) == FADE).collect();
        assert_eq!(
            rules.iter().map(|r| r.from).collect::<Vec<_>>(),
            [0x32ac, 0x3368, 0x3428, 0x3690, 0x374c, 0x37fc, 0x39c8, 0x3a84, 0x3b34]
        );
        for r in rules {
            assert!(r.every_host && r.to == r.from + 4, "{:#x}", r.from);
            let said = &text(r.words, 1)[0];
            assert!(said.starts_with("s_mov_b32 s") && said.ends_with(", s48"), "{:#x}: {said}", r.from);
        }
    }

    /// The noise the fade is compared with, at a pixel in a frame.
    fn noise(x: f32, y: f32, frame: u32) -> f32 {
        let shift = 5.588_238 * ((frame + 4) & 0xff) as f32;
        (52.982_918 * (0.067_110_56 * (x + shift) + 0.005_837_15 * (y + shift)).fract()).fract()
    }

    /// How far, on average over a block of pixels and three fades, the share of frames that pass a fade is from the fade,
    /// where one frame in `stride` is seen: as each place of an upscaler's jitter that long sees them.
    fn off_by(stride: u32, read: fn(u32) -> u32) -> f32 {
        const FRAMES: u32 = 16;
        let (mut sum, mut n) = (0.0, 0.0);
        for (x, y) in (0..48).flat_map(|y| (0..48).map(move |x| (x as f32 + 0.5, y as f32 + 0.5))) {
            for fade in [0.25, 0.5, 0.75] {
                let passes = (0..FRAMES).filter(|k| fade > noise(x, y, read(k * stride))).count();
                sum += (passes as f32 / FRAMES as f32 - fade).abs();
                n += 1.0;
            }
        }
        sum / n
    }

    /// The title reads the frame's number modulo 8. The upscalers' jitter comes round after 8 frames times the square of
    /// the ratio, which is a multiple of 8 at every ratio but Quality's: each place of it then meets one noise for good,
    /// and the fade stands on the floor as grain.
    #[test]
    fn a_frame_number_modulo_eight_never_averages_out_under_an_upscaler() {
        // DLAA, Balanced, Performance, Ultra Performance (`leonida-gpu` `dlss::phase_count`).
        for phases in [8, 24, 32, 72] {
            let (was, is) = (off_by(phases, |n| n & 7), off_by(phases, |n| n));
            assert!(was > 0.4 && is < 0.05, "{phases}: {was} before, {is} now");
        }
        // Quality: as good as before.
        let (was, is) = (off_by(18, |n| n & 7), off_by(18, |n| n));
        assert!(is < was + 0.01, "{was} before, {is} now");
    }

    /// The replacement of the same program reads it the same way.
    #[test]
    fn the_replacement_reads_the_whole_frame_number_too() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace/f0c91b4d2578f5bf.compute.hlsl");
        let source = std::fs::read_to_string(file).unwrap();
        assert_eq!(source.matches("eval_ign(pCenter, (float)((frameIdx5504 + 4u) & 255u))").count(), 1);
        assert!(!source.contains("frameIdx5504 & 7u"));
    }
}

#[cfg(test)]
mod sun_tile_pack_tests {
    use super::{CODE, Code, SUN_TILE_PACK, apply_rules, code_rules_with, sun_tile_pack_asked};

    const LEN: usize = 7424;
    const FNV: u64 = 0x7c6d_ae8c_1b0c_607b;

    #[test]
    fn the_switch_is_on_unless_zero() {
        assert!(sun_tile_pack_asked(None));
        assert!(sun_tile_pack_asked(Some("1")));
        assert!(sun_tile_pack_asked(Some("")));
        assert!(!sun_tile_pack_asked(Some("0")));
        assert!(!sun_tile_pack_asked(Some(" 0 ")));
    }

    /// Both words, on every host, for the one program only, and only with the switch on.
    #[test]
    fn the_two_words_apply_to_the_packer_alone() {
        let on: Vec<&Code> = code_rules_with(LEN, FNV, true, true).collect();
        assert_eq!(on.len(), 2);
        assert!(on.iter().all(|r| r.every_host));
        assert_eq!(code_rules_with(LEN, FNV, false, true).count(), 0);
        assert_eq!(code_rules_with(LEN, FNV ^ 1, true, true).count(), 0);
        assert_eq!(code_rules_with(LEN + 4, FNV, true, true).count(), 0);
        // No rule of the main table touches the packer, so the two cannot overlap another stretch.
        assert!(!CODE.iter().any(|r| r.len == LEN && r.fnv == FNV));
        let mut code = vec![0u8; LEN];
        apply_rules(&mut code, on);
        let word = |at: usize| u32::from_le_bytes(code[at..at + 4].try_into().unwrap());
        assert_eq!(word(0x1330), 0x8709_8F14);
        assert_eq!(word(0x1354), 0x98AE_0809);
        assert_eq!(word(0x1334), 0);
        assert_eq!(word(0x1350), 0);
        assert_eq!(SUN_TILE_PACK.iter().map(|r| r.to - r.from).sum::<usize>(), 8);
    }

    /// CS_Slod_BatchCull and its siblings: the halves of a group meet before its first lane takes
    /// the group off the batch's count, and again before that count is read, on hosts of 32-lane
    /// waves only.
    #[test]
    fn slod_batches_wait_for_both_halves_of_a_group() {
        const BARRIER: u32 = 0xbf8a_0000;
        // The length and the key of the code, the patch before the branch, the wait after the count.
        const PROGRAMS: [(usize, u64, usize, usize); 6] = [
            (21376, 0x0d55_91d8_3a5a_8bcb, 0x4ee8, 0x4f30),
            (11136, 0x0454_e1ad_b35e_9aac, 0x26c8, 0x2710),
            (8832, 0x3038_4946_b5c4_c819, 0x1e74, 0x1eb0),
            (8832, 0x9b23_a084_7bc3_2624, 0x1e74, 0x1eb0),
            (19584, 0x3f88_2082_9385_7e16, 0x4808, 0x4850),
            (19584, 0xf37f_3f88_02d6_64ce, 0x4800, 0x4848),
        ];
        for (len, fnv, before, after) in PROGRAMS {
            let rules: Vec<&Code> = CODE.iter().filter(|r| r.len == len && r.fnv == fnv).collect();
            let [count, read] = rules[..] else {
                panic!("{fnv:#018x}: {} rules", rules.len());
            };
            assert_eq!((count.from, read.from, read.to), (before, after, after + 4), "{fnv:#018x}");
            // The code moves by the room of a dropped wait: it fills its stretch exactly.
            assert_eq!(count.to, before + 4 * count.words.len(), "{fnv:#018x}");
            assert!(count.to <= read.from && read.to <= len, "{fnv:#018x}");
            // Every lane waits: the barrier stands before exec is cut down to the first lane.
            assert_eq!(count.words[0], BARRIER, "{fnv:#018x}");
            assert_eq!(count.words[1] & 0xff80_ff00, 0xbe80_2400, "{fnv:#018x}: s_and_saveexec_b64");
            assert_eq!(read.words, [BARRIER], "{fnv:#018x}");
            // The other lanes' branch still passes the count, and not the second wait.
            assert_eq!(count.words[2] >> 16, 0xbf88, "{fnv:#018x}: s_cbranch_execz");
            let target = before + 12 + 4 * (count.words[2] & 0xffff) as usize;
            assert!((count.to..=read.from).contains(&target), "{fnv:#018x}: to {target:#x}");
            // A host with the console's waves keeps the title's code.
            assert!(!count.every_host && !read.every_host, "{fnv:#018x}");
        }
    }
}

#[cfg(test)]
mod moved_tests {
    use super::*;

    #[test]
    fn a_moved_stretch_fits_its_place_and_says_few_words() {
        for m in MOVED {
            assert!(!CODE.iter().any(|c| (c.len, c.fnv) == (m.len, m.fnv)), "one table for a program: {:#x}", m.fnv);
            let count = |own: bool| m.parts.iter().map(|p| match *p { Own(a, b) if own => { assert!(a < b && 4 * b <= m.len); b - a } New(w) if !own => w.len(), _ => 0 }).sum::<usize>();
            let (own, new) = (count(true), count(false));
            assert!(m.to <= m.len && 4 * (own + new) <= m.to - m.from && own > new && new < 32, "{:#x}: {own} {new}", m.fnv);
        }
    }

    #[test]
    fn its_words_are_the_programs_where_they_now_stand() {
        let code: Vec<u8> = (0..8u32).flat_map(u32::to_le_bytes).collect();
        let m = Moved { len: 32, fnv: 0, from: 4, to: 28, parts: &[Own(5, 7), New(&[99]), Own(1, 2)] };
        let (mut out, words) = (code.clone(), m.words(&code));
        put(&mut out, m.from, m.to, &words);
        let words: Vec<u32> = out.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
        assert_eq!(words, [0, 5, 6, 99, 1, S_NOP, S_NOP, 7]);
    }
}
