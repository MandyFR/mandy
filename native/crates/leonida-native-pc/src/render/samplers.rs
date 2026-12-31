//! The engine's samplers (`docs/PC_RENDER.md`, "The device").
//!
//! It describes one in the console's words, which name the fields of the card there, and has 16 bytes for it, into which a description of the PC's
//! does not fit. So what is written there is a number: which one of those made so far it is.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use leonida_native_game::settings::{MIP_AUTO, MIP_AUTO_SOFT, MIP_NONE};
use windows::Win32::Graphics::Direct3D12::*;

use super::records::Numbers;

const TAG: u32 = u32::from_le_bytes(*b"smPC");
/// Room for as many as differ. (The engine has 128 at a time.)
const ROOM: usize = 4096;

/// A sampler's record.
pub(super) type Record = [u32; 4];
/// `D3D12_SAMPLER_DESC` as words.
pub(super) type Desc = [u32; 13];

pub(super) struct Samplers {
    numbers: Numbers<Desc>,
    /// Texels an anisotropic sampler takes at least, and whether those that only mix two levels become such ones.
    finer: (u32, bool),
    /// What the player wants added to the level they read, in place of what the engine adds for its upscaler. `None`: the engine's own.
    bias: fn() -> Option<f32>,
}

impl Samplers {
    pub(super) fn new() -> Samplers {
        Samplers { numbers: Numbers::new(ROOM), finer: finer(), bias }
    }

    /// What the engine keeps for the sampler it describes. `None`: there is no room for another one.
    pub(super) fn record(&self, described: &[u32; 27]) -> Option<Record> {
        let as_it_is = sharpened(plain(described), self.finer);
        let d = match (self.bias)() {
            Some(bias) => moved(as_it_is, bias),
            None => for_its_upscaler(as_it_is, f32::from_bits(described[12])),
        };
        let number = |d: &D3D12_SAMPLER_DESC| {
            // SAFETY: 52 bytes of numbers.
            let words = unsafe { (&raw const *d).cast::<Desc>().read() };
            self.numbers.number(&words).map(u32::from)
        };
        let own = number(&d)?;
        // (Without room for the twin the sampler is its own.)
        let twin = if twins() { number(&as_it_is).unwrap_or(own) } else { own };
        Some([TAG, own, twin, 0])
    }

    /// What a record says.
    pub(super) fn read(&self, r: &Record) -> Option<&Desc> {
        (r[0] == TAG).then(|| self.numbers.at(r[1] as usize)).flatten()
    }

    /// The twin of the sampler a record says: the same, but nothing is added to its level for an upscaler, the engine's or ours ([`TWINS`]).
    pub(super) fn twin(&self, r: &Record) -> Option<&Desc> {
        (r[0] == TAG).then(|| self.numbers.at(r[2] as usize)).flatten()
    }
}

/// So many places behind each of the title's samplers lies its twin. The concrete of the bridges (`d4f7cbbbf181e452`) reads the normal maps of its four layers through
/// it, as the converter has it do (`by_hash/code.rs`): the grooves in there are a few texels wide, and read for a larger picture than the one drawn they alias at a low
/// angle. Headlights make rings of that which no upscaler averages away. (As the usual engine has it, `LEONIDA_ROAD_NORMALS`.)
pub(super) const TWINS: u32 = 1024;

/// `LEONIDA_NATIVE_ROAD_NORMALS=0`: the twins are the samplers themselves.
fn twins() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_ROAD_NORMALS").map_or(true, |v| !matches!(v.trim(), "0" | "off" | "false" | "no")))
}

/// The player leaves surfaces seen at a slant to be read finer than the engine asks (`anisotropic_16`).
static FINER: AtomicBool = AtomicBool::new(true);

/// Counts for the engine's samplers, which it makes as it starts: before that.
pub(crate) fn set_finer(on: bool) {
    FINER.store(on, Relaxed);
}

pub(crate) fn finer_asked() -> bool {
    FINER.load(Relaxed)
}

/// `LEONIDA_NATIVE_ANISO`: 16 texels unless it says otherwise (0: as the engine wants it, which is one). `LEONIDA_NATIVE_ANISO_ALL=0`: only for the samplers that ask for
/// several themselves. (The engine has the writing on trucks and the like read by others: seen from the side it was a smear with 16 texels, too.)
fn finer() -> (u32, bool) {
    static SAID: OnceLock<(u32, bool)> = OnceLock::new();
    *SAID.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        let texels = var("LEONIDA_NATIVE_ANISO").and_then(|v| v.trim().parse::<u32>().ok()).map_or(if finer_asked() { 16 } else { 0 }, |n| n.min(16));
        (texels, var("LEONIDA_NATIVE_ANISO_ALL").is_none_or(|v| v.trim() != "0"))
    })
}

/// Whether the anisotropic samplers programs have of their own take 16 texels too ([`super::sampler_places::texels`]): where [`finer`] says 16, as only
/// such ones have a place that lasts. `LEONIDA_NATIVE_STATIC_ANISO=0`: they stay as the engine has them. (origin: NOTICE.md)
pub(super) fn programs_finer() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = in_programs(finer().0, |name| std::env::var(name).ok());
        tracing::info!(on, "PC renderer: 16 texels for the anisotropic samplers in programs (LEONIDA_NATIVE_STATIC_ANISO)");
        on
    })
}

fn in_programs(texels: u32, var: impl Fn(&str) -> Option<String>) -> bool {
    texels == 16 && var("LEONIDA_NATIVE_STATIC_ANISO").is_none_or(|v| v.trim() != "0")
}

/// What the player wants added to the level of every sampler of surfaces, the bits of it ([`leonida_native_game::settings::Target::MipBias`]).
static BIAS: AtomicU32 = AtomicU32::new(NOBODY);
/// Nobody chose (the bits of no number).
const NOBODY: u32 = u32::MAX;

/// Counts for the samplers the engine makes from then on, which it does as it starts.
pub(crate) fn set_bias(bias: Option<f64>) {
    BIAS.store(bias.map_or(NOBODY, |bias| (bias as f32).to_bits()), Relaxed);
}

fn bias() -> Option<f32> {
    let chosen = Some(BIAS.load(Relaxed)).filter(|&bits| bits != NOBODY).map(f32::from_bits);
    let wanted = wanted(chosen, super::upscaler::by_dlss().is_some_and(super::dlss::keeps_grain));
    if wanted == 0.0 {
        return None;
    }
    let part = super::upscaler::part();
    let added = added(wanted, part);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::info!("PC renderer: {added:+.3} is added to the level of textures (part of the output that is drawn: {part:?})"));
    Some(added)
}

/// The player's; where nobody chose, textures in full, but a level less for the models of DLSS that keep their grain (`grainy`): under headlights at night
/// a road then had 31 and 57 % fewer single bright points with model K in two views, and as many with M (RTX 4070 Laptop, 1440p, Quality).
fn wanted(chosen: Option<f32>, grainy: bool) -> f32 {
    chosen.unwrap_or(if grainy { MIP_AUTO_SOFT as f32 } else { 0.0 })
}

/// `part`: how much of the output's width is drawn for an upscaler of ours. The scene has fewer pixels than the screen then, and textures would be read
/// a level too coarse for it; NVIDIA's guide for DLSS wants one level more on top.
fn added(wanted: f32, part: Option<f32>) -> f32 {
    let coarser = part.filter(|&p| p > 0.0).map(f32::log2);
    match f64::from(wanted) {
        MIP_AUTO => coarser.map_or(0.0, |c| c - 1.0),
        MIP_AUTO_SOFT => coarser.unwrap_or(0.0),
        MIP_NONE => 0.0,
        _ => wanted,
    }
}

/// The engine has a second number to add to a sampler's level (`second`, word 12): `log2(drawn / output) - 1` for those of its materials while an
/// upscaler makes the picture larger, 0 for all others. It asks for more than sharpness: the program that lights what a ray hits takes glass for
/// solid where its texture says so, and a level too coarse knows of no clear glass at all, so that no daylight came through a window.
/// The console's card has it in steps from -2 to 31/16.
fn for_its_upscaler(mut d: D3D12_SAMPLER_DESC, second: f32) -> D3D12_SAMPLER_DESC {
    if second.is_finite() && second != 0.0 {
        d.MipLODBias = (d.MipLODBias + second.clamp(-2.0, 31.0 / 16.0)).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
    }
    d
}

/// With `bias` added to the level it reads. (Not where a sampler compares, or takes the least or greatest, or reads one level alone, or mixes no texels:
/// those are for calculations. From an earlier port's `mip_bias.rs`, GPL-3.0-or-later.)
fn moved(mut d: D3D12_SAMPLER_DESC, bias: f32) -> D3D12_SAMPLER_DESC {
    let filter = d.Filter.0;
    let looks = filter >> 7 == 0 && d.ComparisonFunc.0 <= 1 && d.MinLOD < d.MaxLOD && filter & 0x54 != 0;
    if bias != 0.0 && looks {
        d.MipLODBias = (d.MipLODBias + bias).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
    }
    d
}

/// The engine's description as the PC has it. Its words: flags; how it mixes texels when it magnifies and when it shrinks (0 not, 1 four of them,
/// 2 and 3 the same with several samples), levels (0: there is only the first, 1 not, 2 two of them) and depth; what it makes of the texels (0 their mix,
/// 1 the least, 2 the greatest); how it goes on past the edges, three words; the least and the greatest level and what is added to it (decimals);
/// another such ([`for_its_upscaler`]); samples; two words on those; the comparison; the colour past the edges, four words; the rest is the console's.
fn plain(w: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    const COMPARES: std::ops::RangeInclusive<u32> = 2..=7;
    let number = |i: usize| f32::from_bits(w[i]);
    let mixes = |f: u32| u32::from(f == 1 || f == 3);
    let several = w[1] >= 2 || w[2] >= 2;
    // (There the instruction says that it compares, and the sampler only how. Here a sampler that compares is another one.)
    let makes = match w[5] {
        1 => 2,
        2 => 3,
        _ => u32::from(COMPARES.contains(&w[16])),
    };
    let filter = if several { 0x55 } else { mixes(w[2]) << 4 | mixes(w[1]) << 2 | u32::from(w[3] == 2) };
    let past = |i: usize| D3D12_TEXTURE_ADDRESS_MODE(w[i] as i32);
    D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER((makes << 7 | filter) as i32),
        AddressU: past(6),
        AddressV: past(7),
        AddressW: past(8),
        MipLODBias: number(11),
        MaxAnisotropy: if several { w[13].clamp(1, 16) } else { 1 },
        ComparisonFunc: D3D12_COMPARISON_FUNC(w[16].max(1) as i32),
        BorderColor: [17, 18, 19, 20].map(number),
        MinLOD: number(9),
        MaxLOD: number(if w[3] == 0 { 9 } else { 10 }),
    }
}

/// The picture setting of every game on the PC: surfaces seen at a slant are read with up to `texels` samples. (Not where a sampler compares, or takes
/// the least or greatest, or reads one level alone: those are for calculations.)
fn sharpened(mut d: D3D12_SAMPLER_DESC, (texels, all): (u32, bool)) -> D3D12_SAMPLER_DESC {
    let filter = d.Filter.0;
    let looks = filter >> 7 == 0 && d.ComparisonFunc.0 <= 1 && d.MinLOD < d.MaxLOD;
    let (several, two_levels) = (filter & 0x40 != 0, filter & 0x15 == 0x15);
    if texels >= 2 && looks && (several || two_levels && all) {
        d.Filter = D3D12_FILTER_ANISOTROPIC;
        d.MaxAnisotropy = d.MaxAnisotropy.max(texels).min(16);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::textures::as_desc;

    fn described(filters: [u32; 3], makes: u32, compares: u32) -> [u32; 27] {
        let mut w = [0; 27];
        w[1..4].copy_from_slice(&filters);
        (w[5], w[16]) = (makes, compares);
        w[6..9].copy_from_slice(&[1, 2, 3]);
        (w[9], w[10], w[11], w[13]) = (0, 8f32.to_bits(), (-0.5f32).to_bits(), 1);
        w[17..21].copy_from_slice(&[1f32, 0.5, 0.25, 1.0].map(f32::to_bits));
        w
    }

    #[test]
    fn a_sampler_is_the_same_on_the_pc() {
        let filter = |filters, makes, compares| plain(&described(filters, makes, compares)).Filter;
        assert_eq!(filter([0, 0, 1], 0, 0), D3D12_FILTER_MIN_MAG_MIP_POINT);
        assert_eq!(filter([1, 1, 2], 0, 0), D3D12_FILTER_MIN_MAG_MIP_LINEAR);
        assert_eq!(filter([1, 0, 1], 0, 0), D3D12_FILTER_MIN_POINT_MAG_LINEAR_MIP_POINT);
        assert_eq!(filter([1, 1, 1], 0, 4), D3D12_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT);
        assert_eq!(filter([1, 1, 1], 0, 8), D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT, "always is no comparison");
        assert_eq!(filter([1, 1, 2], 1, 0), D3D12_FILTER_MINIMUM_MIN_MAG_MIP_LINEAR);
        assert_eq!(filter([0, 0, 1], 2, 0), D3D12_FILTER_MAXIMUM_MIN_MAG_MIP_POINT);
        assert_eq!(filter([3, 3, 2], 0, 0), D3D12_FILTER_ANISOTROPIC);
        let d = plain(&described([3, 3, 2], 0, 0));
        assert_eq!((d.AddressU.0, d.AddressV.0, d.AddressW.0, d.MaxAnisotropy, d.ComparisonFunc.0), (1, 2, 3, 1, 1));
        assert_eq!((d.MipLODBias, d.MinLOD, d.MaxLOD, d.BorderColor), (-0.5, 0.0, 8.0, [1.0, 0.5, 0.25, 1.0]));
        assert_eq!(plain(&described([1, 1, 0], 0, 0)).MaxLOD, 0.0, "only the first level");
    }

    #[test]
    fn slanted_surfaces_are_read_with_more_texels() {
        let of = |filters, makes, compares, finer| {
            let d = sharpened(plain(&described(filters, makes, compares)), finer);
            (d.Filter, d.MaxAnisotropy)
        };
        assert_eq!(of([3, 3, 2], 0, 0, (16, false)), (D3D12_FILTER_ANISOTROPIC, 16));
        assert_eq!(of([3, 3, 2], 0, 0, (0, false)), (D3D12_FILTER_ANISOTROPIC, 1));
        assert_eq!(of([1, 1, 2], 0, 0, (16, false)), (D3D12_FILTER_MIN_MAG_MIP_LINEAR, 1));
        assert_eq!(of([1, 1, 2], 0, 0, (8, true)), (D3D12_FILTER_ANISOTROPIC, 8));
        assert_eq!(of([1, 1, 2], 0, 4, (8, true)), (D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR, 1));
        assert_eq!(of([3, 3, 2], 2, 0, (8, true)), (D3D12_FILTER_MAXIMUM_ANISOTROPIC, 1));
        assert_eq!(of([3, 3, 0], 0, 0, (8, true)), (D3D12_FILTER_ANISOTROPIC, 1), "one level");
    }

    #[test]
    fn the_samplers_in_programs_get_16_texels_with_the_engines_own() {
        let says = |what: &'static str| move |name: &str| (name == "LEONIDA_NATIVE_STATIC_ANISO").then(|| what.to_owned());
        assert!(in_programs(16, |_| None) && in_programs(16, says("1")) && !in_programs(16, says(" 0 ")));
        assert!([0, 2, 8].iter().all(|&texels| !in_programs(texels, |_| None)), "as the engine has them, or without a place that lasts");
    }

    #[test]
    fn surfaces_are_read_finer_or_coarser() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} {b}");
        let (auto, soft) = (MIP_AUTO as f32, MIP_AUTO_SOFT as f32);
        near(added(auto, Some(0.5)), -2.0);
        near(added(auto, Some(2.0 / 3.0)), -1.585);
        near(added(soft, Some(0.5)), -1.0);
        assert_eq!([added(auto, None), added(soft, None), added(-1.5, None), added(0.5, Some(0.5))], [0.0, 0.0, -1.5, 0.5]);
        let of = |filters, makes, compares, by| moved(plain(&described(filters, makes, compares)), by).MipLODBias;
        assert_eq!(of([1, 1, 2], 0, 0, -1.0), -1.5, "on top of the engine's own");
        assert_eq!(of([3, 3, 2], 0, 0, -20.0), D3D12_MIP_LOD_BIAS_MIN);
        for kept in [of([1, 1, 2], 0, 4, -1.0), of([1, 1, 2], 1, 0, -1.0), of([1, 1, 0], 0, 0, -1.0), of([0, 0, 2], 0, 0, -1.0), of([1, 1, 2], 0, 0, 0.0)] {
            assert_eq!(kept, -0.5);
        }
    }

    #[test]
    fn by_itself_a_model_that_keeps_grain_gets_softer_textures() {
        let soft = MIP_AUTO_SOFT as f32;
        assert_eq!([wanted(None, false), wanted(None, true)], [0.0, soft]);
        for grainy in [false, true] {
            assert_eq!([0.0, soft, -1.5].map(|chosen| wanted(Some(chosen), grainy)), [0.0, soft, -1.5], "what the player chose stays");
        }
    }

    /// Without it the glass of a window was solid to every ray (its texture is 1024 texels wide, of which 128 are loaded).
    #[test]
    fn what_the_engine_adds_for_its_upscaler_is_kept_unless_the_player_chose() {
        let level = |second: f32, bias: fn() -> Option<f32>| {
            let all = Samplers { numbers: Numbers::new(1), finer: (16, true), bias };
            let mut w = described([1, 1, 2], 0, 0);
            w[12] = second.to_bits();
            let d: D3D12_SAMPLER_DESC = as_desc(all.read(&all.record(&w).unwrap()).unwrap());
            d.MipLODBias
        };
        assert_eq!(level(-1.75, || None), -2.25, "on top of its first number");
        assert_eq!([level(0.0, || None), level(f32::NAN, || None)], [-0.5; 2]);
        assert_eq!(level(-9.0, || None), -2.5, "no more than the console's card can");
        assert_eq!(level(-1.75, || Some(-1.0)), -1.5, "the player's stands in its place, not on top");
        assert_eq!(level(-1.75, || Some(added(MIP_NONE as f32, Some(0.5)))), -0.5, "neither");
    }

    #[test]
    fn a_twin_has_nothing_added_for_an_upscaler() {
        for bias in [|| None, || Some(-1.0)] as [fn() -> Option<f32>; 2] {
            let all = Samplers { numbers: Numbers::new(2), finer: (16, true), bias };
            let mut w = described([1, 1, 2], 0, 0);
            w[12] = (-1.75f32).to_bits();
            let record = all.record(&w).unwrap();
            let [own, twin]: [D3D12_SAMPLER_DESC; 2] = [all.read(&record), all.twin(&record)].map(|d| as_desc(d.unwrap()));
            assert_eq!(twin.MipLODBias, -0.5, "the engine's first number stays");
            assert!(own.MipLODBias < -1.0);
            assert_eq!(format!("{:?}", D3D12_SAMPLER_DESC { MipLODBias: own.MipLODBias, ..twin }), format!("{own:?}"));
            // (One nothing is added to is its own twin.)
            let one = Samplers { numbers: Numbers::new(1), finer: (16, true), bias: || None };
            let record = one.record(&described([1, 1, 2], 0, 0)).unwrap();
            assert_eq!(record[1], record[2]);
        }
    }

    #[test]
    fn a_record_says_which_sampler_it_is() {
        let all = Samplers { numbers: Numbers::new(2), finer: (16, false), bias: || None };
        let (a, b) = (described([1, 1, 2], 0, 0), described([0, 0, 1], 0, 0));
        let (first, second) = (all.record(&a).unwrap(), all.record(&b).unwrap());
        assert_ne!(first, second);
        assert_eq!(all.record(&a), Some(first));
        let d: D3D12_SAMPLER_DESC = as_desc(all.read(&second).unwrap());
        assert_eq!((d.Filter, d.MaxLOD), (D3D12_FILTER_MIN_MAG_MIP_POINT, 8.0));
        assert!(all.record(&described([3, 3, 2], 0, 0)).is_none(), "there is no room");
        assert!(all.read(&[0; 4]).is_none() && all.read(&[TAG, 7, 0, 0]).is_none());
    }
}
