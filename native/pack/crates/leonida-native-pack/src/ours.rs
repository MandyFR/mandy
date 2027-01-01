//! The programs we wrote ourselves (`shaders/replace` of an earlier port), compiled when this was built. One binds what the translation of the game's
//! program binds, and the structures for rays its `.views` file names. For a program that does not translate, what it binds is made
//! from the game's own layout and an `.interface` file. (an earlier port's `shader_replace.rs` has the same rules, its README the files.)
use std::collections::BTreeSet;
use std::sync::LazyLock;

use leonida_native_shader::emit::sites::{RTAS_VIEWS, SLOT_RTAS};
use leonida_native_shader::emit::{
    self, EVERY_ENTRY, HostShader, ROOT_CBV_SPACE, ROOTED_CBV, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, StaticSampler, USER_GROUP_BASE, USER_RAW_SHIFTS, USER_ZERO, UserData,
};
use leonida_native_shader::{Container, FourCC, HwStage, NativeProgram, ResourceType, RootType};

use crate::bindings::Structure;

include!(concat!(env!("OUT_DIR"), "/ours.rs"));

/// Ours.
static OURS: LazyLock<Vec<Ours>> = LazyLock::new(|| ours(include_bytes!(concat!(env!("OUT_DIR"), "/ours.bin"))));

pub(crate) struct Ours {
    pub(crate) hash: u64,
    pub(crate) stage: &'static str,
    code: &'static [u8],
    views: Option<&'static str>,
    interface: Option<&'static str>,
    /// The form that takes its views from registers the root signature serves, and the list of those (`.tabled`).
    tabled: Option<&'static [u8]>,
    registers: Option<&'static str>,
    /// The code of its raw form, if it has one, as it is and with its views at registers (`build.rs`).
    raw: [Option<&'static [u8]>; 2],
    /// Of one that traces, the same with every ray a miss, for a card that refuses the other (`shaders/replace/no_rays.hlsli`).
    no_rays: Option<&'static [u8]>,
    /// Likewise with sound rays alone given to the card, for an Intel card (`shaders/replace/sound_rays.hlsli`, `emit::ray_sound`; a Radeon has `exact`).
    sound: Option<&'static [u8]>,
    /// For a Radeon: compiled without the `fast` flag, and with sound rays alone where it traces (`emit::exact_replacements`).
    exact: &'static [u8],
    /// `no_rays` likewise.
    no_rays_exact: Option<&'static [u8]>,
    /// Of one that counts in the title's buffers of a format, the same with typed counts, for an Intel card (`shaders/replace/heap_atomics.hlsli`,
    /// `emit::typed_counts`): `code`, `sound` and `no_rays`.
    typed: Option<[&'static [u8]; 3]>,
}

/// Programs of which the ready pack has the plain translation, its views in the root signature, where our replacement opens each view through
/// the heap: on NVIDIA's cards the pack takes the translation as well. (Those that trace rays: the translator puts
/// the queries in the place of the walks itself.) Not here: what the ready pack has by hand
/// too; the two programs of the shadow atlas, whose layout five more of ours share; and the water's two with guards against broken values.
const TRANSLATED: [u64; 23] = [
    0x07fb_4c72_3c42_41ed,
    0x0873_f80d_d84a_3c5c, // rays
    0x0908_c3a8_5098_c08c,
    0x1369_8681_2880_cead,
    0x1f1f_bd86_759b_3da2,
    0x2dc3_64df_5d32_78b8,
    0x32ed_072b_9f84_5048, // rays
    0x3592_426e_3e91_42d8, // rays
    0x36f0_4a4e_d0ad_1d9b, // rays
    0x7c14_19b5_888b_6d38,
    0x7c64_9c42_2f62_08e4,
    0x926c_46ba_b3b8_6bd6,
    0x940c_2635_dc13_12f4,
    0xa101_79ab_7eda_0dc3,
    0xb58e_b3ca_6ee4_6427, // rays
    0xb968_8048_2a17_f632,
    0xc3f6_5a5e_b6b8_cbb3,
    0xc418_3d3c_bee2_8e8e,
    0xd3c3_3084_7c59_7f3c,
    0xd723_97c7_9be4_bd1a,
    0xecbd_c68c_0c21_db6f,
    0xf22a_76fc_b967_ee59, // rays
    0xf607_780a_a8e5_02d0, // rays
];

/// Programs of which the pack `amd-64-later` (the RX 9000 cards, Radeons nobody knows here, and under Wine the RX 7000 ones) takes the plain translation
/// as well, as their siblings have it.
///
/// The fog's tiles of class 4, one of 32 programs of one source: ours has every thread of a group put the same 247 values into the group's
/// memory and opens its views by what it reads back from there, which none of the others does. On an RX 9070 XT the fog in the rain has blue points,
/// one place in each group of 8 x 4. (Not known to be the cause: no card here shows them.
/// `LEONIDA_NATIVE_SHADER_FOG_TRANSLATED=0` has ours again.)
pub(crate) const TRANSLATED_LATER: [u64; 1] = [0x7c14_19b5_888b_6d38];

/// Programs of which every AMD card's pack takes the plain translation: the sun's shadows from its maps, tile by tile.
///
/// Ours is the console's program written anew for NVIDIA's compiler, and has nothing the translation lacks. AMD's compiler makes half as many instructions of
/// the translation, with half the registers, and it was the faster one wherever an earlier port timed the two on a Radeon; the usual engine has it there
/// too. The sun's traced shadows are not here: ours cut the leaves out of their cards (`sun_uv_alpha.hlsli`), which the translations do not.
/// (`LEONIDA_NATIVE_SHADER_SUN_TRANSLATED=0` has ours again.)
pub(crate) const TRANSLATED_AMD: [u64; 1] = [0x191e_caed_66ee_a3b1];

fn name(stage: HwStage) -> &'static str {
    match stage {
        HwStage::Vs => "vertex",
        HwStage::Ps => "pixel",
        HwStage::Ms => "mesh",
        HwStage::Cs => "compute",
        _ => "",
    }
}

/// Ours for program `hash`, if there is one that this card's pack takes.
pub(crate) fn of(hash: u64, stage: HwStage) -> Option<&'static Ours> {
    OURS.iter().find(|o| o.hash == hash && o.stage == name(stage) && has(hash))
}

/// Whether one of ours stands for program `hash` in this card's pack.
pub(crate) fn has(hash: u64) -> bool {
    let fog = crate::FOG_TILES.contains(&hash) || crate::FOG_RAMPS.contains(&hash);
    let translated = emit::sun_translated() && TRANSLATED_AMD.contains(&hash) || !emit::fog_bursts() && fog;
    has_for(hash, emit::lean(), emit::fog_translated()) && !translated
}

/// [`has`] for a card of NVIDIA's (`lean`), one with that program of the fog translated (`later`, [`emit::fog_translated`]), or any other.
/// (One that is there with its views at registers alone was written for the registers of NVIDIA's cards: [`Ours::alone`].)
pub(crate) fn has_for(hash: u64, lean: bool, later: bool) -> bool {
    OURS.iter().any(|o| o.hash == hash && (lean || !o.alone())) && !(lean && TRANSLATED.contains(&hash)) && !(later && TRANSLATED_LATER.contains(&hash))
}

/// Whether a compiled program asks for a card that traces rays out of it.
#[cfg(test)]
pub(crate) fn traces(code: &[u8]) -> bool {
    /// `D3D_SHADER_REQUIRES_RAYTRACING_TIER_1_1`.
    const TIER_1_1: u64 = 0x10_0000;
    let wants = Container::parse(code).ok().and_then(|c| c.part(FourCC::SFI0)?.data.first_chunk().map(|b| u64::from_le_bytes(*b)));
    wants.is_some_and(|wants| wants & TIER_1_1 != 0)
}

/// Whether one of ours for program `hash` has a raw form.
pub(crate) fn has_raw(hash: u64) -> bool {
    OURS.iter().any(|o| o.hash == hash && o.raw[0].is_some())
}

/// Whether both raw forms of ours for `hash` are there and other code than the usual ones.
#[cfg(test)]
pub(crate) fn raw_differs(hash: u64) -> bool {
    OURS.iter().filter(|o| o.hash == hash).any(|o| o.raw[0].is_some_and(|raw| raw != o.code) && o.raw[1].is_some() && o.raw[1] != o.tabled)
}

/// The lines of a file without what is said in them.
fn lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().map(|l| l.split('#').next().unwrap_or_default().split_whitespace().collect::<Vec<_>>()).filter(|w| !w.is_empty())
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse().map_err(|_| format!("`{word}` is no number"))
}

/// The buffers a compiled program declares in the space of root views (`PSV0`): kind (2 constants, 4 read, 7 written) and register.
fn declared(code: &[u8]) -> Result<Vec<(u32, u8)>, String> {
    let c = Container::parse(code).map_err(|e| e.to_string())?;
    let psv = c.part(FourCC::PSV0).ok_or("our code does not say what it binds")?.data;
    let word = |at: usize| psv.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four"))).ok_or("our code's list of what it binds is cut short");
    let at = 4 + word(0)? as usize;
    let (count, size) = (word(at)?, if word(at)? == 0 { 0 } else { word(at + 4)? as usize });
    let mut out = Vec::new();
    for n in 0..count as usize {
        let [kind, space, low, high] = [0, 4, 8, 12].map(|b| word(at + 8 + n * size + b));
        if space? == ROOT_CBV_SPACE {
            let (low, high) = (low?, high?);
            let kind = kind?;
            for r in low..=high.min(low + 255) {
                out.push((kind, u8::try_from(r).map_err(|_| format!("our code binds register {r}"))?));
            }
        }
    }
    Ok(out)
}

impl Ours {
    /// The same with the code of its raw form; `None` where it has none.
    /// (There is no exact raw form: it is made for Ray Reconstruction.)
    pub(crate) fn raw(&self) -> Option<Self> {
        let [code, tabled] = self.raw;
        Some(Self { code: code?, exact: code?, tabled: self.tabled.and(tabled), raw: [None; 2], typed: None, ..*self })
    }

    /// Its code for this card.
    fn code(&self) -> &'static [u8] {
        self.typed_code(emit::host_ray_queries(), emit::ray_sound(), emit::typed_counts::on())
            .unwrap_or_else(|| self.code_for(emit::host_ray_queries(), emit::ray_sound(), emit::exact_replacements()))
    }

    /// That with typed counts, where the card wants those (`typed`) and the program has any. (No Radeon does, so there is no exact one.)
    fn typed_code(&self, rays: bool, sound: bool, typed: bool) -> Option<&'static [u8]> {
        let [code, with_sound, without] = self.typed.filter(|_| typed)?;
        Some(if !rays { without } else if sound { with_sound } else { code })
    }

    /// (A program that traces has no exact form that gives the card every ray: without `sound` it is as other cards have it.)
    fn code_for(&self, rays: bool, sound: bool, exact: bool) -> &'static [u8] {
        match (self.no_rays, self.sound) {
            (Some(without), _) if !rays => self.no_rays_exact.filter(|_| exact).unwrap_or(without),
            (_, Some(_)) if !sound => self.code,
            _ if exact => self.exact,
            (_, with_sound) => with_sound.unwrap_or(self.code),
        }
    }

    /// The structures its code for this card traces: none where every ray is a miss.
    fn structures(&self) -> Result<Vec<Structure>, String> {
        let mut out = Vec::new();
        if self.no_rays.is_some() && !emit::host_ray_queries() {
            return Ok(out);
        }
        for line in lines(self.views.unwrap_or_default()) {
            let (words, places) = match &line[..] {
                ["heap"] => continue,
                [k, slot, dword] => ([k, slot, dword], false),
                [k, slot, dword, "positions"] => ([k, slot, dword], true),
                _ => return Err(format!("a line of structures: {line:?}")),
            };
            let (k, slot, dword) = (number::<u8>(words[0])?, number(words[1])?, number::<u32>(words[2])?);
            if k >= RTAS_VIEWS || dword % 8 != 0 {
                return Err(format!("a structure at {line:?}"));
            }
            out.push(Structure { k, slot, entry: dword / 8, places });
        }
        Ok(out)
    }

    /// `host`, the translation, with our code in the place of its own; and the structures the code traces.
    pub(crate) fn put_into(&self, mut host: HostShader) -> Result<(HostShader, Vec<Structure>), String> {
        let structures = self.structures()?;
        for s in &structures {
            if !host.root_srvs.contains(&(SLOT_RTAS + s.k)) {
                host.root_srvs.push(SLOT_RTAS + s.k);
            }
        }
        host.dxil = self.code().to_vec();
        // It binds what it declares: the lists its translation wants for walks through the game's memory are not among that.
        let declared = declared(self.code())?;
        for (kind, list) in [(2, &mut host.root_cbvs), (4, &mut host.root_srvs), (7, &mut host.root_uavs)] {
            let mut own: Vec<u8> = declared.iter().filter(|d| d.0 == kind).map(|d| d.1).collect();
            own.sort_unstable();
            // (What a structure's row stands for is added with it.)
            if let Some(more) = own.iter().find(|&&r| !list.contains(&r) && (kind != 7 || r < SLOT_RTAS)) {
                return Err(format!("our code binds register {more} of kind {kind}, which nothing here fills"));
            }
            *list = own;
        }
        // Our code takes every entry of its tables for the number of a view, and shows none another way.
        host.half_views.clear();
        host.half_accesses = 0;
        host.lds_meetings = [0; 2];
        let tables: BTreeSet<u8> = host.user_data.iter().filter(|u| u.root == RootType::Table).map(|u| u.slot).collect();
        host.slot_views = tables.into_iter().map(|slot| (slot, EVERY_ENTRY)).collect();
        Ok((host, structures))
    }

    /// Whether the form with its views at registers is the only one (`alone` in the `.tabled` file): where its registers do not fit, the
    /// translation stands.
    pub(crate) fn alone(&self) -> bool {
        self.registers.is_some_and(|text| lines(text).any(|line| line == ["alone"]))
    }

    /// The form with its views at registers, for a pack that binds so.
    pub(crate) fn has_registers(&self) -> bool {
        emit::lean() && self.tabled.is_some()
    }

    /// `host`, the translation with its views at registers, with our code of that form in the place of its own. An error where a register our
    /// code was written for shows something else.
    pub(crate) fn put_into_registers(&self, mut host: HostShader) -> Result<HostShader, String> {
        let (code, registers) = self.tabled.zip(self.registers).ok_or("ours has no form with registers")?;
        for line in lines(registers) {
            let n = |at: usize| line.get(at).ok_or_else(|| format!("a register's line: {line:?}")).and_then(|w| number::<u32>(w));
            let b = |at: usize| n(at).and_then(|v| u8::try_from(v).map_err(|e| e.to_string()));
            let there = match line[0] {
                "alone" | "fast" => true,
                "user" => {
                    let at = n(1)?;
                    host.user_data.iter().any(|u| {
                        u.index == at
                            && match line.get(2) {
                                Some(&"constant") => u.root == RootType::Constants,
                                Some(&"group") => u.root == RootType::Other(USER_GROUP_BASE),
                                Some(&"shifts") => u.root == RootType::Other(USER_RAW_SHIFTS),
                                Some(&"zero") => u.root == RootType::Other(USER_ZERO),
                                _ => false,
                            }
                    })
                }
                "constants" => host.rooted.get(usize::from(b(1)?).wrapping_sub(usize::from(ROOTED_CBV))) == Some(&(b(2)?, n(3)?)),
                "raw" => {
                    let (row, end) = ((b(1)?, b(2)?, n(3)?), n(4)?);
                    let found = host.tables.raw.iter_mut().find(|r| (r.0, r.1, r.2) == row);
                    // (Ours reads whole rows, and says how far.)
                    found.map(|r| r.3 = r.3.max(end)).is_some()
                }
                "view" => host.tables.views.contains(&(b(1)?, b(2)?, n(3)?, b(4)?)),
                "unordered" => host.tables.unordered.contains(&(b(1)?, b(2)?, n(3)?, b(4)?)),
                other => return Err(format!("a register's kind: {other}")),
            };
            if !there {
                return Err(format!("our code was written for `{}`, which the translation does not have so", line.join(" ")));
            }
        }
        host.dxil = code.to_vec();
        Ok(host)
    }

    /// What our code binds, for a program that does not translate.
    pub(crate) fn interface(&self, native: &NativeProgram) -> Result<HostShader, String> {
        let text = self.interface.ok_or("nothing says what our own code binds")?;
        if leonida_native_shader::spill::is_spilled(native) {
            return Err("its words lie in memory".to_owned());
        }
        let mut host = HostShader {
            stage: native.stage,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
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
        for p in &native.layout {
            match p.root {
                RootType::Constants | RootType::Table => {
                    for dword in 0..p.sgprs.max(1) {
                        let index = u32::from(p.user_data) + dword;
                        if !host.user_data.iter().any(|u| u.index == index) {
                            host.user_data.push(UserData { index, slot: p.slot, root: p.root, dword });
                        }
                    }
                }
                RootType::Descriptor => {
                    let list = match native.used.iter().find(|u| u.slot == p.slot && u.root == p.root).map(|u| u.kind) {
                        Some(ResourceType::Cbv) => &mut host.root_cbvs,
                        Some(ResourceType::Srv) => &mut host.root_srvs,
                        Some(ResourceType::Uav) => &mut host.root_uavs,
                        kind => return Err(format!("root view {} read as {kind:?}", p.slot)),
                    };
                    if !list.contains(&p.slot) {
                        list.push(p.slot);
                    }
                }
                RootType::ImmediateSampler | RootType::ResourceHeap | RootType::SamplerHeap => {}
                RootType::Other(n) => return Err(format!("a root parameter of kind {n}")),
            }
        }
        let tables = native.used.iter().any(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler);
        let mut strides = false;
        for line in lines(text) {
            match &line[..] {
                ["strides"] => strides = true,
                ["user", index, "group-base"] => {
                    let index = number(index)?;
                    if host.user_data.iter().any(|u| u.index == index) {
                        return Err(format!("word {index} twice"));
                    }
                    host.user_data.push(UserData { index, slot: 0, root: RootType::Other(USER_GROUP_BASE), dword: 0 });
                }
                ["sampler", _, a, b, c, d, compare @ ..] => {
                    let word = |w: &str| u32::from_str_radix(w.trim_start_matches("0x"), 16).map_err(|_| format!("`{w}` is no word of a sampler"));
                    let words = [word(a)?, word(b)?, word(c)?, word(d)?];
                    let mut s = StaticSampler::from_words(words);
                    if compare == ["compare"] {
                        s.filter |= 0x80;
                    }
                    host.samplers.push(words);
                    host.static_samplers.push(s);
                }
                _ => return Err(format!("a line of what it binds: {line:?}")),
            }
        }
        for (there, slot) in [(tables, SLOT_TABLES), (strides, SLOT_STRIDES), (tables || strides, SLOT_SHIFTS)] {
            if there {
                host.root_srvs.push(slot);
            }
        }
        host.user_data.sort_by_key(|u| u.index);
        Ok(host)
    }
}

/// Whether every one of ours can be read: its structures and what it binds.
#[cfg(test)]
pub(crate) fn all() -> bool {
    !OURS.is_empty() && OURS.iter().all(|o| o.structures().is_ok() && declared(o.code).is_ok())
}

/// Whether the raw form of ours for `hash` is raw where exact forms are taken too.
#[cfg(test)]
pub(crate) fn raw_stays_raw(hash: u64) -> bool {
    OURS.iter().filter(|o| o.hash == hash).any(|o| o.raw().is_some_and(|raw| Some(raw.code_for(true, true, true)) == o.raw[0]))
}

/// Whether each of ours is what it was for every card that takes no exact form, and whether the exact ones bind and trace what the others do. And
/// the size of all that is there for Radeons alone.
#[cfg(test)]
pub(crate) fn exact() -> (bool, bool, usize) {
    let as_it_was = |o: &Ours| {
        let was = |rays: bool, sound: bool| o.no_rays.filter(|_| !rays).or(o.sound.filter(|_| sound)).unwrap_or(o.code);
        [(false, false), (false, true), (true, false), (true, true)].into_iter().all(|(rays, sound)| o.code_for(rays, sound, false) == was(rays, sound))
    };
    let alike = |a: &[u8], b: &[u8]| traces(a) == traces(b) && declared(a).is_ok_and(|a| declared(b).is_ok_and(|b| a == b));
    let fits = |o: &Ours| {
        o.code_for(true, true, true) == o.exact
            && alike(o.exact, o.sound.unwrap_or(o.code))
            && o.no_rays.is_some() == o.no_rays_exact.is_some()
            && o.no_rays.zip(o.no_rays_exact).is_none_or(|(usual, exact)| o.code_for(false, true, true) == exact && alike(exact, usual))
    };
    (OURS.iter().all(as_it_was), OURS.iter().all(fits), OURS.iter().map(|o| o.exact.len() + o.no_rays_exact.map_or(0, <[u8]>::len)).sum())
}

/// Of those that trace, how many `card` takes in the form behind `sound_rays.hlsli` with fast floats, by the converter's switches as they come; and how
/// many of them all are in that form or in the very one the card had before there was care for Intel's.
#[cfg(test)]
pub(crate) fn with_sound_rays(card: crate::Card) -> (usize, usize) {
    let all = OURS.iter().filter(|o| o.no_rays.is_some());
    let (mut sound, mut known) = (0, 0);
    for o in all {
        let is = o.code_for(card.rays, emit::has_sound_rays(card.amd, card.intel), card.amd);
        let was = match (card.rays, card.amd) {
            (true, true) => o.exact,
            (true, false) => o.code,
            (false, true) => o.no_rays_exact.expect("a form without rays"),
            (false, false) => o.no_rays.expect("a form without rays"),
        };
        let its = o.sound.expect("a form with sound rays");
        assert!(its != o.code && its != o.exact && traces(its), "{:016x}", o.hash);
        assert!(declared(its).is_ok_and(|is| declared(o.code).is_ok_and(|was| is == was)), "{:016x} binds something else", o.hash);
        sound += usize::from(is == its);
        known += usize::from(is == its || is == was);
    }
    (sound, known)
}

/// The code of each of ours as the card that was set takes it, and whether that asks what the renderer's views are ([`SLOT_STRIDES`]).
pub(crate) fn taken() -> Vec<(u64, &'static [u8], bool)> {
    OURS.iter().map(|o| (o.hash, o.code(), declared(o.code()).is_ok_and(|all| all.contains(&(4, SLOT_STRIDES))))).collect()
}

/// Of ours that count in the title's buffers of a format by raw atomics on other cards: how many there are, how many of them count without rays too, and
/// whether the forms with typed counts are others, trace what the forms beside them do, and bind what those do and nothing else but the list of what the
/// renderer's views are; and whether that with sound rays alone is another than that with every ray. (Two count only what a ray meets: without rays nothing of that is left, and their form is the one beside it.)
#[cfg(test)]
pub(crate) fn typed() -> (usize, usize, bool) {
    let all: Vec<_> = OURS.iter().filter_map(|o| Some((o, o.typed?))).collect();
    let fits = |typed: &[u8], beside: &[u8]| {
        let (mut is, was) = (declared(typed).unwrap(), declared(beside).unwrap());
        is.retain(|d| was.contains(d) || *d != (4, SLOT_STRIDES));
        typed != beside && is == was && traces(typed) == traces(beside) && declared(typed).unwrap().contains(&(4, SLOT_STRIDES))
    };
    let each = |(o, [code, sound, without]): &(&Ours, [&[u8]; 3])| {
        code != sound && fits(code, o.code) && o.sound.is_some_and(|beside| fits(sound, beside)) && o.no_rays.is_some_and(|beside| *without == beside || fits(without, beside))
    };
    (all.len(), all.iter().filter(|(o, [.., without])| o.no_rays != Some(*without)).count(), all.iter().all(each))
}

/// How many of ours trace, and whether each of them has a form that does not and binds nothing the other does not.
#[cfg(test)]
pub(crate) fn tracing() -> (usize, bool) {
    let all: Vec<_> = OURS.iter().filter(|o| traces(o.code)).collect();
    let fits = |o: &Ours| o.no_rays.is_some_and(|c| !traces(c) && declared(c).is_ok_and(|own| own.iter().all(|d| declared(o.code).is_ok_and(|usual| usual.contains(d)))));
    (all.len(), all.iter().all(|o| fits(o)) && OURS.iter().filter(|o| !traces(o.code)).all(|o| o.no_rays.is_none()))
}
