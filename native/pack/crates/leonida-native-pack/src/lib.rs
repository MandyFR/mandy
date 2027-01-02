//! Makes `render.pack` from the player's own game files: every program of the game as a PC program (pack/README.md).
//!
//! The game's programs go through an earlier port's converter (`leonida-native-shader`); for those it has a better one for, our own is taken ([`ours`]). A
//! program that cannot be made is told with its reason and left out, and the others go on.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use leonida_native_shader::emit::handed::{self, Value};
use leonida_native_shader::emit::{self, HostShader, packed};
use leonida_native_shader::{Container, FourCC, HwStage, NativeProgram, RootType};

pub mod again;
pub mod bindings;
pub mod count;
mod ours;

use again::guarded;

const TAG: &[u8; 8] = b"LNPACK02";
const HEAD: u64 = 16;
const ENTRY: u64 = 56;
/// The renderer's slot of nothing behind the game's own views (`render/views.rs`, `NULL`); the arena's view is the next one.
const NULL_VIEW: u32 = 606_782;
/// The last slot of its heap.
const LAST_VIEW: u32 = 999_999;
/// Some of the game's programs nest deep.
const STACK: usize = 64 << 20;
/// Programs the list at the front of the pack has room for. (The game has some 28,000.)
const ROOM: u64 = 1 << 16;

/// The kind of card the programs are for: a pack for one kind is not right for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub nvidia: bool,
    pub amd: bool,
    /// AMD's cards of the RX 6000 kind ([`is_rdna2`]), whose driver wants other care than the later ones' (`emit::set_radeon`).
    pub rdna2: bool,
    /// Those of the RX 7000 kind, with AMD's own driver.
    pub rdna3: bool,
    /// One of Intel's with Intel's own driver (`emit::set_intel`): not under Wine.
    pub intel: bool,
    /// The most lanes of a wave.
    pub lanes: u32,
    /// It traces rays out of ordinary programs (DXR 1.1). Else no program for it does: every ray hits nothing.
    pub rays: bool,
    /// It has barycentrics (`emit::set_host_barycentrics`): Intel's Arc A series has none.
    pub barycentrics: bool,
}

/// The end of the word for a card without rays.
const NO_RAYS: &str = "-without-rays";
/// And before that for one without barycentrics.
const NO_BARYCENTRICS: &str = "-without-barycentrics";
/// What stands behind the lanes of AMD's, by [`Card::rdna2`]. (Programs made before there were two kinds had nothing there: they are made again.)
const RDNA2: &str = "-rdna2";
/// (RX 7000 cards were `-later` until there was care for them alone, and are made again; the others of that kind keep what they have.)
const RDNA3: &str = "-rdna3";
const LATER: &str = "-later";

/// Whether AMD's card with this number is of the RX 6000 kind, those inside a processor among them. (0x73f0 lies between them and is a later one.) So is
/// an ASRock BC-250, 0x13fe and 0x143f: it is older, and nearer to them than to the later ones.
pub fn is_rdna2(device: u32) -> bool {
    device != 0x73f0 && matches!(device, 0x73a0..=0x73ff | 0x7420..=0x743f | 0x163f | 0x1435 | 0x1681 | 0x164e | 0x13c0 | 0x1506 | 0x13fe | 0x143f)
}

impl Card {
    /// Whether the card refuses a program for what it asks of it (`emit::asks_for_barycentrics`).
    fn refuses(self, code: &[u8]) -> bool {
        !self.barycentrics && emit::asks_for_barycentrics(code)
    }
}

impl std::fmt::Display for Card {
    /// One word, for the name of a file: `nvidia-32`, `amd-64-rdna2`, `intel-32`. (Intel's were `other` until there was care for them, and are made
    /// again.)
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let maker = if self.nvidia { "nvidia" } else if self.amd { "amd" } else if self.intel { "intel" } else { "other" };
        let kind = if !self.amd { "" } else if self.rdna2 { RDNA2 } else if self.rdna3 { RDNA3 } else { LATER };
        write!(f, "{maker}-{}{kind}{}{}", self.lanes, if self.barycentrics { "" } else { NO_BARYCENTRICS }, if self.rays { "" } else { NO_RAYS })
    }
}

impl std::str::FromStr for Card {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        let (word, rays) = word.strip_suffix(NO_RAYS).map_or((word, true), |word| (word, false));
        let (word, barycentrics) = word.strip_suffix(NO_BARYCENTRICS).map_or((word, true), |word| (word, false));
        let (word, rdna2) = word.strip_suffix(RDNA2).map_or((word, false), |word| (word, true));
        let (word, rdna3) = word.strip_suffix(RDNA3).map_or((word, false), |word| (word, true));
        let (word, later) = word.strip_suffix(LATER).map_or((word, false), |word| (word, true));
        let (maker, lanes) = word.split_once('-').ok_or(())?;
        if usize::from(maker == "amd") != [rdna2, rdna3, later].into_iter().filter(|kind| *kind).count() {
            return Err(());
        }
        let lanes = lanes.parse().map_err(|_| ())?;
        let card = Self { nvidia: maker == "nvidia", amd: maker == "amd", rdna2, rdna3, intel: maker == "intel", lanes, rays, barycentrics };
        matches!(maker, "nvidia" | "amd" | "intel" | "other").then_some(card).ok_or(())
    }
}

/// The renderer's number of a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Stage {
    Quad = 0,
    Vertex = 1,
    Pixel = 2,
    Compute = 3,
    Mesh = 4,
}

/// A program for the pack.
pub struct Made {
    pub hash: u64,
    pub stage: Stage,
    pub bindings: Vec<u8>,
    pub code: Vec<u8>,
    /// It is one we wrote.
    pub ours: bool,
    /// Its form: [`USUAL`], [`JOINED`], [`PLAIN`], [`PACKED`], [`WOVEN`] or [`BY_DEPTH`].
    pub form: u8,
}

pub const USUAL: u8 = 0;
/// Half of a pair that hands on only what is read: a pixel program under its hash, or a mesh program under a key ([`numbered`]). What it binds
/// stands with the usual form.
pub const JOINED: u8 = 2;
/// A program of [`REFUSED`] without the pack's own clean-up (`emit::without_lean`), for a driver that refuses its usual form. Its code alone: what
/// it binds stands with that.
pub const PLAIN: u8 = 3;

/// A mesh or a pixel program that hands on, or takes, the console's 16-bit values two to a dword (`emit::packed`), in a file of its own
/// ([`make_packed`]). With what it binds, so that the renderer sees that it is the same as the usual form's.
pub const PACKED: u8 = 4;

/// A mesh program whose threads each take several of the console's lanes ([`LANES`]), in a file of its own ([`make_woven`]). With what it binds, as a
/// packed one.
pub const WOVEN: u8 = 5;

/// A pixel program that leaves pixels out by their depth and not by `discard` (`emit::with_kills_by_depth`), for RX 7000 cards: one of [`STOPPED`]. Its
/// code alone, as a plain one; the renderer takes it for pipelines whose test of the depth allows it (`render/by_depth.rs`).
pub const BY_DEPTH: u8 = 6;

/// The pixel programs RX 7000 cards were seen to stop in for good, in players' reports. Seven leave pixels out for the change between two levels of
/// detail. (Origin: native/NOTICE.md.) The other two, 74d01663 and edd1598d, an RX 7900 XT was lost in with those seven in place.
#[rustfmt::skip]
const STOPPED: [u64; 9] = [
    0x271a_87c5_4ac6_48a5, 0x6590_393e_d93f_f071, 0x74d0_1663_4e50_b80e, 0xa565_0efa_ef27_41c6, 0xb564_0b10_7548_3a54,
    0xd42a_2d8a_9d2c_954a, 0xedd1_598d_58e3_3e4f, 0xee78_da68_6236_4ddd, 0xf581_07b1_01e6_80fb,
];

/// The mesh programs that gain by it on NVIDIA's cards, and how many lanes a thread takes (`emit::with_mesh_lanes`). Such a card runs a group 32
/// lanes at a time. In the usual form 32 threads go round the program four times, and each round waits for its own reads; with four lanes in a
/// thread the reads of all go out together, and what the lanes compute alike is computed once. A program with much behind branches, or that needs more
/// registers then than there are, loses by it: so only those are here that were quicker with all the made-up inputs they were timed with
/// (`render/mesh_forms.rs` of `leonida-native-pc`; docs/PC_RENDER.md, "Several lanes in a thread"). Four are here for what was
/// gained in the game with them: `89a6`, `a6a6`, `adc5` and `df4b` draw much of a street, and the pass they stand in took 2.9 ms in place of 3.1 on that card
/// (four lanes: 3.1).
const LANES: [(u64, u32); 29] = [
    (0x351e_6df7_2de6_b425, 2), (0x3839_9c46_0697_b9ae, 2), (0x3c06_7b19_9b10_fea2, 2), (0x4f23_fd8d_9948_2703, 2),
    (0x53a2_a19c_f91c_6088, 2), (0x5b8b_7845_4467_9a76, 4), (0x5cbc_ffe7_dfa1_8da4, 2), (0x6937_838f_6f0a_9992, 2),
    (0x8321_0228_2628_1144, 2), (0x84f2_6a52_a0d1_6172, 4), (0x8827_97cb_b499_9358, 2), (0x89a6_2261_7919_c92a, 2),
    (0x9417_2d16_747e_d84e, 2), (0x9735_6b4f_cf9f_bb3f, 2), (0x9c7a_8b08_e9fa_748a, 2), (0xa4fc_ba22_59cd_aae0, 2),
    (0xa6a6_702e_5c2a_8ba9, 2), (0xadb3_ace5_98f9_5ee2, 4), (0xadc5_c689_b055_2cc2, 2), (0xb7a8_1f5b_96f4_ca93, 2),
    (0xbb25_605b_faf6_2070, 2), (0xc9de_e8dc_4ad0_7dd4, 2), (0xd27a_28b2_a81e_6227, 2), (0xd463_2447_5c33_409b, 2),
    (0xda22_b2ad_fd4f_76d3, 2), (0xdf4b_2c77_98c1_4c90, 2), (0xea2e_adde_5509_0b27, 2), (0xecfe_2f83_17bd_a619, 2),
    (0xf841_ad74_ec6e_7367, 2),
];

/// How many lanes a thread of mesh program `hash` takes in the forms that are not the usual one.
fn lanes(hash: u64) -> u32 {
    static TRIED: std::sync::OnceLock<Vec<(u64, u32)>> = std::sync::OnceLock::new();
    let tried = TRIED.get_or_init(|| tried_lanes(&std::env::var("LEONIDA_NATIVE_PACK_LANES").unwrap_or_default()));
    tried.iter().chain(&LANES).find(|of| of.0 == hash).map_or(1, |of| of.1)
}

/// `LEONIDA_NATIVE_PACK_LANES=<hash>:<lanes>,...`, to measure with: mesh programs that take so many lanes in a thread (1, 2 or 4) whatever [`LANES`] says.
fn tried_lanes(said: &str) -> Vec<(u64, u32)> {
    let one = |word: &str| {
        let (hash, lanes) = word.trim().split_once(':')?;
        Some((u64::from_str_radix(hash, 16).ok()?, lanes.parse().ok().filter(|n| matches!(n, 1 | 2 | 4))?))
    };
    said.split(',').filter_map(one).collect()
}

/// `LEONIDA_NATIVE_SHADER_LANES=1`: whether the packed forms are made with several lanes in a thread too. (`leonida-native` says so, either way, to the
/// one it starts: what a player leaves unsaid it alone knows.)
fn lanes_are_wanted() -> bool {
    std::env::var("LEONIDA_NATIVE_SHADER_LANES").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// The 32 forms of the pass that gathers the light of lamps. Some older drivers of NVIDIA's refuse all of them on RTX 30 and 40 cards, at every start
/// (0x8007000E after a fifth of a second; Windows' word for it is memory, of which there is enough). The same drivers take them from an earlier port's classic
/// way, whose converter does not run that clean-up. So a pack has them in a plain form too, without it ([`refused_on`]). No Radeon and no Arc was seen to refuse one.
const REFUSED: [u64; 32] = [
    0x0679_6b9a_23b4_a7b1, 0x0d6e_8ac9_3cce_a91b, 0x13f1_8b27_1bfd_aca6, 0x1ac5_f634_86c4_698b,
    0x20ab_5ea4_4cad_8dca, 0x2d1a_812e_23c2_b70f, 0x2dc1_a067_9103_6e46, 0x4a88_a973_2b2f_30c4,
    0x4c97_c2ac_777e_bc3c, 0x4c9c_d93d_98b9_347f, 0x4fed_4bf6_248d_bea2, 0x5429_17a7_b1af_4dcd,
    0x5b91_9f37_8a79_b1a1, 0x5e19_7ce9_5da2_d6ad, 0x6697_dff1_5287_e544, 0x7398_df71_d31f_c190,
    0x782e_8e19_cfa2_1ce1, 0x7a07_1f90_6f98_311b, 0x8d08_99ce_5fcf_72a7, 0x9523_3550_c259_a69e,
    0x962a_7cfc_5520_cf4f, 0x9c15_f00b_c280_65f6, 0xa998_3f75_e1e9_74a1, 0xab8b_d5a9_904b_af76,
    0xb461_7349_31c9_23ed, 0xb90a_d53e_a8b0_86b0, 0xc5c4_a7e3_1b5a_a399, 0xd193_4235_b4c1_a802,
    0xdafa_edf3_b3cf_3c09, 0xe510_f34f_4e2a_badb, 0xe71c_92f2_a86c_8760, 0xfb25_1bdc_3c45_0bd3,
];

/// The programs that `card`'s pack has in a plain form too: [`REFUSED`] wherever programs are cleaned up, whole or in part (`emit::set_lean`, `emit::set_lean_parts`).
/// Elsewhere the usual form is that one, byte for byte.
fn refused_on(card: Card) -> &'static [u64] {
    if card.nvidia || card.amd || emit::parts_asked_for() { &REFUSED } else { &[] }
}

/// One that could not be made. `stage` is not known of what is no program at all.
#[derive(Clone, Debug)]
pub struct Missing {
    pub hash: u64,
    pub stage: Option<Stage>,
    pub why: String,
}

#[derive(Default, Debug)]
pub struct Went {
    /// How many of each stage, by its number, and how many of all are ours.
    pub made: [usize; 5],
    pub ours: usize,
    /// Joined forms, of mesh and of pixel programs.
    pub joined: usize,
    /// Plain forms.
    pub plain: usize,
    /// Packed forms.
    pub packed: usize,
    /// Forms with several lanes in a thread.
    pub woven: usize,
    /// Forms that leave pixels out by their depth.
    pub by_depth: usize,
    /// Of all, those a start before this one had made.
    pub kept: usize,
    /// Of all, those the pack of the version before had, which come out the same.
    pub taken: usize,
    pub missing: Vec<Missing>,
}

/// Every different container in the files of the game in folder `game`, with its [`hash`], in one order whichever thread was first.
pub fn of_game(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, |_| true)
}

/// Those of [`of_game`] whose programs have a form with several lanes in a thread.
pub fn of_game_woven(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, |hash| lanes(hash) > 1)
}

/// Those of [`of_game`] whose programs have a raw form ([`has_raw`]).
pub fn of_game_raw(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, has_raw)
}

fn of_game_where(game: &Path, threads: usize, wanted: impl Fn(u64) -> bool + Sync) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    let all = Mutex::new(Vec::new());
    leonida_native_archive::each(&leonida_native_archive::files(game)?, threads, |s| {
        if !wanted(s.hash) {
            return;
        }
        let one = (s.hash, s.container.to_vec());
        all.lock().unwrap_or_else(|e| e.into_inner()).push(one);
    })?;
    let mut all = all.into_inner().unwrap_or_else(|e| e.into_inner());
    all.sort_unstable_by_key(|c| c.0);
    Ok(all)
}

/// What a program is called: as the renderer does (`render/created.rs`).
pub fn hash(container: &[u8]) -> u64 {
    u64::from_be_bytes(*blake3::hash(container).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// Says for which card programs are made from now on, in the whole process, and how the renderer lays out its heap.
pub fn set_card(card: Card) {
    emit::set_view_heap_limit(LAST_VIEW);
    emit::set_view_title_limit(NULL_VIEW);
    emit::set_no_root_lists();
    emit::set_no_rr();
    emit::set_host_nvidia(card.nvidia);
    emit::set_host_amd(card.amd);
    let radeon = if card.rdna2 { emit::Radeon::Rdna2 } else if card.rdna3 { emit::Radeon::Rdna3 } else { emit::Radeon::Later };
    emit::set_radeon(card.amd.then_some(radeon));
    emit::set_intel(card.intel);
    // (Intel's Arc A series has none, and refused two programs in five for asking.)
    emit::set_host_sparing_barycentrics(!card.nvidia && !card.amd || !card.barycentrics);
    emit::set_host_barycentrics(card.barycentrics);
    emit::set_host_max_wave(card.lanes);
    // (Compared with a ready pack's on this kind of card alone.)
    emit::set_lean(card.nvidia);
    // (AMD's have the parts of it that hold for a wave of any width and leave alone what `set_radeon` asks for; every other card where they are asked for.)
    emit::set_lean_parts(if card.nvidia { 0 } else if card.amd { emit::lean_part::USUAL } else { emit::lean_part::ASKED });
    emit::set_less_scratch(card.amd);
    // (Without them such a card refuses a program that has one, whatever else that does.)
    emit::set_host_ray_queries(card.rays);
}

fn native(container: &[u8]) -> Result<NativeProgram, String> {
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let part = c.part(FourCC::DXIL).ok_or("no program in it")?;
    let all = leonida_native_shader::native_programs(part.data).map_err(|e| e.to_string())?;
    all.into_iter().find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms)).ok_or_else(|| "no program of a stage the renderer has".to_owned())
}

/// Runs `f` with what a program names at fixed places of its tables in the root signature, or with all of it behind the tables' lists: the
/// renderer serves both. In either, lanes that take turns in a loop ask their own half of the console's wave alone (`emit::with_own_turns`).
fn bound<R>(rooted: bool, f: impl FnOnce() -> R) -> R {
    emit::with_own_turns(|| emit::with_rooted(rooted, || emit::with_tables(rooted, f)))
}

/// Programs whose reads of group memory stay inside it in the lanes without work too (`emit::with_idle_lds_reads`), beside those the converter
/// has such a rule for itself. All in which such a lane's address is what its register last held (a float's bits, or a row of the picture): what a
/// card does at such a read is its own affair. Among them is the shadow mask builder with the hair looked up in the picture, for whole tiles
/// (0x2889) and for those with hair alone (0x888a). The engine takes these two in place of the usual ones, which have the rule, with some of the
/// shadow settings raised; a card stopped for good in the second.
const IDLE_READS: [u64; 26] = [
    0x070a_5e1b_3f1b_d670, 0x0ffd_3b91_1e35_e7d0, 0x105a_79da_d3c5_dfbf, 0x1127_6d0c_8bbe_180a, 0x1e39_de85_388c_6540, 0x24a8_3bd1_f400_880f,
    0x2889_c213_28c6_9e58, 0x2da4_beb3_8650_9b77, 0x38a6_5783_327c_30b6, 0x3931_481a_3e2f_f49f, 0x3b4f_6eb5_edb7_9848, 0x3c9d_23fa_83d6_3d43,
    0x3eed_5349_5087_63fb, 0x4031_c6c0_5fa7_ec48, 0x407d_9e8a_4dae_72e5, 0x5787_51e8_c166_1b17, 0x5c62_24a6_bc3a_4066, 0x6b1e_c09d_ad51_d662,
    0x7031_554d_409c_394f, 0x888a_f37a_584a_cf98, 0x926c_46ba_b3b8_6bd6, 0x95ef_e597_345a_9e17, 0x98fe_f92f_7a6d_825e, 0x9b0e_0aa2_2013_6c9b,
    0xb208_a056_b297_b48d, 0xc41e_e784_53b1_eed8,
];

/// The program with a group's wait in a loop its lanes leave one after the other (`emit::with_own_turns`): the projected decals' tiles.
#[cfg(test)]
const TURNS: u64 = 0x1f1f_bd86_759b_3da2;

/// Programs that count in a table's buffer of 32-bit integers which they also read by its format (`emit::with_typed_counts`): the renderer's view
/// of such a buffer is a typed one, and what a card does at a raw count through that is its own affair. Among them are all the shadow mask
/// builders, which count the rays they ask for: most once for a tile; those of [`IDLE_READS`] that look the hair up in the picture once for every
/// light, and a card stopped for good in one of them with that rule too.
const COUNTS: [u64; 29] = [
    0x002e_93a6_cc2a_a355, 0x07c9_3bfb_77fe_cebb, 0x0a5e_cfee_6b79_e13b, 0x0e64_f14f_ae06_0d04, 0x12b0_005a_30bc_18a9, 0x208e_39fa_fbdf_639d,
    0x2889_c213_28c6_9e58, 0x29cb_081b_31c4_db70, 0x321c_c098_721d_9ca3, 0x3a3c_2b3f_2364_d207, 0x4760_8b6c_1315_2cd1, 0x4e81_6e1e_f600_ddcf,
    0x559d_9f01_84e1_5fe3, 0x5a51_983c_7d66_607b, 0x5cf0_0dc3_9042_edaf, 0x5ff1_c28e_b259_04c0, 0x68c2_568a_d0d4_f2eb, 0x715d_a27a_0501_263f,
    0x888a_f37a_584a_cf98, 0x96cc_b14e_f981_fd85, 0x9db6_8c45_6da0_163f, 0xb53d_d5ba_ea7a_c7da, 0xba8d_7e91_86d1_3c60, 0xbc76_c37f_9fa3_672b,
    0xd1cd_aec0_1e13_4e40, 0xdbdb_f362_9872_7135, 0xe4a6_014f_583d_79c2, 0xe6ac_855a_4cdd_b16d, 0xeb9a_057a_81d1_8c42,
];

/// Programs in which the two halves of a console wave go by one answer where they load for themselves what a branch asks and wait for each other
/// behind it (`emit::with_agreed_branches`): the shadow mask builders, which go through the list of lights. The title's processor writes one of two
/// such lists while the card may still read the other, and a half that found another number there than its other half left that waiting for good.
const AGREED: [u64; 5] =
    [0x0a5e_cfee_6b79_e13b, 0x12b0_005a_30bc_18a9, 0x2889_c213_28c6_9e58, 0x888a_f37a_584a_cf98, 0xbc76_c37f_9fa3_672b];

/// The program that puts freed places of the visibility heap together, both builds of it. It goes as many rounds as the number of its lists has
/// bits, with a wait of the whole group in each, and takes that number from the frame's constants without a look: of 0 the lowest set bit is -1,
/// and it goes 4,294,967,295 rounds. No card gets through with that. (`emit::with_first_bits_of_nothing`: none then, and there is nothing to do.)
const ROUNDS: [u64; 2] = [0x8bb2_72e7_63f7_6148, 0x91ca_f91c_fd11_d512];

/// The programs of the water with a wait for stores alone that the translation left out before number 4 of the pack (`emit/lower/store_waits.rs`
/// finds them by their code; this is what it found in the title's).
const WAITS: [u64; 5] =
    [0x66da_3d56_8c61_9708, 0x6d3b_a582_b26a_ca9e, 0x9809_b8d9_65b0_4935, 0xa2f1_004f_8d6d_7aad, 0xbdf4_38d5_731d_36cc];

/// The programs that scatter the light under skin, which find their tile by the picture's size now (the converter's own rules: `by_hash/code.rs`, "The
/// light scattered under skin").
const SKIN: [u64; 5] = [0x0606_143b_82b9_8517, 0x3fda_1840_1a28_1695, 0x7146_7c35_bb72_1a24, 0xe070_816c_3b88_9df0, 0xeb05_09de_8210_a2ee];

/// The first look back of the reflections in glass, where a group with little glass is read whole (the converter's own rules: `by_hash/code.rs`).
const PANES: u64 = 0x3499_2f2b_65a7_89a5;

/// The programs that run as whole console waves since number 5 of the pack, as the usual engine has had them (the converter's own rules:
/// `by_hash/whole.rs`).
const WHOLE_WAVES: [u64; 20] = [
    0xf133_e35e_fed2_a48a,
    0x20b7_8ee1_2ecd_b57d,
    0xce79_e9eb_a7ae_0348,
    0xfa0b_d10a_35bf_ef3c,
    0x0e90_505e_ff27_4aa4,
    0x41aa_4d3d_5109_4531,
    0x0c02_8454_b585_43f0,
    0x2809_db6c_31de_483d,
    0x369c_be90_6ea7_2764,
    0x5567_9a05_4764_9d0b,
    0x5dc3_b259_8662_2949,
    0x89d0_8e56_1897_d4e5,
    0x9d1d_228b_02e5_6a96,
    0xa64f_464c_720e_baed,
    0xa929_1095_52ce_1e84,
    0xbad0_1f53_f532_48e5,
    0xe75a_b410_050a_e3e0,
    0xfd46_5200_3220_8bed,
    0xc9da_71da_40af_2e28,
    0xdf3c_f10a_274e_26ca,
];

/// The programs that keep the shape of what they show on a picture wider than 16:9 (the pictures of a lens, the blur around it and the "PAUSE" of the
/// phone's camera), and the last, which leaves the interface's alpha alone in the opening credits (the converter's own rules: `by_hash/moved.rs`, and `by_hash/code.rs` for the last).
const WIDE: [u64; 14] = [
    0x4feb_144b_5ca8_0b1f, 0xc5ed_13ea_331f_b787, 0x768b_3b09_838c_cf17, 0xd775_4b8e_1866_57c7, 0x9932_994f_a054_f8b4, 0x67f5_88b1_9deb_97a1,
    0xd70e_c263_638e_7cc4, 0x640b_1ce3_f47f_acfe, 0x4875_3c13_d394_68a0, 0x0fe2_a2b5_0c7f_cd19, 0xa8c1_5d25_bd53_72b5, 0x467e_87cc_8691_a377,
    0x46cb_8297_277a_177f, 0x4763_1473_3171_7b20,
];

/// Ours of the lamps' shadows and the indirect light that were put right with number 6 of the pack, as the usual engine has had them:
/// * the traces at a quarter and at an eighth of the rays, whose tiles take their figures from all their lanes (the renderer has these two of its own
///   as well, `render/renewed.rs`; a pack's run where the player wants those);
/// * the trace for every other pixel, whose group waits for what its lanes write for each other;
/// * the shadows of the distant lights, of which each lane lists all that meet the group's pixels itself;
/// * the one that gathers the indirect light over the frames, which it does at the lowest setting too.
const LIGHTS: [u64; 5] = [
    0x0e64_f14f_ae06_0d04, 0x96cc_b14e_f981_fd85, 0x559d_9f01_84e1_5fe3, 0xb0f7_1128_0e29_8008, 0x34fb_51b8_a031_2e82,
];

/// The programs with a place in the heap that they keep within 16 bits themselves and all lanes have together: painted weapons among them. On AMD's cards
/// alone they cut it to those again behind the first lane's read, since number 6 (`views_of_the_first_lane` of the converter; these are all that a count
/// over the packs of the three kinds of such cards found). On all others they are made anew and come out as they were.
const SHORT_PLACES: [u64; 3] = [0x0125_0e3b_d6a6_fb99, 0x0c99_5954_a349_7528, 0x1ab9_a55b_284f_f72c];

/// The overhead cables in the sun's shadow maps: thicker than the title has them ("the overhead cables' sun shadows" in the converter's `by_hash/code.rs`).
const CABLE_SHADOWS: [u64; 3] = [0x7eef_b872_d56b_b1d8, 0x86d0_6db8_8ef2_7ba7, 0x926e_9592_2941_5c17];

/// The programs behind the traced reflections that take no colour of a ray that was not traced since number 6 (`by_hash::UNTRACED_RAYS`). Their numbers
/// stand here once more so that a test sees when one is added there, or goes, behind a number that is out already.
const UNTRACED_RAYS: [u64; 11] = [
    0x5bd8_c98d_531f_1ffb, 0xc2e7_9432_ea3a_a5fe, 0xb1ef_93ea_4cf2_4e66, 0xc6e2_5bcb_f786_246b, 0xefa0_8e9c_39dd_660b, 0xa1e3_9804_6e06_4c21,
    0x70b2_05a9_bd63_b9f0, 0xcdaa_46da_629c_a631, 0x441c_0b39_40dd_fa2d, 0x1069_ceb5_74bc_92ca, 0x3499_2f2b_65a7_89a5,
];

/// The programs that gather the traced reflections over the frames (the opaque's with the engine's counts and without, and the water's) and keep a column of
/// 8 pixels beside each other, since number 7: with every pixel traced they drew a dark line every 8 pixels (`by_hash/code.rs` of the converter). The
/// first of them, `0x4a91_3b36_d8c4_f41d` by its code, has that since the pack's first number.
const GATHERED: [u64; 3] = [0x0ffd_3b91_1e35_e7d0, 0x6547_aeee_f562_cc81, 0xcdaa_46da_629c_a631];

/// The light of the lamps on the picture, which is ours on NVIDIA's cards since number 7 (`alone` in its `.tabled` file). The other cards' is as it was.
const LAMPS: u64 = 0x48e7_4d16_cbfa_45e3;
/// The concrete of the bridges, which reads its normal maps through the twin of a sampler since number 7 (`by_hash/code.rs`).
const CONCRETE: u64 = 0xd4f7_cbbb_f181_e452;

/// The march through the volumetric fog for fifteen of its 32 kinds of tile, which is ours on NVIDIA's cards since number 7 (one source,
/// `shaders/replace/fog_tiles.hlsli`, `alone` in the `.tabled` files). The other cards' are as they were,
/// and are made anew there all the same: [`CHANGED`] goes by the program, for every card.
/// (`LEONIDA_NATIVE_SHADER_FOG_BURSTS=0` has the translations on NVIDIA's again.)
const FOG_TILES: [u64; 15] = [
    0xc7fe_ccae_4e01_e454, 0xbc6c_a78d_5425_c179, 0x8bbc_bda6_008e_aa37, 0x915e_d81e_a580_a276, 0x2862_e80a_e0bf_bd1f,
    0xdf3a_ef23_e6df_0b24, 0x90f6_6a7c_e8cd_6085, 0x84ea_fa50_504b_c9ef, 0x8a7b_6807_6089_f7a8, 0x776d_835d_a5ff_a646,
    0x87df_9971_1607_dd60, 0x85f8_e9ab_a7fd_e2a6, 0xdb18_772f_ff8e_2c62, 0x481d_8caa_494c_661c, 0xa764_02b7_1586_13cf,
];
/// The same for two more, since number 8, which thick mist is made of: two of the sixteen with the height ramps. (The switch is theirs, too.)
const FOG_RAMPS: [u64; 2] = [0xce30_cb33_0ef3_4306, 0x919b_afe0_17d5_9512];
/// What makes the maps of the simulated water, two programs, and what looks up its height: since number 8 by the side of the maps' texels instead of the
/// simulation's cells (`by_hash/moved.rs`, `tests/water_sides.rs`).
const WATER_SIDES: [u64; 3] = [0x92b4_790e_b4c2_9f6d, 0xd98e_c8f2_1a94_3f44, 0xee15_3b91_8d4e_f2c9];
/// What sorts the tiles of the screen into the lists of their kinds: ours asks for its threads without a counter since number 8.
const SCREEN_TILES: u64 = 0xb8f3_f797_9d6b_bc50;
/// What the tiles of the sun's ray traced shadows cost, balanced by the light there: it goes round its twelve slices and no further since number 8
/// (`by_hash/code.rs`).
const TILE_BALANCE: u64 = 0x7b2c_3c1d_b229_8f44;

/// The programs the converter makes otherwise with each number of the pack, the oldest first (`PACK_IS` of `apps/game/src/play.rs`, where each number says
/// why). A pack of an earlier number has all others as they are now, and the next one takes them from it ([`Before`]): so a number may stand here only if
/// a whole pack was held against the one before it, and nothing else had changed. `|_| true` for one that changes them all, or where nobody looked.
/// It goes by the program, for every card: what is another on some cards alone stands in [`anew_on`] and [`anew_on_this_card`].
///
/// A test (`tests/released.rs`) fails where the converter holds a program otherwise than in the last release and nothing here says so.
const CHANGED: &[(u32, fn(u64) -> bool)] = &[
    (4, |h| emit::fences_its_group(h) || emit::halves_meet(h) || emit::draws_cables(h) || WAITS.contains(&h) || SKIN.contains(&h)),
    (5, |h| emit::has_thirds(h) || emit::halves_meet(h) || h == PANES || WHOLE_WAVES.contains(&h) || WIDE.contains(&h)),
    // (On NVIDIA's cards the mesh programs, too, and on Intel's what counts in the title's buffers of a format: told from the program, [`meshes`],
    // [`counted_typed_now`].)
    (6, |h| {
        let these = [&LIGHTS[..], &SHORT_PLACES, &CABLE_SHADOWS, &UNTRACED_RAYS];
        h == RAIN || h == WATER_RESOLVED || these.iter().any(|these| these.contains(&h))
    }),
    // (On NVIDIA's cards those that work out places in the heap of views, too: told from the program, [`names_views`].)
    // (And ours that says which pixels get a ray of the reflections: ours are put into every new pack as this version has them.)
    // (And on NVIDIA's cards the pixel programs that ask a quad for a texture's level: told from the program, [`read_at_the_quads_level_now`].)
    (7, |h| h == CONCRETE || h == LAMPS || FOG_TILES.contains(&h) || GATHERED.contains(&h) || emit::loads_moved(h)),
    (8, |h| FOG_RAMPS.contains(&h) || WATER_SIDES.contains(&h) || h == SCREEN_TILES || h == TILE_BALANCE || emit::folds_groups(h)),
];

/// Whether what changed since number `since` is known: every number behind it is in [`CHANGED`], and it is none of a later version.
fn is_known(since: u32) -> bool {
    CHANGED.first().is_some_and(|c| c.0 <= since.saturating_add(1)) && CHANGED.last().is_some_and(|c| since <= c.0)
}

/// Whether program `hash` is made otherwise now than for a pack of number `since`.
fn anew(hash: u64, since: u32) -> bool {
    CHANGED.iter().any(|(number, of)| *number > since && of(hash))
}

/// Whether every program is made otherwise on `card` than for its pack of number `since`.
///
/// On every card all are behind a pack of a number before 7: who has one skipped the last release, and nobody held what comes of it against a whole pack. Behind
/// one of number 7 only what changed is made anew, and named: `CHANGED`, [`anew_on_this_card`]. But where somebody asks for what makes nearly all of them others
/// (`emit::done_once`, or a part of the clean-up on a card that has none by itself), all are, for no list names those.
///
/// A Radeon's were all made anew behind a pack before number 5 when no other card's were: 691 of its 2,682 compute programs are others, `emit::joins_apart`, and of every stage
/// those that ask for a buffer's size, `emit::heap_indices_apart`. And again behind one before number 7: nearly all of theirs are cleaned up in part
/// (`emit::set_lean_parts`), which their code does not tell beforehand. What else is other for them alone since then goes along with that.
///
/// With number 6 the 64 that trace keep a ray without a place, a way or sound ends from Intel's cards (`emit::ray_sound`). Nothing has to be said of those:
/// all are ours there, and ours are put into every new pack as this version has them ([`Before::has`]). So they are on every other card (but for the 23 that
/// are translated on NVIDIA's), and come out the same, byte for byte.
fn anew_on(card: Card, since: u32) -> bool {
    since < 7 || since < 8 && (emit::done_once().iter().any(|&(_, is_on)| is_on) || !card.nvidia && !card.amd && emit::parts_asked_for())
}

/// [`anew`] of the programs that are another on some cards alone, on the card that [`set_card`] said. With number 6 one that counts rays adds for a whole
/// wave on Intel's cards, and 22 ask for waves of 64 lanes on those of the kind `amd-64-later`; with number 7 on NVIDIA's cards 318 that rays call end their
/// places in the heap of views (these stand in a table; all others that do are told by [`names_views`]), and 25 behind the reflections keep the console's
/// rule for endless light; and 337 ask for no barycentrics on a card that has none. With number 8 the one that cuts out the
/// projected decals says on RX 6000 cards of every one of its places that it differs between the lanes. (Asked behind every pack: [`Before::has`].)
fn anew_on_this_card(hash: u64, since: u32) -> bool {
    since < 6 && (emit::joins_additions(hash) || emit::whole_waves(hash))
        || since < 7 && (emit::lean() && (emit::called_by_hits(hash) || emit::leaves_endless_light_out(hash)) || emit::made_without_barycentrics(hash))
        || since < 8 && emit::says_its_places_apart(hash)
}

/// Why who has a pack of an earlier number gets a program as it is made now ([`is_made_anew`]).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anew {
    /// It is one of ours on this card: every pack has those anew.
    pub ours: bool,
    /// It is named, for every card ([`CHANGED`]).
    pub named: bool,
    /// It is named for this card ([`anew_on_this_card`]).
    pub named_here: bool,
    /// This card's are all made anew ([`anew_on`]).
    pub all: bool,
}

/// What is said of program `hash` for who has a pack of number `since` for `card`, the one that [`set_card`] said. (Not what `make` tells from a program's
/// code.) For the test that holds the converter against the last release's.
#[doc(hidden)]
pub fn is_made_anew(hash: u64, card: Card, since: u32) -> Anew {
    Anew { ours: ours::has(hash), named: anew(hash, since), named_here: anew_on_this_card(hash, since), all: anew_on(card, since) }
}

/// Programs of the lit fog that the pack `amd-64-later` has without the fast floats (`emit::fog_exact`), which suppose that no number is infinite or
/// none: the one of its tiles of class 4, which is the translation on these cards alone (`ours::TRANSLATED_LATER`). Ours has no such flag there, so
/// neither has the translation that takes its place. And [`RAIN`].
///
/// On an RX 9070 XT the fog in the rain has blue points, one place in each group of 8 x 4, where the distance jumps. That the fast floats make them
/// is not shown: no card here has the points. Not in it, and never to be: `c7feccae4e01e454`, the last of the same 32 (class 0). With exact floats RX 9000
/// cards are said to have stopped in it.
const FOG: [u64; 2] = [0x7c14_19b5_888b_6d38, RAIN];

/// The fog's tiles of class 7: with boxes of fog, layers of cloud and their sheet. It is said that rain alone asks for it, and that on RX 9000 cards it made
/// the first four points of its tiles hundreds of times too blue until it had exact floats. (Origin: NOTICE.md. Not seen here.)
const RAIN: u64 = 0x90f6_6a7c_e8cd_6085;

/// What water mirrors, blended with the frames before (`by_hash::RAY_CHECKED_TAPS`).
const WATER_RESOLVED: u64 = 0x9a33_a94e_2820_9a2f;

/// Whether program `hash` is translated without the fast floats on a card whose fog is (`fog`: [`emit::fog_exact`]).
fn is_exact(hash: u64, fog: bool) -> bool {
    fog && FOG.contains(&hash)
}

/// Runs `f` with the rules for program `hash` alone.
fn by_program<R>(hash: u64, f: impl FnOnce() -> R) -> R {
    by_program_on(hash, emit::fog_exact(), f)
}

/// [`by_program`] on a card with exact floats in its fog (`fog`), or any other.
fn by_program_on<R>(hash: u64, fog: bool, f: impl FnOnce() -> R) -> R {
    emit::with_idle_lds_reads(IDLE_READS.contains(&hash), || {
        emit::with_typed_counts(COUNTS.contains(&hash), || {
            emit::with_agreed_branches(AGREED.contains(&hash), || {
                emit::with_first_bits_of_nothing(ROUNDS.contains(&hash), || emit::with_exact_floats(is_exact(hash, fog), f))
            })
        })
    })
}

/// Whether a program reads the constants of its tables at rows the driver does not know (`emit::with_unknown_rows`; on NVIDIA's cards alone it makes
/// a difference): those of a pipeline with a mesh program, so the mesh programs (`mesh`, [`emit::mesh_rows_unknown`]) and the pixel programs that may
/// stand behind one. In pipelines of vertex programs no such constant was seen wrong, and more than half of all pipelines would have to be compiled again.
fn unknown_rows(mesh: bool, behind_mesh: bool) -> bool {
    if mesh { emit::mesh_rows_unknown() } else { behind_mesh }
}

/// Whether program `hash` has a raw form: for Ray Reconstruction, which wants every ray of a frame as it is, the reflections' rays get numbers of
/// their own for each pixel and frame, and none is left out (origin: NOTICE.md). The programs of the light have one whose random numbers go
/// through their places in order.
pub fn has_raw(hash: u64) -> bool {
    emit::has_raw_rays(hash) || ours::has_raw(hash)
}

/// The program of `container` as the renderer wants it, a pixel program also with the quad mask. A mesh program that hands on more than a
/// PC's may hands on the position alone; [`joined`] makes its others. `behind_mesh`: a pixel program that may stand behind a mesh program
/// ([`behind_meshes`]). ([`set_card`] first.)
pub fn program(hash: u64, container: &[u8], behind_mesh: bool) -> Vec<Result<Made, Missing>> {
    form(hash, container, false, behind_mesh)
}

/// Our own programs as the card of [`set_card`] takes them: hash, code, and whether it asks what the renderer's views are. (For the test of that choice.)
#[doc(hidden)]
pub fn own_programs() -> Vec<(u64, &'static [u8], bool)> {
    ours::taken()
}

/// The raw form of a program that has one ([`has_raw`]).
pub fn raw_program(hash: u64, container: &[u8]) -> Vec<Result<Made, Missing>> {
    if !has_raw(hash) {
        return vec![Err(Missing { hash, stage: None, why: "it has no raw form".to_owned() })];
    }
    form(hash, container, true, false)
}

/// Our own code for a program, in the form that takes its things from root tables where the translation beside it has all that form was written for, else
/// in the one that finds them in the heap: a program less in the pack is worse than a slower one.
fn put_own(
    own: &ours::Ours,
    tabled: impl FnOnce() -> Result<HostShader, String>,
    heap: impl FnOnce() -> Result<HostShader, String>,
) -> Result<(HostShader, Vec<bindings::Structure>), String> {
    if own.has_registers()
        && let Ok(host) = tabled().and_then(|host| own.put_into_registers(host))
    {
        return Ok((host, Vec::new()));
    }
    own.put_into(heap()?)
}

fn form(hash: u64, container: &[u8], raw: bool, behind_mesh: bool) -> Vec<Result<Made, Missing>> {
    let native = match guarded(container, || native(container)) {
        Ok(native) => native,
        Err(why) => return vec![Err(Missing { hash, stage: None, why })],
    };
    let translated = |quad: bool, rooted: bool| {
        let made = || if quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
        let bound = || by_program(hash, || emit::with_unknown_rows(unknown_rows(native.stage == HwStage::Ms, behind_mesh), || bound(rooted, made)));
        guarded(container, || if raw && emit::has_raw_rays(hash) { emit::with_raw_rays(bound) } else { bound() }.map_err(|e| e.to_string()))
    };
    let whole = |stage| -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let finish = |host: HostShader, structures: &[bindings::Structure], ours| {
                Ok(Made { hash, stage, bindings: bindings::written(&host, &native, structures)?, code: host.dxil, ours, form: USUAL })
            };
            // (With the quad mask it is the translation's: ours leave no pixels out.)
            let own = ours::of(hash, native.stage).filter(|_| stage != Stage::Quad);
            let of_raw = own.filter(|_| raw).map(|own| own.raw().ok_or("ours has no raw form")).transpose()?;
            match of_raw.as_ref().or(own) {
                Some(own) if own.alone() => {
                    let usual = translated(false, true)?;
                    match own.put_into_registers(usual.clone()) {
                        Ok(host) => finish(host, &[], true),
                        Err(_) => finish(usual, &[], false),
                    }
                }
                Some(own) => {
                    let (host, structures) = put_own(
                        own,
                        || translated(false, true),
                        || translated(false, false).or_else(|why| own.interface(&native).map_err(|e| format!("{why}; {e}"))),
                    )?;
                    finish(host, &structures, true)
                }
                None if stage == Stage::Mesh && too_much(container)? => finish(handed::with(Vec::new(), || translated(false, true))?, &[], false),
                None => finish(translated(stage == Stage::Quad, true)?, &[], false),
            }
        };
        made().map_err(|why| Missing { hash, stage: Some(stage), why })
    };
    match native.stage {
        HwStage::Vs => vec![whole(Stage::Vertex)],
        HwStage::Ms => vec![whole(Stage::Mesh)],
        HwStage::Cs => vec![whole(Stage::Compute)],
        _ => vec![whole(Stage::Pixel), whole(Stage::Quad)],
    }
}

/// The plain form of program `hash`, whose usual form is `usual`: only where the renderer can bind the same for it.
fn plain(hash: u64, container: &[u8], usual: &Made) -> Result<Made, Missing> {
    let made = || {
        let native = guarded(container, || native(container))?;
        let translate = || by_program(hash, || emit::translate(container));
        let host = guarded(container, || emit::without_lean(|| bound(true, translate)).map_err(|e| e.to_string()))?;
        if bindings::written(&host, &native, &[])? != usual.bindings {
            return Err("its plain form binds something else".to_owned());
        }
        Ok(Made { hash, stage: usual.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: PLAIN })
    };
    made().map_err(|why| Missing { hash, stage: Some(usual.stage), why })
}

/// The forms of pixel program `hash` that leave pixels out by their depth, whose usual ones are `usual`: none where it leaves none out (the quad mask
/// aside), or cannot be made so.
fn by_depth(hash: u64, container: &[u8], usual: &[&Made]) -> Vec<Result<Made, Missing>> {
    let made = |usual: &Made| -> Result<Option<Made>, String> {
        let native = guarded(container, || native(container))?;
        let quad = usual.stage == Stage::Quad;
        let translate = || by_program(hash, || bound(true, || if quad { emit::translate_quad_masked(container) } else { emit::translate(container) }));
        let Some(host) = guarded(container, || Ok(emit::with_kills_by_depth(translate)))? else { return Ok(None) };
        let host = host.map_err(|e| e.to_string())?;
        if bindings::written(&host, &native, &[])? != usual.bindings {
            return Err("its form by the depth binds something else".to_owned());
        }
        Ok(Some(Made { hash, stage: usual.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: BY_DEPTH }))
    };
    let mut out = Vec::new();
    // (The one without the quad mask first: it says whether there is anything to do.)
    for stage in [Stage::Pixel, Stage::Quad] {
        let Some(usual) = usual.iter().find(|m| m.stage == stage) else { break };
        match made(usual).transpose() {
            Some(made) => out.push(made.map_err(|why| Missing { hash, stage: Some(stage), why })),
            None => break,
        }
    }
    out
}

/// The packed forms of the mesh or pixel program of `container`; none where it is no such program, or one of ours runs in its place. A mesh program
/// that hands on too much in its usual form may have one that does not; where even that one does, there is none.
pub fn packed_program(hash: u64, container: &[u8]) -> Vec<Result<Made, Missing>> {
    let Ok(native) = guarded(container, || native(container)) else { return Vec::new() };
    let stages: &[Stage] = match native.stage {
        HwStage::Ms => &[Stage::Mesh],
        HwStage::Ps => &[Stage::Pixel, Stage::Quad],
        _ => return Vec::new(),
    };
    if ours::has(hash) || !guarded(container, || packed::has(container).map_err(|e| e.to_string())).unwrap_or(false) {
        return Vec::new();
    }
    let one = |&stage: &Stage| {
        let made = || -> Result<Made, String> {
            if stage == Stage::Mesh && guarded(container, || packed::with(|| handed::too_much(container)).map_err(|e| e.to_string()))? {
                return Err("it hands on too much in its packed form too".to_owned());
            }
            let translate = || if stage == Stage::Quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
            let bound = || by_program(hash, || emit::with_unknown_rows(unknown_rows(stage == Stage::Mesh, true), || bound(true, translate)));
            let lanes = if lanes_are_wanted() { lanes(hash) } else { 1 };
            let host = guarded(container, || packed::with(|| emit::with_mesh_lanes(lanes, bound)).map_err(|e| e.to_string()))?;
            Ok(Made { hash, stage, bindings: bindings::written(&host, &native, &[])?, code: host.dxil, ours: false, form: PACKED })
        };
        made().map_err(|why| Missing { hash, stage: Some(stage), why: format!("its packed form: {why}") })
    };
    stages.iter().map(one).collect()
}

/// The form of mesh program `hash` with several lanes in a thread, for one of [`LANES`]. One that hands on too much in its usual form has none: it
/// runs in its joined ones.
fn woven_program(hash: u64, container: &[u8]) -> Result<Made, Missing> {
    let made = || {
        let native = guarded(container, || native(container))?;
        if native.stage != HwStage::Ms || ours::has(hash) || too_much(container)? {
            return Err("it runs in another form".to_owned());
        }
        let form = |lanes| guarded(container, || emit::with_mesh_lanes(lanes, || by_program(hash, || emit::with_unknown_rows(unknown_rows(true, false), || bound(true, || emit::translate(container))))).map_err(|e| e.to_string()));
        let host = form(lanes(hash))?;
        if form(1)?.dxil == host.dxil {
            return Err("it cannot be made so".to_owned());
        }
        Ok(Made { hash, stage: Stage::Mesh, bindings: bindings::written(&host, &native, &[])?, code: host.dxil, ours: false, form: WOVEN })
    };
    made().map_err(|why| Missing { hash, stage: Some(Stage::Mesh), why: format!("several lanes in a thread: {why}") })
}

fn too_much(container: &[u8]) -> Result<bool, String> {
    guarded(container, || handed::too_much(container).map_err(|e| e.to_string()))
}

/// The key of the `n`th joined form of mesh program `hash` that a pack made here has, as `render/joined.rs` looks for it.
pub fn numbered(hash: u64, n: u32) -> u64 {
    hash ^ u64::from_le_bytes(*blake3::hash(&n.to_le_bytes()).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// A program that may stand in a pair.
struct Whole<'c> {
    container: &'c [u8],
    /// What its usual form binds, by its stage; the renderer binds that for its other form too.
    binds: Vec<(Stage, Vec<u8>)>,
    /// The values it hands on (a mesh program) or takes (a pixel program), as the console's program declares them.
    declares: Vec<Value>,
    /// Those a pixel program reads.
    reads: Vec<Value>,
}

/// One half of a pair to make: a mesh or a pixel program with only what is read.
struct Half<'a> {
    hash: u64,
    stage: Stage,
    of: &'a Whole<'a>,
    reads: &'a [Value],
}

impl Half<'_> {
    fn made(&self) -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let container = self.of.container;
            let usual = self.of.binds.iter().find(|b| b.0 == self.stage).ok_or("its usual form is missing")?;
            let native = guarded(container, || native(container))?;
            let translate = || if self.stage == Stage::Quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
            let bound = || emit::with_unknown_rows(unknown_rows(self.stage == Stage::Mesh, true), || bound(true, translate));
            let host = handed::with(self.reads.to_vec(), || guarded(container, || bound().map_err(|e| e.to_string())))?;
            if bindings::written(&host, &native, &[])? != usual.1 {
                return Err("it binds something else than the usual form".to_owned());
            }
            Ok(Made { hash: self.hash, stage: self.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: JOINED })
        };
        made().map_err(|why| Missing { hash: self.hash, stage: Some(self.stage), why: format!("half of a pair: {why}") })
    }
}

/// The pairs that need it, of `large` (mesh programs that hand on too much) and `pixels`: each mesh program once for every set of values read
/// behind it, and each pixel program once.
///
/// Which programs the game puts together stands in its pipelines, and at a first start nobody has seen those. But the game compiles the two
/// of a pair together: the pixel program declares the very values the mesh program hands on. That finds all 85 pairs a list of 99,168 of its
/// pipelines has, and some that never come.
fn pairs<'a>(large: &'a BTreeMap<u64, Whole<'a>>, pixels: &'a BTreeMap<u64, Whole<'a>>, missing: &mut Vec<Missing>) -> Vec<Half<'a>> {
    let mut by_values: BTreeMap<&[Value], Vec<u64>> = BTreeMap::new();
    pixels.iter().for_each(|(&hash, p)| by_values.entry(&p.declares).or_default().push(hash));
    let (mut out, mut behind) = (Vec::new(), BTreeSet::new());
    for (&hash, of) in large {
        let mut forms = BTreeMap::new();
        for pixel in by_values.get(&of.declares[..]).into_iter().flatten() {
            match guarded(of.container, || handed::columns(of.container, &pixels[pixel].reads).map_err(|e| e.to_string())) {
                Ok(columns) => {
                    forms.entry(columns).or_insert(&pixels[pixel].reads[..]);
                    behind.insert(*pixel);
                }
                Err(why) => missing.push(Missing { hash, stage: Some(Stage::Mesh), why }),
            }
        }
        out.extend(forms.into_values().map(|reads| Half { hash, stage: Stage::Mesh, of, reads }));
    }
    for hash in behind {
        let of = &pixels[&hash];
        out.extend([Stage::Pixel, Stage::Quad].map(|stage| Half { hash, stage, of, reads: &of.reads }));
    }
    out
}

/// The pixel programs of `containers` that may stand behind a mesh program: those that take the very values one hands on, as in [`pairs`].
/// That finds every one of the 35,580 pairs in a list of the game's pipelines, and leaves out the interface's programs, which stand in many. One
/// that cannot be read counts as such.
fn behind_meshes(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    behind_meshes_that(containers, threads, &|_| true)
}

/// Those of [`behind_meshes`] for the mesh programs that are `wanted`.
fn behind_meshes_that(containers: &[(u64, &[u8])], threads: usize, wanted: &(dyn Fn(&[u8]) -> bool + Sync)) -> std::io::Result<HashSet<u64>> {
    let (handed_on, takes) = (Mutex::new(BTreeSet::new()), Mutex::new(Vec::new()));
    let look = |n: usize| {
        let (hash, container) = containers[n];
        let values = |outputs| guarded(container, || handed::declared(container, outputs).map_err(|e| e.to_string())).ok();
        match guarded(container, || native(container)).map(|native| native.stage) {
            Ok(HwStage::Ms) if wanted(container) => handed_on.lock().unwrap_or_else(|e| e.into_inner()).extend(values(true)),
            Ok(HwStage::Ps) => takes.lock().unwrap_or_else(|e| e.into_inner()).push((hash, values(false))),
            _ => {}
        }
    };
    each(containers.len(), threads, &look, &|_| ())?;
    let handed_on = handed_on.into_inner().unwrap_or_else(|e| e.into_inner());
    let takes = takes.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(takes.into_iter().filter(|(_, values)| values.as_ref().is_none_or(|v| handed_on.contains(v))).map(|(hash, _)| hash).collect())
}

/// Those of `containers` that ask once, on this card, whether a lane is a helper ([`emit::asks_once_now`]).
fn asked_once_now(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let found = Mutex::new(HashSet::new());
    if emit::helper_at_entry() {
        let look = |n: usize| {
            let (hash, container) = containers[n];
            if guarded(container, || Ok::<_, String>(emit::asks_once_now(container))).unwrap_or(true) {
                found.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
            }
        };
        each(containers.len(), threads, &look, &|_| ())?;
    }
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// Those of `containers` that count in a buffer the title declares with a format, whose counts are typed ones on this card since number 6 of the pack
/// ([`emit::typed_counts`]).
fn counted_typed_now(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let found = Mutex::new(HashSet::new());
    if emit::typed_counts::on() {
        let look = |n: usize| {
            let (hash, container) = containers[n];
            if guarded(container, || Ok::<_, String>(emit::typed_counts::may_change(container))).unwrap_or(true) {
                found.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
            }
        };
        each(containers.len(), threads, &look, &|_| ())?;
    }
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// Those of `containers` that work out places in the title's heap of views themselves, on NVIDIA's cards: such a place ends with the title's own since
/// number 7 of the pack, as it did on every other card before. (What a ray hits says which textures it has. Read from a record that is not there yet, or not
/// any more, that is any number, and a view from past the heap's end can take the card down.) The program declares that it does.
fn names_views(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let found = Mutex::new(HashSet::new());
    let look = |n: usize| {
        let (hash, container) = containers[n];
        if guarded(container, || native(container)).is_ok_and(|native| native.layout.iter().any(|p| p.root == RootType::ResourceHeap)) {
            found.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
        }
    };
    each(containers.len(), threads, &look, &|_| ())?;
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// The pixel programs of `containers` that may read a texture behind a branch otherwise on this card since number 7 of the pack
/// ([`emit::layer_gradients`]). Which ones do only their translation says, so all that ask a quad for a level are made again; the others among them come
/// out as they were.
fn read_at_the_quads_level_now(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let found = Mutex::new(HashSet::new());
    if emit::layer_gradients() {
        let look = |n: usize| {
            let (hash, container) = containers[n];
            if guarded(container, || Ok::<_, String>(emit::layer_gradients_may_change(container))).unwrap_or(true) {
                found.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
            }
        };
        each(containers.len(), threads, &look, &|_| ())?;
    }
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// The mesh programs of `containers`: 984 of the title's 8,765 have constants whose rows the driver does not know since number 6 of the pack
/// ([`unknown_rows`]). Which ones only their translation says, so all are made again; the others come out as they were.
fn meshes(containers: &[(u64, &[u8])], threads: usize) -> std::io::Result<HashSet<u64>> {
    let found = Mutex::new(HashSet::new());
    let look = |n: usize| {
        let (hash, container) = containers[n];
        if guarded(container, || native(container)).is_ok_and(|native| native.stage == HwStage::Ms) {
            found.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
        }
    };
    each(containers.len(), threads, &look, &|_| ())?;
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// Where a program lies in the pack.
#[derive(Clone, Copy)]
struct Entry {
    code: u32,
    at: u64,
    bindings: u32,
    /// The first bytes of a digest of both: whether what a stopped start left is what it wrote.
    mark: [u8; 24],
}

impl Entry {
    fn bytes(&self, (hash, stage, form): (u64, Stage, u8)) -> [u8; ENTRY as usize] {
        let mut out = [0; ENTRY as usize];
        out[..8].copy_from_slice(&hash.to_le_bytes());
        (out[8], out[9]) = (stage as u8, form);
        out[12..16].copy_from_slice(&self.code.to_le_bytes());
        out[16..24].copy_from_slice(&self.at.to_le_bytes());
        out[24..48].copy_from_slice(&self.mark);
        out[48..52].copy_from_slice(&self.bindings.to_le_bytes());
        out
    }

    fn read(row: &[u8; ENTRY as usize]) -> Option<((u64, Stage, u8), Self)> {
        let word = |at: usize| u32::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let long = |at: usize| u64::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let stage = [Stage::Quad, Stage::Vertex, Stage::Pixel, Stage::Compute, Stage::Mesh].into_iter().find(|&s| s as u8 == row[8])?;
        Some(((long(0), stage, row[9]), Self { code: word(12), at: long(16), bindings: word(48), mark: *row[24..].first_chunk().expect("inside a row") }))
    }
}

fn mark(bindings: &[u8], code: &[u8]) -> [u8; 24] {
    let mut digest = blake3::Hasher::new();
    digest.update(bindings).update(code);
    *digest.finalize().as_bytes().first_chunk().expect("thirty-two are more")
}

/// The pack as it grows: the programs behind a list that is written last, and beside it the rows of that list as they come (`journal`), so that
/// another start goes on behind the last program that is whole.
struct Pack {
    path: PathBuf,
    file: File,
    journal: File,
    at: u64,
    list: BTreeMap<(u64, Stage, u8), Entry>,
}

impl Pack {
    fn open(work: &Path, card: Card) -> std::io::Result<Self> {
        let open = |path: &Path| File::options().read(true).write(true).create(true).truncate(false).open(path);
        let path = work.join(format!("programs-{card}"));
        let (mut file, mut journal) = (open(&path)?, open(&work.join(format!("list-{card}")))?);
        let mut rows = Vec::new();
        journal.read_to_end(&mut rows)?;
        let len = file.metadata()?.len();
        let (mut at, mut whole, mut list) = (HEAD + ENTRY * ROOM, 0, BTreeMap::new());
        file.seek(SeekFrom::Start(at.min(len)))?;
        let mut bytes = Vec::new();
        for row in rows.as_chunks::<{ ENTRY as usize }>().0 {
            let Some((key, entry)) = Entry::read(row) else { break };
            let size = u64::from(entry.bindings) + u64::from(entry.code);
            if entry.at != at || at + size > len {
                break;
            }
            bytes.resize(size as usize, 0);
            file.read_exact(&mut bytes)?;
            let (bindings, code) = bytes.split_at(entry.bindings as usize);
            if mark(bindings, code) != entry.mark {
                break;
            }
            (at, whole) = (at + size, whole + ENTRY);
            // (Pairs are made again: they are numbered in one go. So are the few plain forms and those by the depth.)
            if key.2 == USUAL {
                list.insert(key, entry);
            }
        }
        file.set_len(at)?;
        journal.set_len(whole)?;
        file.seek(SeekFrom::Start(at))?;
        journal.seek(SeekFrom::Start(whole))?;
        Ok(Self { path, file, journal, at, list })
    }

    /// Whether all of program `hash` was made before.
    fn has(&self, hash: u64) -> bool {
        whole_of(|stage| self.list.get(&(hash, stage, USUAL)).copied()).is_some()
    }

    /// What was made of it then.
    fn kept(&mut self, hash: u64) -> std::io::Result<Option<Vec<Made>>> {
        let Some(there) = whole_of(|stage| self.list.get(&(hash, stage, USUAL)).copied()) else { return Ok(None) };
        let mut out = Vec::new();
        for (stage, entry) in there {
            let mut bindings = vec![0; entry.bindings as usize];
            let mut code = vec![0; entry.code as usize];
            self.file.seek(SeekFrom::Start(entry.at))?;
            self.file.read_exact(&mut bindings)?;
            self.file.read_exact(&mut code)?;
            let ours = stage != Stage::Quad && ours::has(hash);
            out.push(Made { hash, stage, bindings, code, ours, form: USUAL });
        }
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(Some(out))
    }

    fn put(&mut self, hash: u64, m: &Made) -> std::io::Result<()> {
        if self.list.len() as u64 == ROOM {
            return Err(std::io::Error::other("more programs than its list has room for"));
        }
        let entry = Entry { code: m.code.len() as u32, at: self.at, bindings: m.bindings.len() as u32, mark: mark(&m.bindings, &m.code) };
        let key = (hash, m.stage, m.form);
        self.file.write_all(&m.bindings)?;
        self.file.write_all(&m.code)?;
        self.journal.write_all(&entry.bytes(key))?;
        self.list.insert(key, entry);
        self.at += (m.bindings.len() + m.code.len()) as u64;
        Ok(())
    }

    /// Writes the list and gives the file the name `out`.
    fn finish(mut self, out: &Path) -> std::io::Result<()> {
        let mut head = TAG.to_vec();
        head.extend((self.list.len() as u32).to_le_bytes());
        head.extend([0; 4]);
        self.list.iter().for_each(|(&key, entry)| head.extend(entry.bytes(key)));
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&head)?;
        self.file.sync_all()?;
        drop(self.file);
        std::fs::rename(&self.path, out)
    }
}

/// The programs of `there` that make up a whole one: its only stage, or a pixel program's two forms.
fn whole_of(of: impl Fn(Stage) -> Option<Entry>) -> Option<Vec<(Stage, Entry)>> {
    let of = |stage| of(stage).map(|e| (stage, e));
    let alone = [Stage::Vertex, Stage::Compute, Stage::Mesh].into_iter().find_map(of);
    match (alone, of(Stage::Pixel), of(Stage::Quad)) {
        (Some(one), ..) => Some(vec![one]),
        (None, Some(pixel), Some(quad)) => Some(vec![pixel, quad]),
        _ => None,
    }
}

/// The pack of an earlier version, made for the same game and card: what comes out of the converter as it stands there is taken from it.
struct Before {
    file: Mutex<File>,
    /// Its number.
    since: u32,
    list: HashMap<(u64, Stage), Entry>,
}

impl Before {
    fn open(path: &Path, since: u32) -> std::io::Result<Self> {
        if !is_known(since) {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = [0; HEAD as usize];
        file.read_exact(&mut head)?;
        let count = u64::from(u32::from_le_bytes(*head[8..].first_chunk().expect("inside the head")));
        if head[..8] != *TAG || count > ROOM {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut rows = vec![0; (count * ENTRY) as usize];
        file.read_exact(&mut rows)?;
        let rows = rows.as_chunks::<{ ENTRY as usize }>().0.iter().filter_map(Entry::read);
        let fits = |e: &Entry| e.at.checked_add(u64::from(e.bindings) + u64::from(e.code)).is_some_and(|end| end <= len);
        let list = rows.filter(|(key, e)| key.2 == USUAL && fits(e)).map(|((hash, stage, _), e)| ((hash, stage), e)).collect();
        Ok(Self { file: Mutex::new(file), since, list })
    }

    /// Where program `hash` stands, if all of it does and would come out the same.
    fn stands(&self, hash: u64) -> Option<Vec<(Stage, Entry)>> {
        // (Ours are only copied: always as this version has them.)
        whole_of(|stage| self.list.get(&(hash, stage)).copied()).filter(|_| !ours::has(hash) && !anew(hash, self.since) && !anew_on_this_card(hash, self.since))
    }

    /// It, if it is whole.
    fn has(&self, hash: u64) -> Option<Vec<Made>> {
        self.stands(hash)?.into_iter().map(|(stage, entry)| self.one(hash, stage, entry)).collect()
    }

    /// Whether a new pack for `card` is to take program `hash` from here, going by its name alone: none of `anew_here`, nor any where all come out otherwise.
    fn is_to_be_taken(&self, card: Card, anew_here: &HashSet<u64>, hash: u64) -> bool {
        !anew_here.contains(&hash) && !anew_on(card, self.since) && self.stands(hash).is_some()
    }

    /// What it does take of it.
    fn taken(&self, card: Card, anew_here: &HashSet<u64>, hash: u64) -> Option<Vec<Made>> {
        if !self.is_to_be_taken(card, anew_here, hash) {
            return None;
        }
        // (It may be the usual one of the card's maker: then what this card refuses is in it, and made anew, and all others are the same for both.)
        self.has(hash).filter(|made| !made.iter().any(|m| card.refuses(&m.code)))
    }

    /// Whether this is what stands here of it.
    fn is_same(&self, made: &Made) -> bool {
        self.list.get(&(made.hash, made.stage)).is_some_and(|entry| entry.mark == mark(&made.bindings, &made.code))
    }

    fn one(&self, hash: u64, stage: Stage, entry: Entry) -> Option<Made> {
        let mut bindings = vec![0; entry.bindings as usize + entry.code as usize];
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(entry.at)).and_then(|_| file.read_exact(&mut bindings)).ok()?;
        }
        let code = bindings.split_off(entry.bindings as usize);
        (mark(&bindings, &code) == entry.mark).then_some(Made { hash, stage, bindings, code, ours: false, form: USUAL })
    }
}

/// What the threads share.
struct State<'c> {
    pack: Pack,
    went: Went,
    failed: Option<std::io::Error>,
    /// How many joined forms each mesh program has so far.
    forms: HashMap<u64, u32>,
    /// The pixel programs, and the mesh programs that hand on too much: for the pairs.
    pixels: BTreeMap<u64, Whole<'c>>,
    large: BTreeMap<u64, Whole<'c>>,
}

/// Asked for every program before it goes in; what it refuses is missing.
pub type Check<'a> = &'a (dyn Fn(&Made) -> Result<(), String> + Sync);

/// How far a pack is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Far {
    /// So many programs are done, of so many. Most of them may only be copied, which takes next to no time.
    pub done: u64,
    pub all: u64,
    /// What takes the time: those that were made since this start, and all that it has to make, by their [`weight`]. (As many as there are, if all are made.
    /// How much there is to make is known before the first.)
    pub made: f64,
    pub to_make: f64,
    /// So many of those done came out as they are in the pack of the version before. (Who has that one has their pipelines.)
    pub same: u64,
}

/// What [`make`] tells how far it is.
pub type Tell<'a> = &'a dyn Fn(Far);

/// How long a program takes beside the others, by the bytes of its container: known before it is made.
fn weight(container: &[u8]) -> u64 {
    container.len() as u64
}

/// The pairs at the end take one part in so many of what all the programs take.
const PAIRS_ARE: u64 = 25;

impl State<'_> {
    fn add(&mut self, made: Result<Made, Missing>, is_kept: bool) {
        let m = match made {
            Ok(_) if self.failed.is_some() => return,
            Ok(m) => m,
            Err(missing) => return self.went.missing.push(missing),
        };
        let mut key = m.hash;
        if m.form == JOINED && m.stage == Stage::Mesh {
            // (Without a gap, whichever could not be made: so the renderer looks for them.)
            let n = self.forms.entry(m.hash).or_default();
            key = numbered(m.hash, *n);
            *n += 1;
        }
        if !is_kept && let Err(e) = self.pack.put(key, &m) {
            self.failed = Some(e);
            return;
        }
        self.went.made[m.stage as usize] += usize::from(m.form == USUAL);
        self.went.joined += usize::from(m.form == JOINED);
        self.went.plain += usize::from(m.form == PLAIN);
        self.went.packed += usize::from(m.form == PACKED);
        self.went.woven += usize::from(m.form == WOVEN);
        self.went.by_depth += usize::from(m.form == BY_DEPTH);
        self.went.ours += usize::from(m.ours);
        self.went.kept += usize::from(is_kept);
    }
}

fn checked(made: Result<Made, Missing>, check: Check<'_>) -> Result<Made, Missing> {
    made.and_then(|m| match check(&m) {
        Ok(()) => Ok(m),
        Err(why) => Err(Missing { hash: m.hash, stage: Some(m.stage), why }),
    })
}

/// Runs `one` for every number below `count` on `threads` threads with room for the converter, and tells this thread's `tell` how many are done.
fn each(count: usize, threads: usize, one: &(dyn Fn(usize) + Sync), tell: &dyn Fn(usize)) -> std::io::Result<()> {
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        let work = || {
            loop {
                let n = next.fetch_add(1, Relaxed);
                if n >= count {
                    break;
                }
                one(n);
                done.fetch_add(1, Relaxed);
            }
        };
        let mut all = Vec::new();
        for _ in 0..threads.clamp(1, count.max(1)) {
            match std::thread::Builder::new().name("make-pack".into()).stack_size(STACK).spawn_scoped(s, work) {
                Ok(thread) => all.push(thread),
                // (Those there are do it.)
                Err(e) if all.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        while all.iter().any(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(50));
            tell(done.load(Relaxed));
        }
        Ok(())
    })
}

/// Makes the pack at `out` from `containers`, each with its [`hash`], on `threads` threads. What it has made stays in the folder `work` (on the
/// same disk as `out`), where another start goes on from it. `tell` hears how much of how much is done, from this thread. The file is
/// there whole or not at all; an error is one of the disk, never of a program.
///
/// `before`: the pack an earlier version made of the same game for the same card, and its number. The programs that have not changed since
/// ([`CHANGED`]) come from it; where it cannot be read, or is older than that is known for, all are made.
pub fn make<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    before: Option<(&Path, u32)>,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
) -> Result<Went, String> {
    let before = before.and_then(|(path, since)| Before::open(path, since).ok());
    // (The others' programs do not depend on it.)
    let behind = if card.nvidia {
        let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).collect();
        behind_meshes(&containers, threads).map_err(|e| format!("{}: {e}", out.display()))?
    } else {
        HashSet::new()
    };
    // (What a kind of Radeon has otherwise since packs of number 4, NVIDIA's and Intel's cards since number 6, and NVIDIA's again since number 7, is told
    // from the program, not its hash alone. One for NVIDIA's cards has a line in `general_mends.rs` too, for the renderer's shorter programs, which it does
    // not reach.)
    let mut anew_here = HashSet::new();
    let of = |e: std::io::Error| format!("{}: {e}", out.display());
    if card.nvidia && before.as_ref().is_some_and(|before| before.since < 7) {
        set_card(card);
        let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).collect();
        anew_here.extend(names_views(&containers, threads).map_err(of)?);
        anew_here.extend(read_at_the_quads_level_now(&containers, threads).map_err(of)?);
    }
    if let Some(before) = before.as_ref().filter(|before| before.since < 6) {
        set_card(card);
        let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).collect();
        if emit::mesh_rows_unknown() {
            anew_here.extend(meshes(&containers, threads).map_err(of)?);
        }
        anew_here.extend(counted_typed_now(&containers, threads).map_err(of)?);
        anew_here.extend(containers.iter().map(|c| c.0).filter(|&hash| emit::joins_additions(hash) || emit::whole_waves(hash)));
        if before.since < 4 {
            anew_here.extend(asked_once_now(&containers, threads).map_err(of)?);
        }
    }
    let before = before.as_ref().map(|before| (before, &anew_here));
    make_of(containers, card, before, refused_on(card), work, out, threads, check, tell, &|hash, container| program(hash, container, behind.contains(&hash)))
}

/// [`make`] of programs that did not come with the game's own: what a pixel program of these stands behind cannot be told from them alone (a mod
/// that changes how something looks brings that program and leaves the mesh program in front of it), so each is made as for behind a mesh program.
pub fn make_others<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
) -> Result<Went, String> {
    let pixel = |container: &[u8]| guarded(container, || native(container)).is_ok_and(|native| native.stage == HwStage::Ps);
    make_of(containers, card, None, refused_on(card), work, out, threads, check, tell, &|hash, container| {
        program(hash, container, card.nvidia && pixel(container))
    })
}

/// Adds what `one` makes of every number below `count`, as [`each`] runs it, in the order of the numbers and not of the threads: a mesh program's
/// joined forms are numbered as they are added, and what has a number is to be the same in every pack of the same game.
fn add_in_order(state: &Mutex<State<'_>>, count: usize, threads: usize, one: &(dyn Fn(usize) -> Result<Made, Missing> + Sync), tell: &dyn Fn(usize)) -> std::io::Result<()> {
    let made: Vec<_> = (0..count).map(|_| Mutex::new(None)).collect();
    let keep = |n: usize| *made[n].lock().unwrap_or_else(|e| e.into_inner()) = Some(one(n));
    each(count, threads, &keep, tell)?;
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    made.into_iter().filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).for_each(|m| state.add(m, false));
    Ok(())
}

/// [`make`] of the raw forms ([`raw_program`]), each under the program's own hash: a pack to stand beside the other.
pub fn make_raw<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
) -> Result<Went, String> {
    make_of(containers, card, None, &[], work, out, threads, check, tell, &raw_program)
}

/// [`make`] of the packed forms ([`packed_program`]) of the mesh programs and of the pixel programs that may stand behind one of those: a pack to stand
/// beside the other, which stays as it is. For NVIDIA's cards alone: it was measured on those.
pub fn make_packed<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
) -> Result<Went, String> {
    if !card.nvidia {
        return Err(format!("no packed forms for {card}: they are for NVIDIA's cards"));
    }
    let all: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).collect();
    let has = |container: &[u8]| guarded(container, || packed::has(container).map_err(|e| e.to_string())).unwrap_or(false);
    let behind = behind_meshes_that(&all, threads, &has).map_err(|e| format!("{}: {e}", out.display()))?;
    let is_mesh = |container: &[u8]| guarded(container, || native(container)).is_ok_and(|native| native.stage == HwStage::Ms);
    let look = |hash: u64, container: &[u8]| behind.contains(&hash) || is_mesh(container);
    make_of(containers, card, None, &[], work, out, threads, check, tell, &|hash, container| {
        if look(hash, container) { packed_program(hash, container) } else { Vec::new() }
    })
}

/// [`make`] of the mesh programs of [`LANES`] with several lanes in a thread: a pack to stand beside the other, which stays as it is. For NVIDIA's cards
/// alone: it was measured on those.
pub fn make_woven<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
) -> Result<Went, String> {
    if !card.nvidia {
        return Err(format!("no mesh programs with several lanes in a thread for {card}: they are for NVIDIA's cards"));
    }
    make_of(containers, card, None, &[], work, out, threads, check, tell, &|hash, container| if lanes(hash) > 1 { vec![woven_program(hash, container)] } else { Vec::new() })
}

#[allow(clippy::too_many_arguments)]
fn make_of<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    before: Option<(&Before, &HashSet<u64>)>,
    refused: &[u64],
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: Tell<'_>,
    of_container: &(dyn Fn(u64, &[u8]) -> Vec<Result<Made, Missing>> + Sync),
) -> Result<Went, String> {
    set_card(card);
    let of = |e: std::io::Error| format!("{}: {e}", out.display());
    let mut seen = HashSet::new();
    let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).filter(|c| seen.insert(c.0)).collect();
    // (The pairs, which take as long as a few hundred programs.)
    let total = (containers.len() + containers.len() / 50) as u64;
    let pack = Pack::open(work, card).map_err(of)?;
    // (What is there from a stopped start, or comes from the pack before, is only copied.)
    let is_copied = |hash| pack.has(hash) || before.is_some_and(|(before, anew)| before.is_to_be_taken(card, anew, hash));
    let of_all = |is: &dyn Fn(u64) -> bool| containers.iter().filter(|c| is(c.0)).map(|c| weight(c.1)).sum::<u64>();
    // (The pairs are made anew by every start, whatever was there.)
    let (whole, least) = (of_all(&|_| true), of_all(&|hash| !is_copied(hash)));
    let pairs_weigh = whole / PAIRS_ARE;
    let (so_far, to_make, same) = (AtomicU64::new(0), AtomicU64::new(least + pairs_weigh), AtomicU64::new(0));
    let programs = |weigh: u64| weigh as f64 * total as f64 / (whole + pairs_weigh).max(1) as f64;
    let far = |done, pairs| Far { done, all: total, made: programs(so_far.load(Relaxed) + pairs), to_make: programs(to_make.load(Relaxed)), same: same.load(Relaxed) };
    let state = Mutex::new(State { pack, went: Went::default(), failed: None, forms: HashMap::new(), pixels: BTreeMap::new(), large: BTreeMap::new() });
    let hold = || state.lock().unwrap_or_else(|e| e.into_inner());

    let program = |n: usize| {
        let (hash, container) = containers[n];
        let kept = {
            let mut state = hold();
            if state.failed.is_some() {
                return;
            }
            state.pack.kept(hash).unwrap_or_else(|e| {
                state.failed = Some(e);
                None
            })
        };
        let is_kept = kept.is_some();
        let may = before.filter(|(before, anew)| !is_kept && before.is_to_be_taken(card, anew, hash));
        let taken = may.and_then(|(before, anew)| before.taken(card, anew, hash));
        let taken_of_it = taken.as_ref().map_or(0, Vec::len);
        let is_made = !is_kept && taken.is_none();
        if is_made && may.is_some() {
            // (It came to harm there, or this card refuses it.)
            to_make.fetch_add(weight(container), Relaxed);
        }
        let made = kept.or(taken).map_or_else(|| of_container(hash, container).into_iter().map(|m| checked(m, check)).collect(), |there| there.into_iter().map(Ok).collect::<Vec<_>>());
        // (Ours are the whole program and stand in no pair that needs this.)
        let good = || made.iter().filter_map(|m| m.as_ref().ok());
        let is_same = before.is_some_and(|(before, _)| !made.is_empty() && made.iter().all(|m| m.as_ref().is_ok_and(|m| before.is_same(m))));
        let plain = good().next().filter(|m| !m.ours && refused.contains(&hash)).map(|m| checked(plain(hash, container, m), check));
        let first = good().next().filter(|m| !m.ours && m.form == USUAL);
        let pixel = first.filter(|m| m.stage == Stage::Pixel);
        let depths: Vec<_> = if pixel.is_some() && card.rdna3 && STOPPED.contains(&hash) {
            by_depth(hash, container, &good().collect::<Vec<_>>()).into_iter().map(|m| checked(m, check)).collect()
        } else {
            Vec::new()
        };
        let large = first.is_some_and(|m| m.stage == Stage::Mesh) && too_much(container).unwrap_or(false);
        let whole = (large || pixel.is_some()).then(|| {
            let declares = guarded(container, || handed::declared(container, large).map_err(|e| e.to_string()))?;
            let reads = pixel.map_or(Ok(Vec::new()), |m| handed::read(&m.code).map_err(|e| e.to_string()))?;
            Ok::<_, String>(Whole { container, binds: good().map(|m| (m.stage, m.bindings.clone())).collect(), declares, reads })
        });
        let mut state = hold();
        match whole {
            Some(Ok(whole)) if large => drop(state.large.insert(hash, whole)),
            Some(Ok(whole)) => drop(state.pixels.insert(hash, whole)),
            _ => {}
        }
        state.went.taken += taken_of_it;
        made.into_iter().for_each(|m| state.add(m, is_kept));
        plain.into_iter().chain(depths).for_each(|m| state.add(m, false));
        same.fetch_add(is_same.into(), Relaxed);
        so_far.fetch_add(if is_made { weight(container) } else { 0 }, Relaxed);
    };
    let mut all = each(containers.len(), threads, &program, &|done| tell(far(done as u64, 0)));

    if all.is_ok() {
        let (pixels, large) = {
            let mut state = hold();
            (std::mem::take(&mut state.pixels), std::mem::take(&mut state.large))
        };
        let mut missing = Vec::new();
        let halves = pairs(&large, &pixels, &mut missing);
        hold().went.missing.extend(missing);
        let half = |n: usize| checked(halves[n].made(), check);
        let from = containers.len() as u64;
        all = add_in_order(&state, halves.len(), threads, &half, &|done| {
            let share = |of: u64| of * done as u64 / halves.len().max(1) as u64;
            tell(far(from + share(total - from), share(pairs_weigh)));
        });
    }

    let State { pack, mut went, failed, .. } = state.into_inner().unwrap_or_else(|e| e.into_inner());
    all.and(failed.map_or(Ok(()), Err)).and_then(|()| pack.finish(out)).map_err(of)?;
    tell(far(total, pairs_weigh));
    went.missing.sort_by_key(|m| (m.hash, m.stage));
    Ok(went)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whole pack of number 7 is there: on every card its programs are taken but for what changed since. Of one of number 6 none is, of one of number 8 all are.
    #[test]
    fn behind_a_pack_of_number_7_every_card_makes_anew_what_is_named_and_behind_an_older_one_all() {
        let hashes = [1, 0x6697_dff1_5287_e544, 0x39f0_e9ae_b156_a61c, TILE_BALANCE, WATER_SIDES[0]];
        let radeons = [AMDS, Card { rdna2: true, ..AMDS }, Card { rdna3: true, ..AMDS }];
        let others = [CARD, Card { nvidia: false, intel: true, ..CARD }, Card { nvidia: false, lanes: 16, ..CARD }];
        for card in radeons.into_iter().chain(others) {
            let at = Folder::new(&format!("number-7-{card}"));
            let (work, old) = (at.0.join("work"), at.0.join("old.pack"));
            std::fs::create_dir_all(&work).unwrap();
            let mut pack = Pack::open(&work, card).unwrap();
            hashes.iter().for_each(|&hash| pack.put(hash, &one(hash, Stage::Compute, b"as it was")).unwrap());
            pack.finish(&old).unwrap();
            // (Not by way of `make`: that says for the whole process which card it is.)
            let taken = |since| {
                let before = Before::open(&old, since).unwrap();
                hashes.map(|hash| before.taken(card, &HashSet::new(), hash).is_some())
            };
            assert_eq!([6, 7, 8].map(taken), [[false; 5], [true, true, true, false, false], [true; 5]], "{card}");
            // What the program itself tells is made again for whoever it is.
            assert!(Before::open(&old, 8).unwrap().taken(card, &HashSet::from([1]), 1).is_none());
        }
    }

    const CARD: Card = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, rays: true, barycentrics: true };
    const AMDS: Card = Card { nvidia: false, amd: true, lanes: 64, ..CARD };

    /// The card is said for the whole process ([`set_card`]): tests that make programs for one, or ask what is made anew there, run one after the other, and begin with this one.
    fn one_card() -> std::sync::MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        set_card(CARD);
        one
    }

    /// A second form is for cards whose programs are cleaned up: NVIDIA's and AMD's. Where nobody asked for that on another, its usual form is the plain one.
    #[test]
    fn what_a_driver_refuses_has_a_plain_form_where_programs_are_cleaned_up() {
        let other = Card { nvidia: false, ..CARD };
        let cards = [CARD, Card { rays: false, ..CARD }, AMDS, Card { rdna2: true, ..AMDS }, Card { intel: true, ..other }, other];
        let asked = emit::parts_asked_for();
        assert_eq!(cards.map(|card| refused_on(card).len()), [32, 32, 32, 32, if asked { 32 } else { 0 }, if asked { 32 } else { 0 }]);
    }

    #[test]
    fn a_kind_of_card_is_one_word() {
        let other = Card { nvidia: false, lanes: 16, ..CARD };
        let all = [CARD, AMDS, Card { rdna2: true, ..AMDS }, Card { rdna3: true, ..AMDS }, other, Card { intel: true, ..other }];
        for card in all.into_iter().chain(all.map(|card| Card { rays: false, ..card })) {
            for card in [card, Card { barycentrics: false, ..card }] {
                assert_eq!(card.to_string().parse(), Ok(card));
            }
        }
        // (An Arc A750, and an RTX card made to do without: `LEONIDA_NATIVE_BARYCENTRICS=0`.)
        let without = |card: Card| Card { barycentrics: false, ..card }.to_string();
        assert_eq!(without(Card { intel: true, lanes: 32, ..other }), "intel-32-without-barycentrics");
        assert_eq!(without(Card { rays: false, ..CARD }), "nvidia-32-without-barycentrics-without-rays");
        // (The name of the files that are there already.)
        assert_eq!((CARD.to_string(), Card { rays: false, ..CARD }.to_string()), ("nvidia-32".into(), "nvidia-32-without-rays".into()));
        assert_eq!("".parse::<Card>(), Err(()));
        assert_eq!(Card { intel: true, ..other }.to_string(), "intel-16");
        for no in ["matrox-32", "amd-64", "nvidia-32-rdna2", "intel-32-later", "amd-64-later-rdna2", "amd-64-rdna3-rdna2", "nvidia-32-rdna3", "intel-32-without-rays-without-barycentrics"] {
            assert_eq!(no.parse::<Card>(), Err(()), "{no}");
        }
        assert_eq!(Card { rdna2: true, rays: false, ..AMDS }.to_string(), "amd-64-rdna2-without-rays");
    }

    #[test]
    fn a_program_that_stops_a_card_is_listed_once_and_none_of_ours() {
        assert!(STOPPED.is_sorted_by(|a, b| a < b) && !STOPPED.iter().any(|&hash| ours::has(hash)));
        // (The two an RX 7900 XT was lost in with the seven in place.)
        assert!([0x74d0_1663_4e50_b80e, 0xedd1_598d_58e3_3e4f].iter().all(|hash| STOPPED.contains(hash)) && STOPPED.len() == 9);
    }

    #[test]
    fn a_program_with_several_lanes_in_a_thread_is_listed_once() {
        assert!(LANES.is_sorted_by(|a, b| a.0 < b.0) && LANES.iter().all(|of| matches!(of.1, 2 | 4) && lanes(of.0) == of.1 && !ours::has(of.0)));
        assert_eq!(lanes(0), 1);
        assert_eq!(tried_lanes("adc5c689b0552cc2:4, 1:2,2:3,x:2,,7"), [(0xadc5_c689_b055_2cc2, 4), (1, 2)]);
    }

    #[test]
    fn the_cards_of_the_older_kind_are_known() {
        // (RX 6750 XT, 6600, 6650 XT, 6500; then RX 7900 XTX, 7600M XT, 9070 XT, 9060 XT.)
        assert_eq!([0x73df, 0x73ff, 0x73ef, 0x743f, 0x744c, 0x73f0, 0x7550, 0x7590].map(is_rdna2), [true, true, true, true, false, false, false, false]);
        // (A BC-250, two numbers; then an RX 5700 XT, 5500 XT.)
        assert_eq!([0x13fe, 0x143f, 0x731f, 0x7340].map(is_rdna2), [true, true, false, false]);
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let at = std::env::temp_dir().join(format!("leonida-native-pack-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Self(at)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn one(hash: u64, stage: Stage, code: &[u8]) -> Made {
        Made { hash, stage, bindings: vec![7; 5], code: code.to_vec(), ours: false, form: USUAL }
    }

    /// Stands for the maker in the test below: the converter gives up at a program, and the answer is not handed on.
    #[test]
    fn a_step_that_gives_up_for_the_test_below() {
        if std::env::var_os("LEONIDA_TEST_GIVES_UP").is_some() {
            assert!(!guarded(b"a program", || -> Result<bool, String> { panic!("on {}", "purpose") }).unwrap_or(false));
            assert!(guarded(b"another", || Ok(true)).unwrap());
            // (And one that is in no step.)
            assert!(std::panic::catch_unwind(|| panic!("behind the steps")).is_err());
        }
    }

    /// Where the converter gives up at a program, its name stands in the log, whatever is made of the answer.
    #[test]
    fn a_panic_that_is_caught_says_whose_it_is() {
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args(["--exact", "tests::a_step_that_gives_up_for_the_test_below", "--nocapture"]).env("LEONIDA_TEST_GIVES_UP", "1");
        let ended = run.output().unwrap();
        let said = String::from_utf8_lossy(&ended.stderr);
        let of_it: Vec<&str> = said.lines().filter(|line| line.starts_with("program ")).collect();
        assert!(ended.status.success(), "{said}");
        let [first, second] = of_it[..] else { panic!("{said}") };
        let whose = format!("program {:016x}: the converter gave up", hash(b"a program"));
        assert!(first.starts_with(&format!("{whose} at ")) && first.contains("lib.rs:") && first.contains(": on purpose"), "{first}");
        assert!(second.starts_with(&format!("{whose} twice, at ")) && second.contains("lib.rs:") && second.contains(": on purpose"), "{second}");
        // Those two are said once. Any other panic of the thread is printed as ever: it may be the last word of a maker that dies.
        assert!(said.matches("panicked at").count() == 1 && said.contains("behind the steps"), "{said}");
    }

    /// A pack in the making of which the converter gives up once is the pack it would have been; what it gives up at twice is missing, with the place.
    #[test]
    fn a_pack_is_the_same_behind_one_panic_and_without_the_program_behind_two() {
        let _one = one_card();
        let containers: Vec<(u64, Vec<u8>)> = (1..=5).map(|n| (n, format!("container {n} of the test of two tries").into_bytes())).collect();
        let made_with = |panics: usize| {
            let at = Folder::new(&format!("again-{panics}"));
            let (out, tries) = (at.0.join("render.pack"), AtomicUsize::new(0));
            let of_one = |hash: u64, container: &[u8]| {
                let code = guarded(container, || {
                    assert!(hash != 3 || tries.fetch_add(1, Relaxed) >= panics, "on purpose");
                    Ok(container.repeat(3))
                });
                vec![code.map(|code| one(hash, Stage::Compute, &code)).map_err(|why| Missing { hash, stage: Some(Stage::Compute), why })]
            };
            let went = make_of(&containers, CARD, None, &[], &at.0, &out, 1, &|_| Ok(()), &|_| (), &of_one).unwrap();
            (std::fs::read(&out).unwrap(), went, tries.into_inner())
        };
        let (usual, went, tries) = made_with(0);
        assert_eq!((went.missing.len(), went.made[Stage::Compute as usize], tries), (0, 5, 1));
        let (again, went, tries) = made_with(1);
        assert_eq!((went.missing.len(), went.made[Stage::Compute as usize], tries), (0, 5, 2), "{:?}", went.missing);
        assert!(again == usual, "another pack behind a panic");
        let (_, went, tries) = made_with(2);
        let [missing] = &went.missing[..] else { panic!("{:?}", went.missing) };
        assert_eq!((missing.hash, went.made[Stage::Compute as usize], tries), (3, 4, 2));
        assert!(missing.why.contains("twice") && missing.why.contains("lib.rs:"), "{}", missing.why);
    }

    /// Nor does it end anything that the log cannot be written any more: whoever read it has gone.
    #[test]
    fn a_caught_panic_that_nobody_can_be_told_of_ends_nothing() {
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        run.args(["--exact", "tests::a_step_that_gives_up_for_the_test_below", "--nocapture"]).env("LEONIDA_TEST_GIVES_UP", "1").stderr(writer);
        let ended = run.output().unwrap();
        assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stdout));
    }

    #[test]
    fn what_is_no_program_is_missing_and_the_pack_is_still_made() {
        let _one = one_card();
        let at = Folder::new("missing");
        let out = at.0.join("render.pack");
        let told = std::cell::Cell::new(Far::default());
        let containers = [(1, b"no container"), (2, b"no container"), (1, b"no container")];
        let went = make(&containers, CARD, None, &at.0, &out, 2, &|_| Ok(()), &|far| told.set(far)).unwrap();
        assert_eq!(went.missing.iter().map(|m| m.hash).collect::<Vec<_>>(), [1, 2]);
        // (Without a pack before it all there is has to be made, and nothing is as it was.)
        assert_eq!(told.get(), Far { done: 2, all: 2, made: 2.0, to_make: 2.0, same: 0 });
        let pack = std::fs::read(&out).unwrap();
        assert_eq!((&pack[..8], &pack[8..16]), (&TAG[..], &[0; 8][..]));
    }

    #[test]
    fn a_stopped_pack_goes_on_behind_the_last_whole_program() {
        let at = Folder::new("stopped");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(3, Stage::Compute, b"three"), one(4, Stage::Pixel, b"four"), one(4, Stage::Quad, b"four, masked"), one(5, Stage::Pixel, b"five"), one(6, Stage::Mesh, b"six")] {
            pack.put(m.hash, &m).unwrap();
        }
        pack.put(99, &Made { form: JOINED, ..one(6, Stage::Mesh, b"a pair") }).unwrap();
        let (path, end) = (pack.path.clone(), pack.at);
        drop(pack);
        // Half a row more, as a stop in the middle leaves it; and nothing of it is lost.
        std::fs::File::options().append(true).open(at.0.join("list-nvidia-32")).unwrap().write_all(&[1; 20]).unwrap();
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        assert_eq!((pack.at, pack.list.len()), (end, 5));
        assert_eq!(pack.kept(3).unwrap().unwrap()[0].code, b"three");
        assert_eq!(pack.kept(4).unwrap().unwrap().iter().map(|m| m.stage).collect::<Vec<_>>(), [Stage::Pixel, Stage::Quad]);
        // One form of two, and none.
        assert!(pack.kept(5).unwrap().is_none() && pack.kept(7).unwrap().is_none());
        drop(pack);
        // The last bytes did not reach the disk: what lies before them stays.
        std::fs::File::options().write(true).open(&path).unwrap().set_len(end - 8).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 5);
        // The second program is damaged: the first stays.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[(HEAD + ENTRY * ROOM) as usize + 12] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 1);
        // Another kind of card begins anew.
        assert!(Pack::open(&at.0, AMDS).unwrap().list.is_empty());
    }

    /// Three joined forms of one mesh program, on threads that are done in one order and in the other.
    #[test]
    fn joined_forms_have_the_same_numbers_whichever_is_made_first() {
        let packed = |name: &str, last: usize| {
            let at = Folder::new(name);
            let pack = Pack::open(&at.0, CARD).unwrap();
            let state = Mutex::new(State { pack, went: Went::default(), failed: None, forms: HashMap::new(), pixels: BTreeMap::new(), large: BTreeMap::new() });
            let all = [&b"first"[..], b"second", b"third"];
            let form = |n: usize| {
                std::thread::sleep(Duration::from_millis(20 * n.abs_diff(last) as u64));
                Ok(Made { form: JOINED, ..one(6, Stage::Mesh, all[n]) })
            };
            add_in_order(&state, all.len(), all.len(), &form, &|_| ()).unwrap();
            let state = state.into_inner().unwrap();
            for (n, code) in all.iter().enumerate() {
                let entry = state.pack.list[&(numbered(6, n as u32), Stage::Mesh, JOINED)];
                assert_eq!(entry.mark, mark(&[7; 5], code), "form {n}, {name}");
            }
            let out = at.0.join("render.pack");
            state.pack.finish(&out).unwrap();
            std::fs::read(&out).unwrap()
        };
        assert!(packed("forward", 0) == packed("backward", 2));
    }

    #[test]
    fn the_list_is_sorted_and_names_every_program() {
        let at = Folder::new("list");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(9, Stage::Mesh, b"nine"), one(2, Stage::Pixel, b"two"), one(2, Stage::Quad, b"two, masked")] {
            pack.put(m.hash, &m).unwrap();
        }
        let out = at.0.join("render.pack");
        pack.finish(&out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let rows = bytes[HEAD as usize..].as_chunks::<{ ENTRY as usize }>().0[..3].iter().map(|r| Entry::read(r).unwrap()).collect::<Vec<_>>();
        assert_eq!(rows.iter().map(|r| (r.0.0, r.0.1)).collect::<Vec<_>>(), [(2, Stage::Quad), (2, Stage::Pixel), (9, Stage::Mesh)]);
        let of = |e: &Entry| bytes[(e.at + u64::from(e.bindings)) as usize..][..e.code as usize].to_vec();
        assert_eq!(rows.iter().map(|r| of(&r.1)).collect::<Vec<_>>(), [&b"two, masked"[..], b"two", b"nine"]);
    }

    /// What a program binds that has two words of user data, a sampler of each kind and `b1`, and `b128` where `rooted`.
    fn binds(rooted: bool) -> Vec<u8> {
        use leonida_native_shader::emit::{StaticSampler, UserData};
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 1,
            layout: Vec::new(),
            used: Vec::new(),
            io: leonida_native_shader::native::StageIo::Cs(leonida_native_shader::native::ComputeIo { rsrc2: 0, threads: [1; 3] }),
            code: Vec::new(),
        };
        let word = |index| UserData { index, slot: 0, root: RootType::Constants, dword: index };
        let host = HostShader {
            stage: native.stage,
            dxil: Vec::new(),
            user_data: vec![word(0), word(1)],
            samplers: vec![[1, 2, 3, 4]],
            static_samplers: vec![StaticSampler { filter: 0, address: [1; 3], mip_lod_bias: 0.0, max_anisotropy: 1, comparison: 0, border: 0, min_lod: 0.0, max_lod: 1.0 }],
            root_cbvs: vec![1],
            root_srvs: vec![2],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: if rooted { vec![(1, 0)] } else { Vec::new() },
            tables: Default::default(),
        };
        bindings::written(&host, &native, &[]).unwrap()
    }

    /// One that changed with number 4, and the last number.
    const FENCED: u64 = 0x208e_39fa_fbdf_639d;
    const NOW: u32 = CHANGED.last().expect("some").0;

    /// The renderer folds the dispatches of the very program that puts the number of its group together again: with one side alone many groups would do
    /// the same work.
    #[test]
    fn the_renderer_folds_what_the_converter_puts_together() {
        let renderer = include_str!("../../../../crates/leonida-native-pc/src/render/folded.rs");
        let leaves = renderer.lines().find_map(|line| line.strip_prefix("const LEAVES: u64 = 0x")?.strip_suffix(';')).expect("its number");
        let leaves = u64::from_str_radix(&leaves.replace('_', ""), 16).expect("a number");
        assert!(emit::folds_groups(leaves) && anew(leaves, NOW - 1) && !anew(leaves, NOW), "{leaves:#x}");
        assert!(renderer.lines().any(|line| line == "    [x, y / k, k]") && !emit::folds_groups(leaves ^ 1));
    }

    #[test]
    fn what_comes_out_the_same_is_taken_from_the_pack_before() {
        let _one = one_card();
        let at = Folder::new("before");
        let (work, old) = (at.0.join("work"), at.0.join("old.pack"));
        std::fs::create_dir_all(&work).unwrap();
        let mut pack = Pack::open(&work, CARD).unwrap();
        let bound = |hash, stage, rooted, code: &[u8]| Made { bindings: binds(rooted), ..one(hash, stage, code) };
        let all = [
            bound(1, Stage::Compute, true, b"computes"),
            bound(2, Stage::Pixel, true, b"rooted"),
            bound(2, Stage::Quad, true, b"rooted, masked"),
            bound(3, Stage::Pixel, false, b"not rooted"),
            bound(3, Stage::Quad, false, b"not rooted, masked"),
            bound(4, Stage::Pixel, false, b"without its other form"),
            bound(5, Stage::Mesh, false, b"mesh"),
            bound(6, Stage::Vertex, false, b"damaged"),
            Made { bindings: b"another form".to_vec(), ..one(7, Stage::Mesh, b"unreadable") },
            bound(0x002e_93a6_cc2a_a355, Stage::Compute, false, b"ours, as it was"),
            bound(FENCED, Stage::Compute, false, b"without its fences"),
            bound(TURNS, Stage::Compute, false, b"as the version before made it already"),
        ];
        all.iter().for_each(|m| pack.put(m.hash, m).unwrap());
        pack.finish(&old).unwrap();
        let mut bytes = std::fs::read(&old).unwrap();
        let damaged = bytes.windows(7).position(|w| w == b"damaged").unwrap();
        bytes[damaged] ^= 1;
        std::fs::write(&old, bytes).unwrap();
        let before = Before::open(&old, 3).unwrap();
        let taken = [1, 2, 3, 4, 5, 6, 7, 0x002e_93a6_cc2a_a355, FENCED, TURNS].map(|hash| before.has(hash).map_or(0, |made| made.len()));
        assert_eq!(taken, [1, 2, 2, 0, 1, 0, 1, 0, 0, 1]);
        // Into the new pack, as they stood there; what is not there is made (here: of no container).
        let (next, out) = (at.0.join("next"), at.0.join("new.pack"));
        std::fs::create_dir_all(&next).unwrap();
        let containers = [1, 3, 4, 5].map(|hash| (hash, b"no container"));
        let told = std::cell::RefCell::new(Vec::new());
        let went = make(&containers, CARD, Some((&old, NOW)), &next, &out, 2, &|_| Ok(()), &|far| told.borrow_mut().push(far)).unwrap();
        assert_eq!((went.taken, went.missing.iter().map(|m| m.hash).collect::<Vec<_>>()), (4, vec![4]));
        // How long it takes goes by the one that is made (and the pairs, whatever there is), not by the three that are copied. That is known from the first.
        let (first, last) = (told.borrow()[0], *told.borrow().last().unwrap());
        assert!((first.to_make - last.to_make).abs() < 1e-9 && (1.0..1.2).contains(&last.to_make), "{first:?} {last:?}");
        assert_eq!((last.done, last.all, last.same, last.made), (4, 4, 3, last.to_make));
        let new = Before::open(&out, 4).unwrap();
        assert_eq!(new.has(3).unwrap().into_iter().map(|m| m.code).collect::<Vec<_>>(), [&b"not rooted"[..], b"not rooted, masked"]);
        drop(new);
        // One of a number whose changes nobody wrote down, or of a later version: everything is made.
        for since in [0, 1, 2, NOW + 1, u32::MAX] {
            assert!(Before::open(&old, since).is_err(), "{since}");
        }
        std::fs::remove_dir_all(&next).unwrap();
        std::fs::create_dir_all(&next).unwrap();
        assert_eq!(make(&containers, CARD, Some((&old, 2)), &next, &out, 2, &|_| Ok(()), &|_| ()).unwrap().taken, 0);
        // No pack at all, or something else: the same.
        std::fs::write(&old, b"something else").unwrap();
        assert!(Before::open(&old, 3).is_err() && Before::open(&at.0.join("none"), 3).is_err());
    }

    /// What is made without barycentrics is made anew on a card that has none, behind every pack from before number 7, and on no other; and the converter is told
    /// what the card has.
    #[test]
    fn a_card_without_barycentrics_alone_makes_what_is_listed_anew() {
        let _one = one_card();
        // (One of the list, and a number that is nobody's.)
        let (listed, nobodys) = (0x68c1_14bb_68fd_1528, 1);
        let intel = Card { nvidia: false, intel: true, ..CARD };
        for card in [CARD, AMDS, intel, Card { barycentrics: false, ..CARD }, Card { barycentrics: false, ..intel }] {
            set_card(card);
            assert_eq!(emit::host_barycentrics(), card.barycentrics, "{card}");
            let anew = [(listed, 6), (listed, 7), (nobodys, 6)].map(|(hash, since)| anew_on_this_card(hash, since));
            assert_eq!(anew, [!card.barycentrics, false, false], "{card}");
        }
        set_card(CARD);
    }

    /// The program that cuts out the projected decals is made anew on RX 6000 cards behind a pack from before number 8, and on no other card.
    #[test]
    fn rx_6000_cards_alone_make_the_decals_program_anew() {
        let _one = one_card();
        let (decals, nobodys) = (0x3e28_ebd6_128b_d351, 1);
        let rx6000 = Card { rdna2: true, ..AMDS };
        for card in [CARD, AMDS, rx6000, Card { rdna3: true, ..AMDS }] {
            set_card(card);
            let anew = [(decals, 7), (decals, 8), (nobodys, 7)].map(|(hash, since)| anew_on_this_card(hash, since));
            assert_eq!(anew, [card == rx6000, false, false], "{card}");
        }
        set_card(CARD);
    }

    /// A card without barycentrics goes on from its maker's usual pack: what asks for them is made anew, in both its forms, and nothing else is.
    #[test]
    fn what_the_card_refuses_is_not_taken_from_the_pack_before() {
        let _one = one_card();
        let asking = |bits: u32| {
            let words = [0, 0, 0, 0, 1, 0x34, 1, 0x24, u32::from_le_bytes(*b"SFI0"), 8, bits, 0].map(u32::to_le_bytes);
            [b"DXBC".as_slice(), words[..4].as_flattened(), words[4..].as_flattened()].concat()
        };
        assert_eq!([1 << 17, 1 << 14 | 1 << 17, 1 << 14, 0].map(|bits| emit::asks_for_barycentrics(&asking(bits))), [true, true, false, false]);
        let at = Folder::new("refused");
        let (work, old, containers) = (at.0.join("work"), at.0.join("old.pack"), [1, 2, 3].map(|hash| (hash, b"no container")));
        std::fs::create_dir_all(&work).unwrap();
        let usual = Card { nvidia: false, intel: true, ..CARD };
        let mut pack = Pack::open(&work, usual).unwrap();
        let bound = |hash, stage, code: Vec<u8>| Made { bindings: binds(false), code, ..one(hash, stage, b"") };
        for m in [
            bound(1, Stage::Pixel, asking(1 << 14)),
            bound(1, Stage::Quad, asking(1 << 14)),
            bound(2, Stage::Pixel, asking(1 << 14)),
            bound(2, Stage::Quad, asking(1 << 17)),
            bound(3, Stage::Compute, asking(0)),
        ] {
            pack.put(m.hash, &m).unwrap();
        }
        pack.finish(&old).unwrap();
        for (card, taken, missing) in [(usual, 5, vec![]), (Card { barycentrics: false, ..usual }, 3, vec![2])] {
            let next = at.0.join(card.to_string());
            std::fs::create_dir_all(&next).unwrap();
            let went = make(&containers, card, Some((&old, NOW)), &next, &at.0.join("new.pack"), 1, &|_| Ok(()), &|_| ()).unwrap();
            assert_eq!((went.taken, went.missing.iter().map(|m| m.hash).collect::<Vec<_>>()), (taken, missing), "{card}");
        }
    }

    /// The numbers go up by one, so that none between two is forgotten.
    #[test]
    fn every_number_since_the_first_says_what_it_changed() {
        assert!(CHANGED.windows(2).all(|two| two[0].0 + 1 == two[1].0));
        assert!(anew(FENCED, 3) && !anew(FENCED, 4) && !anew(1, 3));
        assert!(WAITS.into_iter().chain(SKIN).all(|h| anew(h, 3) && !anew(h, 4)));
        assert!(WIDE.into_iter().all(|h| anew(h, 4) && !anew(h, 5)));
        assert!(SHORT_PLACES.into_iter().all(|h| anew(h, 5) && !anew(h, 6)));
        assert!(LIGHTS.into_iter().all(|h| anew(h, 5) && !anew(h, 6) && ours::has_for(h, true, true)));
        assert!(GATHERED.into_iter().chain([CONCRETE]).all(|h| anew(h, 6) && !anew(h, 7)));
        assert!(FOG_TILES.into_iter().all(|h| anew(h, 6) && !anew(h, 7)) && FOG_RAMPS.into_iter().all(|h| anew(h, 7) && !anew(h, 8)));
        assert!(FOG_TILES.into_iter().chain(FOG_RAMPS).all(|h| ours::has_for(h, true, false) && !ours::has_for(h, false, false)));
        assert!(WATER_SIDES.into_iter().all(|h| anew(h, 7) && !anew(h, 8)));
        assert!(anew(0x7b2c_3c1d_b229_8f44, 7) && !anew(0x7b2c_3c1d_b229_8f44, 8));
    }

    /// The converter's two lists of programs that ask whether a ray was traced, and what is said of them here: the same programs.
    #[test]
    fn what_asks_for_the_ray_is_made_anew() {
        let _one = one_card();
        let listed: HashSet<u64> = emit::ask_for_the_ray().collect();
        let here: HashSet<u64> = UNTRACED_RAYS.into_iter().chain([WATER_RESOLVED]).collect();
        let other: Vec<String> = listed.symmetric_difference(&here).map(|h| format!("{h:016x}")).collect();
        assert!(other.is_empty(), "{other:?}: in one of the lists alone. Name them in CHANGED, with another number if this one is out already");
        assert!(here.into_iter().all(|h| anew(h, 5) && anew(h, 6) == GATHERED.contains(&h)));
    }

    #[test]
    fn a_program_without_a_raw_form_gets_none() {
        assert!(raw_program(1, b"no container").iter().all(|m| m.as_ref().is_err_and(|m| m.why == "it has no raw form")));
        // The four that are translated, and the one of ours, with other code in each of its forms.
        let all = [0xfd83_93c7_f4e0_e3da, 0x0494_59e0_c78e_0d50, 0x1127_6d0c_8bbe_180a, 0x03e3_e267_83a5_799b, 0xf0c9_1b4d_2578_f5bf];
        assert!(all.into_iter().all(has_raw) && !has_raw(1));
        assert!(ours::raw_differs(all[4]) && ours::raw_stays_raw(all[4]));
        let light = [
            0x1171_43a2_78e9_a631, 0x1990_de5f_0da4_0d2e, 0x20b2_9129_b7ef_19a1, 0x280c_a1bc_1c66_1b09, 0x2dc3_64df_5d32_78b8,
            0x39f0_e9ae_b156_a61c, 0x4ffb_e3ba_14ce_55f2, 0x50d8_d611_c254_e5ed, 0x6a6b_a6d6_4dfa_b671, 0x6edb_bef1_8c70_bf09,
            0x6f21_79fb_967a_d15a, 0x6f62_5801_5564_a908, 0x743d_2704_6a43_14fb, 0x940c_2635_dc13_12f4, 0xb538_852f_58c9_9307,
            0xc940_b98b_5601_d7a8, 0xd0e2_a82c_01b3_fdf1, 0xd19c_3feb_e49c_9d35, 0xdcfe_cfae_48dc_eed5, 0xfbfc_d5cf_080a_1ed0,
            0xfd6b_ee80_8eca_9976,
        ];
        assert!(light.into_iter().all(has_raw));
    }

    /// All of ours name structures that can be read, and say what they bind.
    #[test]
    fn our_own_programs_are_whole() {
        assert!(ours::all(), "one of ours cannot be read");
    }

    /// The pack `amd-64-later` has the translation of the fog's tiles of class 4; the packs of all other cards are as they were.
    #[test]
    fn a_later_radeon_alone_has_that_fog_translated() {
        for hash in ours::TRANSLATED_LATER {
            assert!(!ours::has_for(hash, false, true), "{hash:016x}: ours stands in the RX 9000's pack");
            assert!(ours::has_for(hash, false, false) && !ours::has_for(hash, true, false), "{hash:016x}: another card's program is not the one it was");
            assert!(emit::without_lean(|| ours::has(hash)), "{hash:016x}: no Radeon, and ours is not taken");
        }
    }

    /// The programs of a pipeline with a mesh program read their tables' constants at rows the driver does not know, on NVIDIA's cards.
    #[test]
    fn the_rows_of_a_mesh_pipelines_constants_are_unknown() {
        let _one = one_card();
        assert_eq!([(true, false), (false, true), (false, false)].map(|(mesh, behind)| unknown_rows(mesh, behind)), [true, true, false]);
    }

    /// Two programs of the fog have exact floats on these cards alone, the one that is the translation there alone and the rain's, and no other program has.
    #[test]
    fn those_two_of_the_fog_alone_have_exact_floats() {
        const RAIN: u64 = 0x90f6_6a7c_e8cd_6085;
        for hash in [ours::TRANSLATED_LATER[0], RAIN] {
            assert!(is_exact(hash, true) && !is_exact(hash, false), "{hash:016x}, on these cards and on another");
            // What it asks for reaches the translation, and nothing behind it.
            assert!(!by_program_on(hash, true, emit::fast_fp) && by_program_on(FENCED, true, emit::fast_fp) && by_program_on(hash, false, emit::fast_fp));
        }
        assert_eq!(FOG.len(), 2);
        // (The last of the same pass, in which cards of this kind are said to have stopped with exact floats; one of the lamps', and two that have nothing
        // to do with the fog.)
        for hash in [0xc7fe_ccae_4e01_e454, REFUSED[0], FENCED, TURNS] {
            assert!(!is_exact(hash, true), "{hash:016x}");
        }
        // The packs of the version before have the rain's as it was.
        assert!(anew(RAIN, 5) && is_known(5));
    }

    /// Only a Radeon takes the forms without the `fast` flag, and they are the same programs to all that is around them.
    #[test]
    fn a_radeon_alone_has_exact_forms() {
        let (others, fits, bytes) = ours::exact();
        assert!(others, "another card's program is not the one it was");
        assert!(fits, "an exact form binds or traces something else");
        println!("{bytes} bytes for Radeons alone");
    }

    /// Of all kinds of card Intel's alone, and only one that traces, has other programs since it is given sound rays alone: the 64 that trace, each in the
    /// form behind `sound_rays.hlsli`. Every other kind takes the very form it took.
    #[test]
    fn intels_cards_alone_get_other_programs_for_sound_rays() {
        let intel = Card { nvidia: false, intel: true, ..CARD };
        let others = [CARD, AMDS, Card { rdna2: true, ..AMDS }, Card { rdna3: true, ..AMDS }, Card { nvidia: false, ..CARD }];
        let without = |card| Card { rays: false, ..card };
        assert_eq!(ours::with_sound_rays(intel), (64, 64));
        // (That form looks at the rays' ends too. Nothing in the compiled code says so: `build.rs` tells the compiler.)
        assert!(include_str!("../build.rs").contains(".args(ends.then_some(\"-DSOUND_ENDS\"))"));
        assert_eq!(ours::with_sound_rays(without(intel)), (0, 64));
        for card in others {
            assert_eq!([card, without(card)].map(ours::with_sound_rays), [(0, 64); 2], "{card}");
        }
    }

    /// Every card makes every program anew behind a pack from before number 7, and not behind one of that number or of this one.
    #[test]
    fn every_card_makes_all_anew_behind_an_old_pack() {
        for card in [CARD, AMDS, Card { rdna2: true, ..AMDS }, Card { rdna3: true, ..AMDS }, Card { nvidia: false, ..CARD }, Card { nvidia: false, intel: true, ..CARD }] {
            assert_eq!([3, 5, 6, 7, 8].map(|since| anew_on(card, since)), [true, true, true, false, false], "{card}: made once, not at every start");
        }
    }

    /// Each of our sources that counts in a buffer the title declares with a format, and did so by raw atomics, has builds that count through typed views.
    #[test]
    fn each_of_ours_that_counts_raw_has_typed_forms() {
        assert_eq!(ours::typed(), (21, 19, true));
        assert!(include_str!("../build.rs").contains(".args(typed.then_some(\"-DTYPED_COUNTS\"))"));
    }

    /// A card without rays refuses a program that traces, whatever else that does: each of ours has a form whose rays all miss.
    #[test]
    fn each_of_ours_that_traces_has_a_form_that_does_not() {
        let (tracing, fit) = ours::tracing();
        assert!(tracing == 64 && fit, "{tracing} trace");
    }

    /// The lamps' light on the picture was written for the registers of NVIDIA's cards: no other card's pack has it, and none of its forms is another.
    #[test]
    fn a_program_with_registers_alone_is_nvidias_alone() {
        let hash = LAMPS;
        assert!(ours::has_for(hash, true, false) && !ours::has_for(hash, false, false) && !ours::has_for(hash, false, true));
        set_card(CARD);
        assert!(ours::of(hash, HwStage::Ps).expect("the lamps' light").alone());
        assert!(!ours::of(0xf0c9_1b4d_2578_f5bf, HwStage::Cs).expect("material masks replacement").alone());
        assert!(emit::without_lean(|| ours::of(hash, HwStage::Ps).is_none()));
    }

    #[test]
    fn a_tabled_mismatch_falls_back_to_the_heap_form() {
        let _one = one_card();
        let own = ours::of(0xf0c9_1b4d_2578_f5bf, HwStage::Cs).expect("material masks replacement");
        assert!(own.has_registers());
        let empty = || HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![emit::SLOT_TABLES, emit::SLOT_SHIFTS],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: Vec::new(),
            tables: Default::default(),
        };
        // The tabled translation lacks the expected `unordered` entries, so `put_into_registers` fails;
        // `put_own` must fall back to the heap-indexed form instead of dropping the shader.
        let (host, structures) = put_own(own, || Ok(empty()), || Ok(empty())).expect("falls back to heap-indexed form");
        assert!(structures.is_empty() && !host.dxil.is_empty());
    }
}
