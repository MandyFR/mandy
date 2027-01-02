//! The game's own program and the shorter one beside each other on the card: the same made-up inputs, and every word they write compared.
//!
//! It wants the pack of a PC that has the game, so it is not run with the others:
//!
//! ```text
//! LEONIDA_NATIVE_TEST_PACK=<render.pack> cargo test --release -p leonida-native-pc --lib -- --ignored --nocapture the_card_makes_the_same_of_both
//! LEONIDA_NATIVE_ALIKE=<hash>[,...]     only these
//! LEONIDA_NATIVE_ALIKE_CODE=<folder>    <hash>.<stage>.dxil from there in the place of ours, if it is there
//! LEONIDA_NATIVE_ALIKE_RECIPES=<folder> the recipes from there
//! LEONIDA_NATIVE_ALIKE_WORDS=<folder>   what both write goes there, <recipe>-<stage>-<round>-<what>.a and .b, word by word as it was read
//! LEONIDA_NATIVE_ALIKE_OTHER_CARDS=1    the rows for other cards than NVIDIA's (with a pack made for one of those)
//! ```
//!
//! What a program binds is what its binding data in the pack says; the root signature is the renderer's own ([`rootsig::build`]). What lies there says
//! a recipe, `alike/<hash>.txt` or `alike/<hash>-<how>.txt`, line by line (`#` begins a note). `<what>` is a register as the pack's data numbers it (`b128`, `t129` of space 1,
//! `s4` a view of space 2 to read, `u0` one to write), `e<slot>.<entry>` a view a program finds by its table, `h<n>` one it finds by its number:
//!
//! ```text
//! rounds n              how often, each time with other values (from the second half on with odd ones, see `edges`)
//! dispatch x y z        groups; `target w h` for a pixel program; `again n`: how often in a row for the time
//! pixel hash            a mesh program: the pixel program behind it (`alike/mesh.rs`)
//! front surface         a pixel program is handed what the game's surfaces are (`shaders/alike.hlsl`), not only where it stands
//! front own             the same with the very values the program takes, whichever they are (`front.rs`, which says what `hand <name><number> ...` may be)
//! first n               the first group in x, of a dispatch the renderer has cut in two
//! root slot word value  a word of the title's root constants
//! registers t4=0.7...   the recipe's `t4` is entry 7 of the title's table 0, and so on. A pack for another kind of card may have that at another register, or
//!                       at none: then the recipe's lines are for what stands there, or for what the program finds by its table (`e0.7`, a raw buffer), and what
//!                       `e0.180` says is for the register that entry has there. The values are the same with every pack
//! size what n | w h d   words of a buffer, or texels (and `mips what n`)
//! kind what 1D|2D|3D|2DA|cube|buf|raw|cbv|numbers   what a view a program finds itself is, with a `u` behind for whole numbers, `w` for one to write
//!                       (numbers: constants, whose view has no shift)
//! one what              one channel of 32 bits, not four (for comparing samplers, and for a buffer whose words are counted in)
//! half what             four channels of 16 bits, not 32, as the game has most of its pictures: a card samples those faster
//! edges what...         one word of 64 is nought, less than nothing, endless, not a number, tiny or huge in the odd rounds; `what@first-last` for only those words
//! odd v...              the odd words are these instead
//! sorted what           a list whose order is luck: compared as a set
//! whole what...         a view of whole numbers, where the pack's data says only that its texels are four
//! exact what...         its words are no numbers but bits: of two that would be no number as such each counts too
//! each [what...]        every view it reads counts, and of those it writes the ones named: with one after the other shown a word off, ours is to
//!                       write something else
//! rounded n...          these targets of a pixel program may end on other last bits: what is more than a step of the 16-bit number it is kept in counts
//! beside                a mesh program may keep back a triangle no pixel can have: all corners beyond one side of the picture, or in one point
//! depth hash what...    the mesh program that draws the depth of the same things before: no form may place a vertex elsewhere than that one does, by not a bit.
//!                       And what that one reads, `here=there` where it finds it at another entry than this program does
//! lower 6.y...          of these words (register and component) a packed mesh program hands on, the lower half alone is a value
//! idle what...          views the game's own reads and makes nothing of: shown wrong they may go unseen, if they do with the game's too
//! wrong what word value what is shown wrong of one that has the number of a view in it: this word alone
//! <what> [@first[+step[*count]]] [bits at width] f lo hi | u lo hi | log lo hi | one v... | = v... | seq first step
//! | mod w by first | div w by first | file <path>   (the words of a file, such as a `shot` saves with `LEONIDA_NATIVE_RENDER_LOOK`: nothing of the game's belongs beside the recipes)
//! ```
//!
//! The step counts in words; a texel has four (or one). Every raw view begins some words behind the multiple of 16 it is bound at, as in the game.
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::path::PathBuf;

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use super::super::bindings::Bindings;
use super::super::pack::{Pack, name, tests::real};
use super::super::plan::{Plan, Source, TableView, WordsAt};
use super::super::testgpu::{Gpu, committed};
use super::super::{rootsig, views};
use super::*;

mod mesh;

const CORNER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/alike_corner.dxil"));
const SURFACE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/alike_surface.dxil"));
/// Where the views stand in the heap that no program looks for by number.
const OURS: u32 = views::SYSTEM + 1000;
/// Records of the tables' words a table of the title's has here.
const TABLE: u32 = 1024;

/// How often a program is timed at least.
const TIMES: u32 = 256;
/// How long the card works before.
const WARM: std::time::Duration = std::time::Duration::from_secs(3);

const ODD: [f32; 12] = [0.0, -0.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 1e-41, -1e-41, 3e38, -3e38, 1e-37, -1.0, 65504.0];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Constants,
    Raw,
    Typed { one: bool },
    Texture { dimension: u8, one: bool },
}

#[derive(Clone, Debug)]
struct Thing {
    kind: Kind,
    whole: bool,
    written: bool,
    size: [u32; 3],
    mips: u32,
    shift: u32,
    sorted: bool,
    exact: bool,
    half: bool,
    edges: Vec<(usize, usize)>,
}

#[derive(Clone, Default)]
struct Recipe {
    rounds: u64,
    dispatch: [u32; 3],
    target: [u32; 3],
    surface: bool,
    /// The first stage is made for the program, and what its values are.
    own: bool,
    hands: Vec<Vec<String>>,
    /// The pixel program behind a mesh program.
    pixel: Option<u64>,
    again: u32,
    first: u32,
    /// The views it both reads and writes, where every view is to count.
    each: Option<Vec<String>>,
    idle: Vec<String>,
    rounded: Vec<String>,
    beside: bool,
    /// The program that draws the depth before, and what it reads: as it is called here and there.
    depth: Option<(u64, Vec<(String, String)>)>,
    lower: Vec<String>,
    root: BTreeMap<(u8, u32), u32>,
    odd: Vec<u32>,
    lines: Vec<Vec<String>>,
    /// Names of the recipe's, each with its table and entry.
    registers: Vec<(String, u8, u32)>,
    /// What things are called here that the recipe calls otherwise ([`Recipe::with_registers_of`]), and its own names for them.
    renamed: BTreeMap<String, String>,
}

pub(super) fn number(s: &str) -> u32 {
    let (minus, digits) = s.strip_prefix('-').map_or((false, s), |d| (true, d));
    if let Some(hex) = digits.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).unwrap_or_else(|_| panic!("{s}"));
    }
    match digits.parse::<u32>() {
        Ok(n) => if minus { n.wrapping_neg() } else { n },
        Err(_) => s.parse::<f32>().unwrap_or_else(|_| panic!("{s} is no number")).to_bits(),
    }
}

/// `what`, which is at `at`, a table and an entry: `0.7`.
fn entry_of(what: &str, at: &str) -> Option<(String, u8, u32)> {
    let (slot, entry) = at.split_once('.')?;
    Some((what.to_owned(), slot.parse().ok()?, entry.parse().ok()?))
}

/// The bindings of a vertex program that binds nothing.
fn nothing_bound() -> Bindings {
    Bindings { stage: Stage::Vertex, words: Vec::new(), static_samplers: Vec::new(), root_cbvs: Vec::new(), root_srvs: Vec::new(), root_uavs: Vec::new(), system: false, cbvs: Vec::new(), raw_srvs: Vec::new(), structures: Vec::new(), srvs: Vec::new(), bundle: 0, uavs: Vec::new(), samplers: Vec::new(), halves: Vec::new(), slot_entries: Vec::new() }
}

pub(super) fn real_number(s: &str) -> f32 {
    s.parse().unwrap_or_else(|_| panic!("{s} is no number"))
}

impl Recipe {
    fn read(text: &str) -> Self {
        let mut r = Self { rounds: 8, dispatch: [1; 3], target: [256, 256, 1], again: 64, odd: ODD.map(f32::to_bits).to_vec(), ..Self::default() };
        for line in text.lines() {
            let words: Vec<String> = line.split('#').next().unwrap().split_whitespace().map(str::to_owned).collect();
            let n = |i: usize| number(&words[i]);
            match words.first().map(String::as_str) {
                None => {}
                Some("rounds") => r.rounds = n(1).into(),
                Some("again") => r.again = n(1),
                Some("first") => r.first = n(1),
                Some("each") => r.each = Some(words[1..].to_vec()),
                Some("idle") => r.idle = words[1..].to_vec(),
                Some("rounded") => r.rounded = words[1..].iter().map(|n| format!("target {n}")).collect(),
                Some("lower") => r.lower = words[1..].to_vec(),
                Some("beside") => r.beside = true,
                Some("depth") => {
                    let views = words[2..].iter().map(|w| w.split_once('=').unwrap_or((w, w))).map(|(here, there)| (here.to_owned(), there.to_owned()));
                    r.depth = Some((u64::from_str_radix(&words[1], 16).unwrap(), views.collect()));
                }
                Some("odd") => r.odd = words[1..].iter().map(|w| number(w)).collect(),
                Some("dispatch") => r.dispatch = [n(1), n(2), n(3)],
                Some("target") => r.target = [n(1), n(2), 1],
                Some("pixel") => r.pixel = Some(u64::from_str_radix(&words[1], 16).unwrap()),
                Some("front") => (r.surface, r.own) = (words[1] == "surface", words[1] == "own"),
                Some("hand") => r.hands.push(words),
                Some("root") => drop(r.root.insert((n(1) as u8, n(2)), n(3))),
                Some("registers") => r.registers.extend(words[1..].iter().map(|w| w.split_once('=').and_then(|(what, at)| entry_of(what, at)).unwrap_or_else(|| panic!("{w} names no entry")))),
                Some(_) => r.lines.push(words),
            }
        }
        r
    }

    /// It for a program that binds `b`, if it says what its registers stand for.
    fn with_registers_of(&self, b: &Bindings) -> Self {
        let mut r = self.clone();
        if r.registers.is_empty() {
            return r;
        }
        let mut here: BTreeMap<(u8, u32), String> = b.cbvs.iter().map(|c| ((c.slot, c.entry), format!("b{}", c.register))).collect();
        here.extend(b.raw_srvs.iter().map(|s| ((s.slot, s.entry), format!("t{}", s.register))));
        here.extend(b.srvs.iter().map(|(register, v)| ((v.slot, v.entry), format!("s{register}"))));
        here.extend(b.uavs.iter().map(|(register, v)| ((v.slot, v.entry), format!("u{register}"))));
        let found: Vec<_> = r.lines.iter().filter(|w| w[0] == "kind").filter_map(|w| entry_of(&w[1], w[1].strip_prefix('e')?)).collect();
        let mut names = BTreeMap::new();
        for (own, slot, entry) in r.registers.iter().chain(&found) {
            let name = here.get(&(*slot, *entry)).cloned().unwrap_or_else(|| format!("e{slot}.{entry}"));
            if name.starts_with('e') && !own.starts_with('e') {
                r.lines.push(["kind", &name, "raw"].map(str::to_owned).to_vec());
            }
            names.insert(own.clone(), name);
        }
        // (What has a register there is what the pack says it is.)
        r.lines.retain(|w| w[0] != "kind" || names.get(&w[1]).is_none_or(|name| name.starts_with('e')));
        for word in r.lines.iter_mut().flatten().chain(&mut r.idle).chain(r.each.iter_mut().flatten()) {
            let (what, at) = word.split_at(word.find('@').unwrap_or(word.len()));
            if let Some(name) = names.get(what) {
                *word = format!("{name}{at}");
            }
        }
        r.renamed = names.into_iter().filter(|(own, here)| own != here).map(|(own, here)| (here, own)).collect();
        r
    }

    /// The program that draws the depth before, and the recipe for it: the same things where that one finds them, and no others.
    fn of_the_depth(&self) -> Option<(u64, Self)> {
        let (hash, views) = self.depth.as_ref()?;
        let there = |word: &str| {
            let (what, at) = word.split_at(word.find('@').unwrap_or(word.len()));
            views.iter().find(|(here, _)| here == what).map(|(_, there)| format!("{there}{at}"))
        };
        // (A line begins with what it speaks of, or has it behind one of the words.)
        let of_it = |w: &Vec<String>| Some([&w[..1], &w[1..2]].iter().find_map(|first| there(&first[0]))?).map(|_| w.iter().map(|word| there(word).unwrap_or_else(|| word.clone())).collect());
        let renamed = views.iter().filter(|(here, there)| here != there).map(|(here, there)| (there.clone(), here.clone())).collect();
        Some((*hash, Self { lines: self.lines.iter().filter_map(of_it).collect(), renamed, depth: None, each: None, idle: Vec::new(), rounded: Vec::new(), lower: Vec::new(), pixel: None, ..self.clone() }))
    }

    /// What the recipe says of `what` itself.
    fn thing(&self, what: &str, kind: Kind, whole: bool, written: bool, shift: u32) -> Thing {
        let mut t = Thing { kind, whole, written, size: [0; 3], mips: 1, shift, sorted: false, exact: false, half: false, edges: Vec::new() };
        for w in self.lines.iter().filter(|w| w.get(1..).is_some_and(|of| of.iter().any(|w| w.split('@').next() == Some(what)))) {
            match w[0].as_str() {
                "kind" => {
                    (t.whole, t.written) = (w[3..].iter().any(|w| w == "u"), w[3..].iter().any(|w| w == "w"));
                    t.kind = match w[2].as_str() {
                        "raw" | "numbers" => Kind::Raw,
                        "cbv" => Kind::Constants,
                        "buf" => Kind::Typed { one: false },
                        d => Kind::Texture { dimension: match d { "1D" => 1, "2D" => 2, "3D" => 4, "cube" => 5, "2DA" => 7, _ => panic!("{d}") }, one: false },
                    };
                }
                "one" => if let Kind::Texture { one, .. } | Kind::Typed { one } = &mut t.kind { *one = true },
                "sorted" => t.sorted = true,
                "exact" => t.exact = true,
                "whole" => t.whole = true,
                "half" => t.half = true,
                "edges" => t.edges.extend(w[1..].iter().filter(|w| w.split('@').next() == Some(what)).map(|w| match w.split_once('@') {
                    Some((_, at)) => at.split_once('-').map(|(a, b)| (number(a) as usize, number(b) as usize)).unwrap(),
                    None => (0, usize::MAX),
                })),
                "mips" => t.mips = number(&w[2]),
                "size" => t.size = std::array::from_fn(|i| w.get(2 + i).map_or(1, |w| number(w))),
                _ => {}
            }
        }
        if t.size[0] == 0 {
            t.size = match t.kind {
                Kind::Texture { dimension: 1, .. } => [64, 1, 1],
                Kind::Texture { dimension: 2, .. } => [64, 64, 1],
                Kind::Texture { dimension: 4, .. } => [16, 16, 16],
                Kind::Texture { dimension: 5, .. } => [16, 16, 6],
                Kind::Texture { .. } => [32, 32, 8],
                _ => [16384, 1, 1],
            };
        }
        t
    }

    fn fill(&self, what: &str, t: &Thing, round: u64) -> Vec<u32> {
        let mut words = vec![0u32; t.words()];
        let mut dice = self.renamed.get(what).map_or(what, String::as_str).bytes().fold(round.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678, |d, b| (d ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let mut roll = move || {
            dice = dice.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let d = (dice ^ dice >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let d = (d ^ d >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
            (d ^ d >> 31) as u32
        };
        for line in self.lines.iter().filter(|w| w[0] == what) {
            let mut w = &line[1..];
            let (mut first, mut step, mut count) = (0, 1, usize::MAX);
            if let Some(at) = w[0].strip_prefix('@') {
                let (from, rest) = at.split_once('+').unwrap_or((at, "1*1"));
                first = number(from) as usize;
                let (by, many) = rest.split_once('*').map_or((rest, None), |(a, b)| (a, Some(b)));
                (step, count) = (number(by) as usize, many.map_or(usize::MAX, |n| number(n) as usize));
                // (A place alone is one word, or as many as the values behind it.)
                if !at.contains('+') {
                    count = if w[1] == "=" { w.len() - 2 } else { 1 };
                }
                w = &w[1..];
            }
            if w[0] == "file" {
                let saved = std::fs::read(&w[1]).unwrap_or_else(|e| panic!("{what}: {}: {e}", w[1]));
                words.iter_mut().skip(first).step_by(step).take(count).zip(saved.chunks_exact(4)).for_each(|(word, b)| *word = u32::from_le_bytes(b.try_into().unwrap()));
                continue;
            }
            let mut field = (0, 32);
            if w[0] == "bits" {
                field = (number(&w[1]), number(&w[2]));
                w = &w[3..];
            }
            let mask = (((1u64 << field.1) - 1) << field.0) as u32;
            let mut part = || roll() as f32 / u32::MAX as f32;
            for (n, word) in words.iter_mut().skip(first).step_by(step).take(count).enumerate() {
                let v = match w[0].as_str() {
                    "f" => { let (a, b) = (real_number(&w[1]), real_number(&w[2])); (a + (b - a) * part()).to_bits() }
                    "log" => { let (a, b) = (real_number(&w[1]).ln(), real_number(&w[2]).ln()); (a + (b - a) * part()).exp().to_bits() }
                    "u" => { let (a, b) = (number(&w[1]), number(&w[2])); a.wrapping_add(((b.wrapping_sub(a) as f64 + 1.0) * f64::from(part()) * 0.999_999) as u32) }
                    "one" => number(&w[1 + (part() * 0.999_999 * (w.len() - 1) as f32) as usize]),
                    "=" => number(&w[1 + n % (w.len() - 1)]),
                    "mod" => (n as u32 % number(&w[1])).wrapping_mul(number(&w[2])).wrapping_add(number(&w[3])),
                    "div" => (n as u32 / number(&w[1])).wrapping_mul(number(&w[2])).wrapping_add(number(&w[3])),
                    "seq" => number(&w[1]).wrapping_add((n as u32).wrapping_mul(number(&w[2]))),
                    other => panic!("{what}: {other}?"),
                };
                *word = *word & !mask | v << field.0 & mask;
            }
        }
        if round >= self.rounds.div_ceil(2) {
            for (at, word) in words.iter_mut().enumerate() {
                let r = roll();
                if r % 64 == 0 && t.edges.iter().any(|&(a, b)| (a..=b).contains(&at)) {
                    *word = self.odd[(r >> 8) as usize % self.odd.len()];
                }
            }
        }
        words
    }
}

impl Thing {
    fn channels(&self) -> usize {
        if let Kind::Texture { one: true, .. } | Kind::Typed { one: true } = self.kind { 1 } else { 4 }
    }

    /// Bytes of a texel.
    fn texel(&self) -> usize {
        if self.half { 8 } else { self.channels() * 4 }
    }

    fn flat(&self) -> bool {
        !matches!(self.kind, Kind::Texture { dimension: 4, .. })
    }

    /// Size of each level, and how many slices there are of it.
    fn level(&self, mip: u32) -> [u32; 3] {
        let half = |n: u32| (n >> mip).max(1);
        [half(self.size[0]), half(self.size[1]), if self.flat() { 1 } else { half(self.size[2]) }]
    }

    fn slices(&self) -> u32 {
        if self.flat() { self.size[2] } else { 1 }
    }

    fn words(&self) -> usize {
        match self.kind {
            Kind::Texture { .. } => self.slices() as usize * (0..self.mips).map(|m| self.level(m).iter().product::<u32>() as usize).sum::<usize>() * self.channels(),
            _ => self.size[0] as usize,
        }
    }

    fn format(&self) -> DXGI_FORMAT {
        match (self.kind, self.whole) {
            _ if self.half => DXGI_FORMAT_R16G16B16A16_FLOAT,
            (Kind::Texture { one: true, .. } | Kind::Typed { one: true }, false) => DXGI_FORMAT_R32_FLOAT,
            (Kind::Texture { one: true, .. } | Kind::Typed { one: true }, true) => DXGI_FORMAT_R32_UINT,
            (_, false) => DXGI_FORMAT_R32G32B32A32_FLOAT,
            (_, true) => DXGI_FORMAT_R32G32B32A32_UINT,
        }
    }

    fn texture(&self) -> bool {
        matches!(self.kind, Kind::Texture { .. })
    }
}

/// Something in the card's memory.
struct Made {
    what: String,
    thing: Thing,
    there: ID3D12Resource,
}

fn make(device: &ID3D12Device, t: &Thing) -> ID3D12Resource {
    let flags = if t.written { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE };
    if !t.texture() {
        return committed(device, D3D12_HEAP_TYPE_DEFAULT, (u64::from(t.size[0]) * 4 + 256).next_multiple_of(256), flags);
    }
    let Kind::Texture { dimension, .. } = t.kind else { unreachable!() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: match dimension { 1 => D3D12_RESOURCE_DIMENSION_TEXTURE1D, 4 => D3D12_RESOURCE_DIMENSION_TEXTURE3D, _ => D3D12_RESOURCE_DIMENSION_TEXTURE2D },
        Width: t.size[0].into(),
        Height: t.size[1],
        DepthOrArraySize: t.size[2] as u16,
        MipLevels: t.mips as u16,
        Format: t.format(),
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.unwrap();
    made.unwrap()
}

/// The bytes of a texture as they lie between buffer and texture, and the other way.
fn rows(t: &Thing) -> (Vec<(D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64)>, u64) {
    let mut made = Vec::new();
    let mut at = 0u64;
    for _slice in 0..t.slices() {
        for mip in 0..t.mips {
            let size = t.level(mip);
            let row = u64::from(size[0]) * t.texel() as u64;
            let pitch = row.next_multiple_of(256);
            let f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: at, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: t.format(), Width: size[0], Height: size[1], Depth: size[2], RowPitch: pitch as u32 } };
            made.push((f, size[1] * size[2], row));
            at = (at + pitch * u64::from(size[1] * size[2])).next_multiple_of(512);
        }
    }
    (made, at)
}

fn copy(gpu: &Gpu, m: &Made, buffer: &ID3D12Resource, into: bool) {
    let (all, _) = rows(&m.thing);
    // SAFETY: borrowed pointers nobody releases, places inside both.
    gpu.run(|l| unsafe {
        for (i, (f, ..)) in all.iter().enumerate() {
            let t = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&m.there), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 } };
            let b = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(buffer), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *f } };
            let (to, from) = if into { (&t, &b) } else { (&b, &t) };
            l.CopyTextureRegion(to, 0, 0, 0, from, None);
        }
    });
}

/// A number in 16 bits, cut off; what is too small for them is nought.
fn half(v: f32) -> u16 {
    let w = v.to_bits();
    let (sign, e, m) = ((w >> 16 & 0x8000) as u16, (w >> 23 & 255) as i32 - 112, (w >> 13 & 1023) as u16);
    sign | match e {
        143 => 0x7c00 | m | u16::from(w & 0x7f_ffff != 0) << 9,
        31.. => 0x7bff,
        1.. => (e as u16) << 10 | m,
        _ => 0,
    }
}

fn put(gpu: &Gpu, m: &Made, words: &[u32]) {
    let bytes: Vec<u8> = if m.thing.half { words.iter().flat_map(|w| half(f32::from_bits(*w)).to_le_bytes()).collect() } else { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    if !m.thing.texture() {
        return gpu.write_buffer(&m.there, u64::from(m.thing.shift) * 4, &bytes);
    }
    let (all, long) = rows(&m.thing);
    let mut lies = vec![0u8; long as usize];
    let mut from = &bytes[..];
    for (f, count, row) in all {
        for r in 0..count as usize {
            let (now, rest) = from.split_at(row as usize);
            let at = f.Offset as usize + r * f.Footprint.RowPitch as usize;
            lies[at..at + now.len()].copy_from_slice(now);
            from = rest;
        }
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, long, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &lies);
    copy(gpu, m, &buffer, true);
}

fn get(gpu: &Gpu, m: &Made) -> Vec<u32> {
    let words = |b: &[u8]| b.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
    if !m.thing.texture() {
        return words(&gpu.read_buffer(&m.there, u64::from(m.thing.shift) * 4, u64::from(m.thing.size[0]) * 4));
    }
    let (all, long) = rows(&m.thing);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, long, D3D12_RESOURCE_FLAG_NONE);
    copy(gpu, m, &buffer, false);
    let lies = gpu.read_buffer(&buffer, 0, long);
    all.iter().flat_map(|(f, count, row)| (0..*count as usize).flat_map(move |r| { let at = f.Offset as usize + r * f.Footprint.RowPitch as usize; at..at + *row as usize })).map(|i| lies[i]).collect::<Vec<_>>().as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

/// Writes the view of `m` at place `at` of `heap`.
fn show(gpu: &Gpu, m: &Made, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let t = &m.thing;
    let (raw, words) = (t.kind == Kind::Raw, (t.size[0] + 32) & !31);
    // SAFETY: views of what is there, in our own heap.
    unsafe {
        if t.kind == Kind::Constants {
            let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: m.there.GetGPUVirtualAddress(), SizeInBytes: (t.size[0] * 4).next_multiple_of(256) };
            return gpu.device.CreateConstantBufferView(Some(&desc), at);
        }
        if t.written {
            let (dimension, what) = match t.kind {
                Kind::Texture { dimension: 2, .. } => (D3D12_UAV_DIMENSION_TEXTURE2D, D3D12_UNORDERED_ACCESS_VIEW_DESC_0::default()),
                Kind::Texture { dimension: 4, .. } => (D3D12_UAV_DIMENSION_TEXTURE3D, D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture3D: D3D12_TEX3D_UAV { WSize: t.size[2], ..Default::default() } }),
                Kind::Texture { .. } => (D3D12_UAV_DIMENSION_TEXTURE2DARRAY, D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_UAV { ArraySize: t.size[2], ..Default::default() } }),
                _ => (D3D12_UAV_DIMENSION_BUFFER, D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: if raw { words } else { t.size[0] / t.channels() as u32 }, Flags: if raw { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE }, ..Default::default() } }),
            };
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: if raw { DXGI_FORMAT_R32_TYPELESS } else { t.format() }, ViewDimension: dimension, Anonymous: what };
            return gpu.device.CreateUnorderedAccessView(&m.there, None, Some(&desc), at);
        }
        let mip = t.mips;
        let (dimension, what) = match t.kind {
            Kind::Texture { dimension: 1, .. } => (D3D12_SRV_DIMENSION_TEXTURE1D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture1D: D3D12_TEX1D_SRV { MipLevels: mip, ..Default::default() } }),
            Kind::Texture { dimension: 2, .. } => (D3D12_SRV_DIMENSION_TEXTURE2D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: mip, ..Default::default() } }),
            Kind::Texture { dimension: 4, .. } => (D3D12_SRV_DIMENSION_TEXTURE3D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture3D: D3D12_TEX3D_SRV { MipLevels: mip, ..Default::default() } }),
            Kind::Texture { dimension: 5, .. } => (D3D12_SRV_DIMENSION_TEXTURECUBE, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { TextureCube: D3D12_TEXCUBE_SRV { MipLevels: mip, ..Default::default() } }),
            Kind::Texture { .. } => (D3D12_SRV_DIMENSION_TEXTURE2DARRAY, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_SRV { MipLevels: mip, ArraySize: t.size[2], ..Default::default() } }),
            _ => (D3D12_SRV_DIMENSION_BUFFER, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: if raw { words } else { t.size[0] / t.channels() as u32 }, Flags: if raw { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE }, ..Default::default() } }),
        };
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: if raw { DXGI_FORMAT_R32_TYPELESS } else { t.format() }, ViewDimension: dimension, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, Anonymous: what };
        gpu.device.CreateShaderResourceView(&m.there, Some(&desc), at);
    }
}

/// All a program is run with.
struct Stand<'a> {
    gpu: &'a Gpu,
    recipe: &'a Recipe,
    stage: Stage,
    /// What a mesh program's told form writes to ([`told`]).
    told: Option<ID3D12Resource>,
    plan: Plan,
    signature: ID3D12RootSignature,
    heap: ID3D12DescriptorHeap,
    made: Vec<Made>,
    targets: Vec<Made>,
    target_views: ID3D12DescriptorHeap,
    words: Vec<u32>,
    /// Root parameter and the thing it is the address of (constants, else read).
    addresses: Vec<(u32, bool, usize)>,
    /// Root parameter and the place in the heap its table begins.
    tables: Vec<(u32, u32)>,
    /// The samplers, and the same for them.
    samplers: ID3D12DescriptorHeap,
    sampler_tables: Vec<(u32, u32)>,
}

impl<'a> Stand<'a> {
    /// (`behind`: the pixel program's behind a mesh program.)
    fn new(gpu: &'a Gpu, recipe: &'a Recipe, stage: Stage, b: &Bindings, behind: Option<&Bindings>, code: &[u8]) -> Self {
        let device = &gpu.device;
        // (Of a pixel program: it stands behind one of ours, whose word is in a space of its own.)
        let compute = stage == Stage::Compute;
        let front = nothing_bound();
        let stages: Vec<(Stage, &Bindings)> = match stage {
            Stage::Compute => vec![(stage, b)],
            Stage::Mesh => std::iter::once((stage, b)).chain(behind.map(|p| (Stage::Pixel, p))).collect(),
            _ => vec![(Stage::Vertex, &front), (stage, b)],
        };
        let built = rootsig::build(&stages, false, false).unwrap();
        // SAFETY: plain creations.
        let (signature, heap): (ID3D12RootSignature, ID3D12DescriptorHeap) = unsafe {
            (
                device.CreateRootSignature(0, &built.bytes).unwrap(),
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: views::SLOTS, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 }).unwrap(),
            )
        };
        let mut s = Self { gpu, recipe, stage, told: None, plan: built.plan, signature, heap, made: Vec::new(), targets: Vec::new(), target_views: unsafe { device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 8, ..Default::default() }) }.unwrap(), words: Vec::new(), addresses: Vec::new(), tables: Vec::new(), samplers: unsafe { device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, NumDescriptors: 256, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 }) }.unwrap(), sampler_tables: Vec::new() };
        let plan = s.own().clone();
        // (A place that no view has says three words: with nought there, who looks at the wrong place for a view that begins at nought would be right.)
        let mut shifts = u32::MAX;
        let mut shift = |place: u8| {
            let (words, at) = (u32::from(place) * 7 % 4, 2 * u32::from(place));
            shifts = shifts & !(3 << at) | words << at;
            words
        };
        for (c, own) in plan.cbvs.iter().zip(&b.cbvs) {
            s.stand(format!("b{}", own.register), Kind::Constants, false, false, 0);
            s.addresses.push((c.param, true, s.made.len() - 1));
        }
        for (r, own) in plan.raw_srvs.iter().zip(&b.raw_srvs) {
            let by = shift(r.shift_index);
            s.stand(format!("t{}", own.register), Kind::Raw, false, false, by);
            s.addresses.push((r.param, false, s.made.len() - 1));
        }
        for t in &plan.root_srvs {
            s.stand(format!("t{}", t.slot), Kind::Raw, false, false, 0);
            s.addresses.push((t.param, false, s.made.len() - 1));
        }
        // (Each mixes the texels and the levels, so that a read at another level says something else; one in three as the engine has them for its upscaler.)
        // (Those programs find by their number in pairs: two that end at the border, two that go round.)
        for n in 0..256 {
            let round = if n & 2 == 0 { D3D12_TEXTURE_ADDRESS_MODE_CLAMP } else { D3D12_TEXTURE_ADDRESS_MODE_WRAP };
            let desc = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR, AddressU: round, AddressV: round, AddressW: round, MaxAnisotropy: 1, MaxLOD: f32::MAX, ..Default::default() };
            // SAFETY: a place in our own heap.
            unsafe { device.CreateSampler(&desc, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: s.samplers.GetCPUDescriptorHandleForHeapStart().ptr + (n * device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)) as usize }) };
        }
        let mut there = 0;
        for run in &plan.samplers {
            s.sampler_tables.push((run.param, there));
            for n in 0..run.count {
                let desc = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP, MipLODBias: if n % 3 == 0 { -0.75 } else { 0.0 }, MaxAnisotropy: 1, MaxLOD: f32::MAX, ..Default::default() };
                // SAFETY: a place in our own heap.
                unsafe { device.CreateSampler(&desc, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: s.samplers.GetCPUDescriptorHandleForHeapStart().ptr + ((there + n) * device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)) as usize }) };
            }
            there += run.count;
        }
        assert!(plan.structures.is_empty() && plan.root_cbvs.is_empty() && plan.root_uavs.is_empty(), "nothing here makes these");
        let mut slot = OURS;
        // (The registers of a run rise by one.)
        let mut registers = b.srvs.iter();
        for (run, written) in plan.srvs.iter().map(|r| (r, false)).chain(plan.uavs.iter().map(|r| (r, true))) {
            s.tables.push((run.param, slot));
            let mut views: Vec<&(u32, TableView)> = run.views.iter().collect();
            views.sort_by_key(|v| v.0);
            for (n, (at, v)) in views.into_iter().enumerate() {
                let what = if written { format!("u{}", b.uavs[n].0) } else { format!("s{}", registers.next().unwrap().0) };
                let kind = match v.shape & 0x7f { 10 => Kind::Typed { one: false }, 11 => Kind::Raw, dimension => Kind::Texture { dimension, one: false } };
                let by = if v.shift_index == 0xff { 0 } else { shift(v.shift_index) };
                s.stand(what, kind, v.shape & 0x80 != 0, written, by);
                show(gpu, s.made.last().unwrap(), s.place(slot + at));
            }
            slot += run.count;
        }
        // What programs find themselves, and what they find it with: tables, shifts, a null, strides.
        let mut tables = vec![0u32; 1 << 16];
        let (mut shift_list, mut strides) = (vec![0u32; 1 << 16], vec![0u32; 1 << 16]);
        let packed = b.words.iter().any(|w| matches!(w.1, Source::Table { packed: true, .. }));
        let mut found: Vec<String> = recipe.lines.iter().filter(|w| w[0] == "kind").map(|w| w[1].clone()).collect();
        found.sort();
        for (n, what) in found.into_iter().enumerate() {
            let number = match what.strip_prefix('h') {
                Some(number) => number.parse().unwrap(),
                None => 1000 + n as u32,
            };
            // (Constants a program finds itself begin where their view does.)
            let constants = recipe.lines.iter().any(|w| w[0] == "kind" && w[1] == what && w[2] == "numbers");
            let by = if constants { 0 } else { n as u32 % 4 };
            s.stand(what.clone(), Kind::Raw, false, false, by);
            let last = s.made.last_mut().unwrap();
            if last.thing.kind != Kind::Raw {
                last.thing.shift = 0;
            }
            show(gpu, s.made.last().unwrap(), s.place(number));
            let by = s.made.last().unwrap().thing.shift;
            shift_list[number as usize] = by * 4;
            // (A buffer that was made as constants has none, and is read as such.)
            strides[number as usize] = u32::from(s.made.last().unwrap().thing.kind != Kind::Constants);
            if let Some((slot, entry)) = what.strip_prefix('e').and_then(|e| e.split_once('.')) {
                tables[(slot.parse::<u32>().unwrap() * TABLE + entry.parse::<u32>().unwrap()) as usize] = if packed { number | by << 28 } else { number };
            }
        }
        for (n, list) in [&tables, &shift_list, &tables, &strides].into_iter().enumerate() {
            let t = Thing { kind: Kind::Raw, whole: false, written: false, size: [list.len() as u32, 1, 1], mips: 1, shift: 0, sorted: false, exact: false, half: false, edges: Vec::new() };
            let m = Made { what: format!("system {n}"), there: make(device, &t), thing: t };
            put(gpu, &m, list);
            show(gpu, &m, s.place(views::SYSTEM + n as u32));
            s.made.push(m);
        }
        // SAFETY: a null view.
        unsafe {
            let nothing = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS, ViewDimension: D3D12_SRV_DIMENSION_BUFFER, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: 1, Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } } };
            device.CreateShaderResourceView(None, Some(&nothing), s.place(views::NULL));
        }
        if let Some(w) = &plan.words {
            s.words = vec![0; w.count as usize];
            for &(at, from) in &w.from {
                s.words[at as usize] = match from {
                    Source::Constant { slot, dword } => recipe.root.get(&(slot, dword)).copied().unwrap_or(0),
                    Source::Table { slot, .. } => u32::from(slot) * TABLE * 32,
                    Source::QuadMask => 0b1011,
                    Source::RawShifts => shifts,
                    Source::FirstGroupX => recipe.first,
                    Source::Zero | Source::Frames | Source::Address { .. } | Source::Other(_) => 0,
                };
            }
        }
        if stage == Stage::Mesh {
            let words = recipe.dispatch[0] * told::EACH / 4;
            let there = committed(device, D3D12_HEAP_TYPE_DEFAULT, u64::from(words) * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS, ViewDimension: D3D12_UAV_DIMENSION_BUFFER, Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: words, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() } } };
            // SAFETY: a view of what is there, in our own heap.
            unsafe { device.CreateUnorderedAccessView(&there, None, Some(&desc), s.place(told::SLOT)) };
            s.told = Some(there);
        } else if !compute {
            // SAFETY: targets of ours.
            unsafe {
                for (n, target) in signature_targets(code).into_iter().enumerate() {
                    let t = Thing { kind: Kind::Texture { dimension: 2, one: false }, whole: target, written: false, size: [recipe.target[0], recipe.target[1], 1], mips: 1, shift: 0, sorted: false, exact: false, half: false, edges: Vec::new() };
                    let format = t.format();
                    let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: t.size[0].into(), Height: t.size[1], DepthOrArraySize: 1, MipLevels: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default() };
                    let mut there: Option<ID3D12Resource> = None;
                    device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut there).unwrap();
                    let there = there.unwrap();
                    device.CreateRenderTargetView(&there, None, s.target_place(n));
                    s.targets.push(Made { what: format!("target {n}"), thing: t, there });
                }
            }
        }
        s
    }

    /// The plan of the program that is looked at.
    fn own(&self) -> &super::super::plan::StagePlan {
        self.plan.stages.iter().find(|s| s.stage == if self.stage == Stage::Quad { Stage::Pixel } else { self.stage }).unwrap_or_else(|| self.plan.stages.last().unwrap())
    }

    fn place(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: plain queries.
        unsafe { D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr + slot as usize * self.gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize } }
    }

    fn target_place(&self, n: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: plain queries.
        unsafe { D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.target_views.GetCPUDescriptorHandleForHeapStart().ptr + n * self.gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize } }
    }

    fn stand(&mut self, what: String, kind: Kind, whole: bool, written: bool, shift: u32) {
        let thing = self.recipe.thing(&what, kind, whole, written, shift);
        let there = make(&self.gpu.device, &thing);
        self.made.push(Made { what, thing, there });
    }

    fn fill(&self, round: u64, written_only: bool) {
        for m in self.made.iter().filter(|m| !m.what.starts_with("system") && (m.thing.written || !written_only)) {
            put(self.gpu, m, &self.recipe.fill(&m.what, &m.thing, round));
        }
    }

    fn pipeline(&self, code: &[u8]) -> ID3D12PipelineState {
        let bytes = |code: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() };
        let root = ManuallyDrop::new(Some(self.signature.clone()));
        let front = match (self.recipe.own, self.recipe.surface) {
            _ if self.targets.is_empty() => Vec::new(),
            (true, _) => front::before(code, &self.recipe.hands),
            (_, true) => SURFACE.to_vec(),
            _ => CORNER.to_vec(),
        };
        // SAFETY: descriptions that outlive the calls.
        let made = unsafe {
            if self.targets.is_empty() {
                self.gpu.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::transmute_copy(&root), CS: bytes(code), ..Default::default() })
            } else {
                let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    VS: bytes(&front),
                    PS: bytes(code),
                    SampleMask: u32::MAX,
                    RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, ..Default::default() },
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    NumRenderTargets: self.targets.len() as u32,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                for (n, t) in self.targets.iter().enumerate() {
                    desc.RTVFormats[n] = t.thing.format();
                    desc.BlendState.RenderTarget[n].RenderTargetWriteMask = 15;
                }
                self.gpu.device.CreateGraphicsPipelineState(&desc)
            }
        };
        drop(ManuallyDrop::into_inner(root));
        made.unwrap()
    }

    /// Fills `wrong` a word off, or as the recipe says.
    fn show_wrong(&self, wrong: &Made, round: u64) {
        let mut words = self.recipe.fill(&wrong.what, &wrong.thing, round);
        match self.recipe.lines.iter().find(|w| w[0] == "wrong" && w[1] == wrong.what) {
            Some(w) => words[number(&w[2]) as usize] = number(&w[3]),
            None => words.rotate_left(1),
        }
        put(self.gpu, wrong, &words);
    }

    /// Sets all that a draw or dispatch wants.
    fn bind(&self, l: &ID3D12GraphicsCommandList7, pipeline: &ID3D12PipelineState) {
        let compute = self.stage == Stage::Compute;
        let address = |m: usize| {
            let m = &self.made[m];
            // SAFETY: a plain query.
            unsafe { m.there.GetGPUVirtualAddress() }
        };
        // SAFETY: what is set is ours, and there until the list has run.
        unsafe {
            l.SetDescriptorHeaps(&[Some(self.heap.clone()), Some(self.samplers.clone())]);
            if compute { l.SetComputeRootSignature(&self.signature) } else { l.SetGraphicsRootSignature(&self.signature) }
            l.SetPipelineState(pipeline);
            if let Some(w) = &self.own().words {
                let WordsAt::Constants { param } = w.at else { panic!("words behind a view") };
                if compute { l.SetComputeRoot32BitConstants(param, w.count, self.words.as_ptr().cast(), 0) } else { l.SetGraphicsRoot32BitConstants(param, w.count, self.words.as_ptr().cast(), 0) }
            }
            for &(param, constants, m) in &self.addresses {
                match (compute, constants) {
                    (true, true) => l.SetComputeRootConstantBufferView(param, address(m)),
                    (true, false) => l.SetComputeRootShaderResourceView(param, address(m)),
                    (false, true) => l.SetGraphicsRootConstantBufferView(param, address(m)),
                    (false, false) => l.SetGraphicsRootShaderResourceView(param, address(m)),
                }
            }
            let step = u64::from(self.gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
            for (param, slot) in self.tables.iter().copied().chain(self.plan.system.map(|p| (p, views::SYSTEM))) {
                let at = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(slot) * step };
                if compute { l.SetComputeRootDescriptorTable(param, at) } else { l.SetGraphicsRootDescriptorTable(param, at) }
            }
            let step = u64::from(self.gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER));
            for &(param, slot) in &self.sampler_tables {
                let at = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.samplers.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(slot) * step };
                if compute { l.SetComputeRootDescriptorTable(param, at) } else { l.SetGraphicsRootDescriptorTable(param, at) }
            }
            // (A pixel program behind a mesh program draws nothing: what it would read only has to be there.)
            for s in self.plan.stages.iter().filter(|_| self.stage == Stage::Mesh).filter(|s| s.stage != Stage::Mesh) {
                if let Some(w) = &s.words {
                    match w.at {
                        WordsAt::Constants { param } => l.SetGraphicsRoot32BitConstants(param, w.count, [0u32; 64].as_ptr().cast(), 0),
                        WordsAt::View { param } => l.SetGraphicsRootConstantBufferView(param, address(0)),
                    }
                }
                let heap = self.heap.GetGPUDescriptorHandleForHeapStart();
                s.cbvs.iter().for_each(|c| if c.bounded { l.SetGraphicsRootDescriptorTable(c.param, heap) } else { l.SetGraphicsRootConstantBufferView(c.param, address(0)) });
                s.root_cbvs.iter().for_each(|c| l.SetGraphicsRootConstantBufferView(c.param, address(0)));
                s.raw_srvs.iter().for_each(|c| l.SetGraphicsRootShaderResourceView(c.param, address(0)));
                s.root_srvs.iter().for_each(|c| l.SetGraphicsRootShaderResourceView(c.param, address(0)));
                s.srvs.iter().chain(&s.uavs).for_each(|run| l.SetGraphicsRootDescriptorTable(run.param, heap));
                s.samplers.iter().for_each(|run| l.SetGraphicsRootDescriptorTable(run.param, self.samplers.GetGPUDescriptorHandleForHeapStart()));
            }
        }
    }

    /// Runs it `again` times; the time of each in microseconds.
    fn run(&self, pipeline: &ID3D12PipelineState, again: u32) -> Vec<f64> {
        let compute = self.targets.is_empty();
        let times = committed(&self.gpu.device, D3D12_HEAP_TYPE_DEFAULT, 8 * u64::from(again + 1), D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: a list that runs to its end before anything goes.
        unsafe {
            let mut asked: Option<ID3D12QueryHeap> = None;
            self.gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: again + 1, NodeMask: 0 }, &mut asked).unwrap();
            let asked = asked.unwrap();
            self.gpu.run(|l| {
                self.bind(l, pipeline);
                let written = self.made.iter().filter(|m| m.thing.written && m.thing.texture());
                for m in written.clone() {
                    l.ResourceBarrier(&[turn(&m.there, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
                }
                if !compute {
                    let [w, h, _] = self.recipe.target;
                    let views: Vec<_> = (0..self.targets.len()).map(|n| self.target_place(n)).collect();
                    l.OMSetRenderTargets(views.len() as u32, Some(views.as_ptr()), false, None);
                    for v in &views {
                        l.ClearRenderTargetView(*v, &[0.25, 0.5, 7.0, 3.0], None);
                    }
                    l.RSSetViewports(&[D3D12_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]);
                    l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { right: w as i32, bottom: h as i32, ..Default::default() }]);
                    l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                }
                l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                for n in 0..again {
                    if compute {
                        let [x, y, z] = self.recipe.dispatch;
                        l.Dispatch(x, y, z);
                        let all = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
                        l.ResourceBarrier(&[all]);
                    } else {
                        l.DrawInstanced(4, 16, 0, 0);
                    }
                    l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, n + 1);
                }
                l.ResolveQueryData(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0, again + 1, &times, 0);
                for m in written {
                    l.ResourceBarrier(&[turn(&m.there, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON)]);
                }
                for t in &self.targets {
                    l.ResourceBarrier(&[turn(&t.there, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COMMON)]);
                }
            });
            let read = self.gpu.read_buffer(&times, 0, 8 * u64::from(again + 1));
            let at: Vec<u64> = read.as_chunks::<8>().0.iter().map(|t| u64::from_le_bytes(*t)).collect();
            let second = self.gpu.queue.GetTimestampFrequency().unwrap() as f64;
            at.windows(2).map(|t| t[1].wrapping_sub(t[0]) as f64 * 1e6 / second).collect()
        }
    }

    /// Which of the views `pipeline` reads can be shown wrong and nothing else comes out in any round.
    /// (`both`: those it reads and writes.)
    fn not_seen(&self, pipeline: &ID3D12PipelineState, both: &[String]) -> Vec<&str> {
        let read = |m: &&Made| !m.what.starts_with("system") && (!m.thing.written || both.contains(&m.what)) && !self.recipe.lines.iter().any(|w| w[0] == "wrong" && w[3] == m.what[1..]);
        let runs = |round: u64, wrong: Option<&Made>| {
            self.fill(round, false);
            if let Some(wrong) = wrong {
                self.show_wrong(wrong, round);
            }
            self.run(pipeline, 1);
            self.written()
        };
        let mut left: Vec<&Made> = self.made.iter().filter(read).collect();
        for round in 0..self.recipe.rounds {
            let right = runs(round, None);
            // (One that is written too is another by itself.)
            left.retain(|m| runs(round, Some(m)).iter().zip(&right).all(|(a, b)| a.0 == m.what || a.2 == b.2));
        }
        left.into_iter().map(|m| m.what.as_str()).collect()
    }

    /// Everything it wrote.
    fn written(&self) -> Vec<(String, Thing, Vec<u32>)> {
        let out = self.made.iter().filter(|m| m.thing.written).chain(&self.targets).map(|m| {
            let mut words = get(self.gpu, m);
            if m.thing.sorted {
                words.sort_unstable();
            }
            (m.what.clone(), m.thing.clone(), words)
        }).collect();
        self.again();
        out
    }

    /// The next run draws into the targets again.
    fn again(&self) {
        for t in &self.targets {
            // SAFETY: a target of ours.
            self.gpu.run(|l| unsafe { l.ResourceBarrier(&[turn(&t.there, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET)]) });
        }
    }
}

fn turn(r: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            // SAFETY: a borrowed pointer nobody releases.
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER { pResource: unsafe { std::mem::transmute_copy(r) }, Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, StateBefore: before, StateAfter: after }),
        },
        ..Default::default()
    }
}

/// For each target of a pixel program whether it takes whole numbers.
fn signature_targets(code: &[u8]) -> Vec<bool> {
    let mut targets: Vec<([u32; 6], bool)> = signature(code, b"OSG1").unwrap().into_iter().map(|(_, _, f)| (f, f[2] != 3)).collect();
    targets.sort_unstable();
    targets.into_iter().map(|t| t.1).collect()
}

/// What of two outputs is not the same: how many words, how far apart at most in steps of the last bit, and the first place.
fn apart(a: &[u32], b: &[u32]) -> Option<(usize, u64, usize)> {
    let nan = |w: u32| w & 0x7fff_ffff > 0x7f80_0000;
    let line = |w: u32| if w >> 31 != 0 { -i64::from(w & 0x7fff_ffff) } else { i64::from(w) };
    let odd: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i] && !(nan(a[i]) && nan(b[i]))).collect();
    let far = odd.iter().map(|&i| if nan(a[i]) || nan(b[i]) { u64::MAX } else { line(a[i]).abs_diff(line(b[i])) }).max()?;
    Some((odd.len(), far, odd[0]))
}

/// The same where the words are no numbers.
fn other_bits(a: &[u32], b: &[u32]) -> Option<(usize, u64, usize)> {
    let odd: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    Some((odd.len(), u64::MAX, *odd.first()?))
}

/// Which words are more than one step apart in the half floats that the pictures are kept in, or are no number only once: how many, and the farthest.
fn apart_when_kept(a: &[u32], b: &[u32]) -> (usize, Option<usize>) {
    let nan = |w: u32| w & 0x7fff_ffff > 0x7f80_0000;
    let far = |at: usize| {
        let [x, y] = [a[at], b[at]].map(|w| f64::from(f32::from_bits(w)).clamp(-65504.0, 65504.0));
        let step = 2f64.powi(x.abs().max(y.abs()).max(2f64.powi(-14)).log2().floor() as i32 - 10);
        if nan(a[at]) != nan(b[at]) { f64::INFINITY } else if a[at] == b[at] || nan(a[at]) { 0.0 } else { (x - y).abs() / step }
    };
    let odd: Vec<(usize, f64)> = (0..a.len()).map(|at| (at, far(at))).filter(|o| o.1 > 1.0).collect();
    (odd.len(), odd.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|o| o.0))
}

#[test]
#[ignore = "wants a pack of the game's programs"]
fn the_card_makes_the_same_of_both() {
    // (A PC may have two, and Windows says which is the first: nobody is to take the times of one for the other's.)
    // SAFETY: plain questions.
    let first = unsafe { CreateDXGIFactory1::<IDXGIFactory1>().and_then(|all| all.EnumAdapters1(0)).and_then(|card| card.GetDesc1()) }.unwrap();
    println!("the first card: {}", String::from_utf16_lossy(&first.Description).trim_end_matches('\0'));
    assert!(first.VendorId != INTEL || std::env::var("LEONIDA_NATIVE_TEST_CARD").is_ok_and(|card| card == "intel"), "on an Intel card only for who asks for that");
    let Some(gpu) = Gpu::get() else { return };
    let pack = Pack::open(&real()).unwrap();
    let from = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let recipes = from("LEONIDA_NATIVE_ALIKE_RECIPES").unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src/render/shorter/alike")));
    let folder = from("LEONIDA_NATIVE_ALIKE_CODE");
    let words = from("LEONIDA_NATIVE_ALIKE_WORDS");
    let nvidia = std::env::var_os("LEONIDA_NATIVE_ALIKE_OTHER_CARDS").is_none();
    let only: Option<Vec<u64>> = std::env::var("LEONIDA_NATIVE_ALIKE").ok().map(|v| v.split(',').map(|h| u64::from_str_radix(h.trim(), 16).unwrap()).collect());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&recipes).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "txt")).collect();
    files.sort();
    let mut wrong = Vec::new();
    for file in files {
        // (`<hash>-<how>.txt` where one program has several.)
        let named = file.file_stem().unwrap().to_str().unwrap();
        let hash = u64::from_str_radix(named.split('-').next().unwrap(), 16).unwrap();
        if only.as_ref().is_some_and(|only| !only.contains(&hash)) {
            continue;
        }
        let recipe = Recipe::read(&std::fs::read_to_string(&file).unwrap());
        for stage in [Stage::Compute, Stage::Pixel, Stage::Quad] {
            let ours = folder.as_ref().and_then(|f| std::fs::read(f.join(format!("{hash:016x}.{}.dxil", name(stage).replace(' ', "-")))).ok());
            let ours = ours.or_else(|| on_a_card(nvidia, ALL).find(|s| s.hash == hash && s.stage == stage).map(|s| s.code.to_vec()));
            let (Some(ours), Ok(program)) = (ours, pack.program(hash, stage)) else { continue };
            let theirs = pack.own(hash, stage, &program.code).map_or_else(|| program.code.to_vec(), |own| own.to_vec());
            let recipe = recipe.with_registers_of(&program.bindings);
            // (The game's own in that folder: whether it does the same twice.)
            let stand = Stand::new(&gpu, &recipe, stage, &program.bindings, None, &theirs);
            let both = [&theirs, &ours].map(|code| stand.pipeline(code));
            let (mut odd_rounds, mut last) = (0, Vec::new());
            println!("{named} {stage:?}: {} and {} bytes", theirs.len(), ours.len());
            for round in 0..recipe.rounds {
                stand.fill(round, false);
                let [a, b] = [0, 1].map(|n| {
                    stand.fill(round, true);
                    stand.run(&both[n], 1);
                    stand.written()
                });
                let mut odd = false;
                for ((what, thing, a), (_, _, b)) in a.iter().zip(&b) {
                    let before = if what.starts_with('t') { vec![] } else { let mut w = recipe.fill(what, thing, round); if thing.sorted { w.sort_unstable() } w };
                    let touched = a.iter().zip(&before).filter(|(a, b)| a != b).count();
                    let kinds = a.iter().collect::<std::collections::HashSet<_>>().len();
                    let said = if thing.exact { other_bits(a, b) } else { apart(a, b) };
                    if let Some(to) = &words {
                        for (end, words) in [("a", a), ("b", b)] {
                            std::fs::write(to.join(format!("{named}-{}-{round}-{what}.{end}", name(stage).replace(' ', "-"))), words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
                        }
                    }
                    if round == 0 || said.is_some() {
                        let (kept, worst) = apart_when_kept(a, b);
                        println!("  round {round} {what}: {touched} of {} words written, {kinds} values; {}", a.len(), said.map_or("the same".to_owned(), |(n, far, first)| format!("{n} OTHERS, {kept} of them more than a step of a half float{}, up to {far} apart, first at {first}: {:08x} and {:08x} ({} and {})", worst.map_or(String::new(), |w| format!(" (the worst {} and {})", f32::from_bits(a[w]), f32::from_bits(b[w]))), a[first], b[first], f32::from_bits(a[first]), f32::from_bits(b[first]))));
                    }
                    odd |= said.is_some() && (!recipe.rounded.contains(what) || apart_when_kept(a, b).0 > 0);
                }
                odd_rounds += u32::from(odd);
                last = a;
            }
            let much = last.iter().any(|(_, _, w)| w.iter().collect::<std::collections::HashSet<_>>().len() > 4);
            if !much {
                wrong.push(format!("{hash:016x} {stage:?}: nothing to look at"));
            }
            if let Some(written) = &recipe.each {
                let mut unseen = stand.not_seen(&both[1], written);
                if !recipe.idle.is_empty() {
                    let theirs = stand.not_seen(&both[0], written);
                    unseen.retain(|w| !theirs.contains(w) || !recipe.idle.iter().any(|i| i == w));
                }
                println!("  of what it reads, shown wrong and not seen: {unseen:?}");
                if !unseen.is_empty() {
                    wrong.push(format!("{named} {stage:?}: {unseen:?} not seen"));
                }
            }
            // (How long Windows' own card takes says nothing of any other.)
            if crate::d3d::tests::on_software() {
                println!("  {odd_rounds} of {} rounds not the same; not timed on the software card", recipe.rounds);
                if odd_rounds != 0 {
                    wrong.push(format!("{hash:016x} {stage:?}"));
                }
                continue;
            }
            // One after the other, [`TIMES`] of each at least, and what stands in the middle of them. A card that had nothing to do is slow at first:
            // it works for a while before, and has little rest between.
            let mut times = [Vec::new(), Vec::new()];
            stand.fill(0, false);
            let once = |n: usize| {
                // (A counter that went on would lead out of its list.)
                for m in stand.made.iter().filter(|m| m.thing.written && m.thing.kind == Kind::Raw) {
                    put(&gpu, m, &recipe.fill(&m.what, &m.thing, 0));
                }
                let took = stand.run(&both[n], recipe.again);
                stand.again();
                took
            };
            let began = std::time::Instant::now();
            while began.elapsed() < WARM {
                once(0);
            }
            for _ in 0..TIMES.div_ceil(recipe.again).max(6) {
                for n in 0..2 {
                    times[n].extend(once(n));
                }
            }
            times.iter_mut().for_each(|t| t.sort_unstable_by(f64::total_cmp));
            let of = |part: usize| [0, 1].map(|n| times[n][times[n].len() * part / 4]);
            let (first, middle, last) = (of(1), of(2), of(3));
            println!("  {odd_rounds} of {} rounds not the same; {:.2} -> {:.2} microseconds ({:+.0} %), the middle of {} each (half of them {:.2} to {:.2}, {:.2} to {:.2})", recipe.rounds, middle[0], middle[1], (middle[1] / middle[0] - 1.0) * 100.0, times[0].len(), first[0], last[0], first[1], last[1]);
            if odd_rounds != 0 {
                wrong.push(format!("{hash:016x} {stage:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "not the same: {wrong:?}");
}

/// Each recipe is of a program that is in the list, and reads.
#[test]
fn the_recipes_are_of_programs_that_are_here() {
    let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/render/shorter/alike")).unwrap();
    let mut seen = 0;
    for file in files.map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "txt")) {
        let named = file.file_stem().unwrap().to_str().unwrap();
        let hash = u64::from_str_radix(named.split('-').next().unwrap(), 16).unwrap();
        assert!(ALL.iter().any(|s| s.hash == hash), "{named}");
        let recipe = Recipe::read(&std::fs::read_to_string(&file).unwrap());
        assert!(recipe.rounds > 1 && recipe.dispatch.iter().all(|&n| n > 0) && !recipe.lines.is_empty(), "{named}");
        seen += 1;
    }
    assert!(seen > 0);
}

/// The draw of the depth gets what the other one gets, where it looks for it.
#[test]
fn a_recipe_has_the_same_for_the_depth_before() {
    let own = Recipe::read("depth 00000000000000d1 t3 e1.0 e1.5=e1.4 e1.7=e1.6\npixel 5\nlower 6.y\nkind e1.0 raw\nkind e1.5 raw\nkind e1.6 raw\nkind e1.7 raw\nsize t3 64\nsize e1.7 32\nt3 u 0 9\ne1.0 u 0 9\ne1.5 f 0 1\ne1.6 f 0 1\ne1.7 @2+4 f 0 1");
    let (hash, r) = own.of_the_depth().unwrap();
    let lines: Vec<String> = r.lines.iter().map(|w| w.join(" ")).collect();
    assert_eq!(lines, ["kind e1.0 raw", "kind e1.4 raw", "kind e1.6 raw", "size t3 64", "size e1.6 32", "t3 u 0 9", "e1.0 u 0 9", "e1.4 f 0 1", "e1.6 @2+4 f 0 1"]);
    assert!(hash == 0xd1 && r.pixel.is_none() && r.lower.is_empty() && r.of_the_depth().is_none() && r.rounds == own.rounds);
    for (there, here) in [("t3", "t3"), ("e1.0", "e1.0"), ("e1.4", "e1.5"), ("e1.6", "e1.7")] {
        let fill = |r: &Recipe, what: &str| r.fill(what, &r.thing(what, Kind::Raw, false, false, 0), 3);
        assert!(fill(&r, there) == fill(&own, here) && fill(&own, here).iter().any(|&w| w != 0), "{there}");
    }
    assert!(Recipe::read("kind e1.0 raw").of_the_depth().is_none());
}

/// A recipe is of one card's registers. With another's its lines go where the entry is, with the values they had.
#[test]
fn a_recipe_follows_its_entries_to_other_registers() {
    let text = "registers t132=0.44 s4=0.7 s5=0.42 s9=0.100\nidle s9\neach s5\nkind e0.180 numbers\nkind e1.12 numbers\nkind h600 2D\nsize s4 32\nt132 f 0 1\ns4 @2+4 f 0 1\ns5 u 0 9\ne0.180 f 0 1\ns9 f 0 1\nedges s5@1-2";
    let own = Recipe::read(text);
    let view = |register: u8, slot, entry, shape| (register, TableView { shift_index: 0, slot, entry, shape });
    let constants = |register, slot, entry| super::super::bindings::Constants { register, slot, entry, anywhere: false };
    // The rim at s5, the list of materials at s4, their kinds at no register; the water at one.
    let there = Bindings { cbvs: vec![constants(131, 0, 180)], srvs: vec![view(4, 0, 42, 11), view(5, 0, 44, 11), view(8, 0, 100, 2)], ..nothing_bound() };
    let r = own.with_registers_of(&there);
    let lines: Vec<String> = r.lines.iter().map(|w| w.join(" ")).collect();
    assert_eq!(lines, ["kind e1.12 numbers", "kind h600 2D", "size e0.7 32", "s5 f 0 1", "e0.7 @2+4 f 0 1", "s4 u 0 9", "b131 f 0 1", "s8 f 0 1", "edges s4@1-2", "kind e0.7 raw"]);
    assert_eq!((r.idle.clone(), r.each.clone()), (vec!["s8".to_owned()], Some(vec!["s4".to_owned()])));
    for (here, its) in [("s5", "t132"), ("s4", "s5"), ("e0.7", "s4"), ("b131", "e0.180"), ("s8", "s9")] {
        let fill = |r: &Recipe, what: &str| r.fill(what, &r.thing(what, Kind::Raw, false, false, 0), 5);
        assert!(fill(&r, here) == fill(&own, its) && fill(&r, here).iter().any(|&w| w != 0), "{here}");
    }
    // With the registers it was written for, and where it says nothing of them, it stays as it is.
    let same = Bindings { srvs: vec![view(4, 0, 7, 11), view(5, 0, 42, 11), view(9, 0, 100, 2)], raw_srvs: vec![super::super::bindings::RawBuffer { register: 132, slot: 0, entry: 44, max_bytes: 16 }], ..nothing_bound() };
    assert!(own.with_registers_of(&same).lines == own.lines && own.with_registers_of(&same).renamed.is_empty());
    let silent = Recipe::read(text.split_once('\n').unwrap().1);
    assert!(silent.with_registers_of(&there).lines == silent.lines);
}

#[test]
fn a_step_of_a_half_float_is_not_counted() {
    let of = |v: [f32; 5]| v.map(f32::to_bits);
    assert_eq!(apart_when_kept(&of([1.0, 1.0, 1e-9, f32::NAN, 1e9]), &of([1.0009, 1.01, 2e-9, 1.0, f32::INFINITY])), (2, Some(3)));
}

#[test]
fn a_recipe_says_what_lies_where() {
    let r = Recipe::read("rounds 4\nroot 1 2 0x10 # a note\nsize b128 32\nb128 f 1 2\nb128 @4 = 7 8.0\nb128 @8+8*2 bits 4 4 = 0xf\nb128 @9+1*3 mod 2 8 1\nb128 @12 div 2 8 1\nsize s0 4 2\none s0\nedges s0\ns0 seq 5 1");
    assert_eq!((r.rounds, r.root[&(1, 2)]), (4, 16));
    let b = r.thing("b128", Kind::Constants, false, false, 0);
    let w = r.fill("b128", &b, 0);
    assert_eq!((w.len(), w[4], w[5]), (32, 7, 8f32.to_bits()));
    assert!((1.0..=2.0).contains(&f32::from_bits(w[6])) && w[8] & 0xf0 == 0xf0 && w[9..13] == [1, 9, 1, 1]);
    let s = r.thing("s0", Kind::Texture { dimension: 2, one: false }, false, false, 0);
    assert!(s.edges == [(0, usize::MAX)] && s.format() == DXGI_FORMAT_R32_FLOAT);
    assert_eq!(r.fill("s0", &s, 0), (5..13).collect::<Vec<_>>());
    assert_eq!([0.0, -1.0, 1.5, 65504.0, 1e9, f32::NEG_INFINITY, 1e-9, 6.103_515_6e-5].map(half), [0, 0xbc00, 0x3e00, 0x7bff, 0x7bff, 0xfc00, 0, 0x0400]);
    assert!(half(f32::NAN) & 0x7fff > 0x7c00);
    assert_eq!(Recipe::read("rounded 2 4\ns0 = 1").rounded, ["target 2", "target 4"]);
    let r = Recipe::read("first 2\neach u0\nhalf s1\nwrong b132 134 602");
    assert!(r.first == 2 && r.each == Some(vec!["u0".to_owned()]) && r.lines.len() == 2);
    let s = r.thing("s1", Kind::Texture { dimension: 2, one: false }, false, false, 0);
    assert_eq!((s.format(), s.texel(), s.words()), (DXGI_FORMAT_R16G16B16A16_FLOAT, 8, 64 * 64 * 4));
    // The same values for the same round, others for another.
    assert!(r.fill("b128", &b, 1) == r.fill("b128", &b, 1) && w != r.fill("b128", &b, 1));
    assert_eq!(apart(&[1, 0x7fc0_0000, 5], &[1, 0xffc0_0001, 7]), Some((1, 2, 2)));
    assert_eq!(other_bits(&[1, 0x7fc0_0000, 5], &[1, 0xffc0_0001, 7]), Some((2, u64::MAX, 1)));
    assert!(other_bits(&[1, 0x7fc0_0000], &[1, 0x7fc0_0000]).is_none() && Recipe::read("exact u0").thing("u0", Kind::Typed { one: false }, false, true, 0).exact);
}
