//! Turns the list of pipelines Mandy ships into the list this engine compiles before play.
//!
//! Both say the same of a pipeline: which programs it has, by a digest of the console's containers, and the states it draws with. Neither has a
//! byte of a program in it. So this engine needs no list of its own: `render.pipelines` is made on the player's PC out of `pipeline-recipes.bin`,
//! in about a second, with no card and no file of the game.
//!
//! * `pipeline-recipes.bin` (`LNPRCP01`): docs/pipeline-recipes.md and `crates/leonida-gpu/src/pipeline/known/recipes.rs` of the repository.
//! * `render.pipelines` (`LNPSOS01`): `crates/leonida-native-pc/src/render/created.rs`.
//!
//! What is not alike in the two:
//!
//! * **Digests.** One has the whole BLAKE3 of a container, the other its first eight bytes, read big endian.
//! * **Formats.** Mandy writes a state down as its own renderer makes it: with the format that stands in for one a PC does not have, or the card does
//!   not draw to. This engine finds a pipeline by what the game says, and puts something in for a format later. So the game's own formats are put back
//!   ([`State::as_the_game_says`], [`State::shared_exponent`]).
//! * **Quad masks.** Mandy lists the form of a pipeline that leaves out pixels of each four by itself. Here the plain form alone is listed, and which
//!   of them are compiled in the other form too is `render/ahead.rs`' to say.
//! * **What Mandy made for itself** (a pipeline once more, for other targets than the game named) is nothing the game asks this engine for.
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{Read, Write};
use std::path::Path;

/// In front of Mandy's file: what it is, and which version.
const RECIPES: &[u8; 6] = b"LNPRCP";
const RECIPES_VERSION: &[u8; 2] = b"01";
/// In front of the engine's.
const LIST: &[u8; 8] = b"LNPSOS01";
/// In front of a pack of programs (`render/pack.rs`), the length of its head, and of what it says of each program.
const PACK: &[u8; 8] = b"LNPACK02";
const PACK_HEAD: usize = 16;
const PACK_ENTRY: usize = 56;

/// Stages, by their numbers in both lists.
const VERTEX: u8 = 0;
const PIXEL: u8 = 1;
const COMPUTE: u8 = 5;
const MESH: u8 = 7;
/// On a stage's number in Mandy's list: with the quad mask; a word stands behind the digest then.
const MASKED: u8 = 0x80;
/// The longest name of a vertex value that is taken.
const NAME: usize = 64;

/// The numbers of a state in Mandy's list, all of 32 bits, and where they stand.
const NUMBERS: usize = 120;
const TARGET_BLENDS: usize = 2;
const TARGET_BLEND: usize = 10;
const FIRST_WRITE_MASK: usize = TARGET_BLENDS + 9;
const SAMPLE_MASK: usize = TARGET_BLENDS + 8 * TARGET_BLEND;
const RASTERIZER: usize = SAMPLE_MASK + 1;
const DEPTH_BIAS: usize = RASTERIZER + 3;
const DEPTH: usize = RASTERIZER + 9;
const STRIP_CUT: usize = DEPTH + 14;
const TOPOLOGY: usize = STRIP_CUT + 1;
const TARGETS: usize = TOPOLOGY + 1;
const DEPTH_FORMAT: usize = TARGETS + 9;
const SAMPLES: usize = DEPTH_FORMAT + 1;

/// Formats, as DXGI numbers them; the first is the console's alone.
const D16_S8: u32 = 118;
const D24_S8: u32 = 45;
const D32_S8: u32 = 20;
const D16: u32 = 55;
const RGBA8: u32 = 28;
const B5G5R5A1: u32 = 86;
const B4G4R4A4: u32 = 115;
const RGBA16F: u32 = 10;
const R9G9B9E5: u32 = 67;

/// A program: its stage and what it is called.
type Program = (u8, u64);

/// The states of a pipeline that draws, as Mandy's list has them.
#[derive(Clone)]
struct State {
    depth_bounds: bool,
    /// The bits of the depth bias' clamp and slope.
    clamp_and_slope: [u32; 2],
    numbers: [u32; NUMBERS],
    /// The vertex layout: each value's name and six words.
    inputs: Vec<(Vec<u8>, [u32; 6])>,
}

struct Recipe {
    /// Mandy's renderer made it in the game; the game never did.
    learned: bool,
    masked: bool,
    /// By rising stage.
    programs: Vec<Program>,
    state: Option<State>,
}

/// What came of a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turned {
    /// Pipelines in Mandy's list, and in the engine's.
    pub read: usize,
    pub written: usize,
    /// Different programs in the engine's.
    pub programs: usize,
    /// Forms with the quad mask: their plain form is listed.
    pub masked: usize,
    /// Said more than once, once those and the formats are put right.
    pub again: usize,
    /// Pipelines whose depth, and whose targets, are in the game's own format again.
    pub depths: usize,
    pub targets: usize,
    /// Listed a second time with a target of another format, because nothing says which of the two the game draws to.
    pub either: usize,
    /// Left out, and why.
    pub left_out: BTreeMap<&'static str, usize>,
}

impl fmt::Display for Turned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Turned { read, written, programs, masked, again, depths, targets, either, left_out } = self;
        write!(f, "{written} pipelines of {programs} programs, from {read} recipes ({masked} with the quad mask, whose plain form is listed; {again} said twice; ")?;
        write!(f, "the game's own format put back in {depths} depths and {targets} targets; {either} listed with either format")?;
        left_out.iter().try_for_each(|(why, n)| write!(f, "; {n} left out: {why}"))?;
        write!(f, ")")
    }
}

/// How much of a list a pack of programs has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lacking {
    pub programs: usize,
    /// Of these the pack has none.
    pub without: usize,
    /// Pipelines that have one of those: they cannot be made.
    pub pipelines: usize,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (head, rest) = self.0.split_at_checked(n).ok_or("it ends too early")?;
        self.0 = rest;
        Ok(head)
    }

    fn some<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().expect("so many"))
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.some::<1>()?[0])
    }

    fn word(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.some()?))
    }

    fn words<const N: usize>(&mut self) -> Result<[u32; N], String> {
        let mut words = [0; N];
        for w in &mut words {
            *w = self.word()?;
        }
        Ok(words)
    }

    fn yes_or_no(&mut self) -> Result<bool, String> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("{other} where 0 or 1 belongs")),
        }
    }
}

impl State {
    fn read(r: &mut Reader<'_>) -> Result<State, String> {
        let state = State { depth_bounds: r.yes_or_no()?, clamp_and_slope: r.words()?, numbers: r.words()?, inputs: Vec::new() };
        let bytes = (0..8).map(|t| TARGET_BLENDS + t * TARGET_BLEND + 9).chain([DEPTH + 4, DEPTH + 5]);
        if bytes.into_iter().any(|at| state.numbers[at] > 0xff) || state.numbers[TARGETS] > 8 {
            return Err("a number too large for its place".into());
        }
        let inputs = (0..r.byte()?).map(|_| {
            let long = usize::from(r.byte()?);
            let name = r.take(long)?;
            if !(1..=NAME).contains(&long) || !name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                return Err("a vertex value whose name is none".to_string());
            }
            Ok((name.to_vec(), r.words()?))
        });
        Ok(State { inputs: inputs.collect::<Result<_, _>>()?, ..state })
    }

    fn targets(&self) -> &[u32] {
        &self.numbers[TARGETS + 1..][..self.numbers[TARGETS] as usize]
    }

    /// Puts back the formats the game says, where the one that stands for it tells which that is; whether that was the depth's, and a target's.
    ///
    /// Counted over the 83,510 pipelines the game created in one run, as it said them: it has no depth of 24 bits (992 have [`D16_S8`]), and targets
    /// like these are always the ones here (510, 144 and 1 pipelines).
    fn as_the_game_says(&mut self) -> (bool, bool) {
        const TELLING: [(&[u32], u32, usize, u32); 3] = [
            (&[RGBA8, 56], D16, 0, B5G5R5A1),
            (&[61, RGBA8], D32_S8, 1, B5G5R5A1),
            (&[41, RGBA8, 62], 0, 1, B4G4R4A4),
        ];
        // (A bias is in steps of the depth, and Mandy counts 256 of its steps for one of the game's.)
        let bias = self.numbers[DEPTH_BIAS] as i32;
        let depth = self.numbers[DEPTH_FORMAT] == D24_S8 && bias % 256 == 0;
        if depth {
            self.numbers[DEPTH_FORMAT] = D16_S8;
            self.numbers[DEPTH_BIAS] = (bias / 256) as u32;
        }
        let told = TELLING.iter().find(|t| t.0 == self.targets() && t.1 == self.numbers[DEPTH_FORMAT]);
        if let Some(&(.., at, format)) = told {
            self.numbers[TARGETS + 1 + at] = format;
        }
        (depth, told.is_some())
    }

    /// The other one this may be: a pass over the screen that writes four channels to [`RGBA16F`], or three to [`R9G9B9E5`], which Mandy has as the
    /// same. The game has the second only with programs that also write three channels of the first (12 of 60 such in that run), so with those both are
    /// listed. `with_three`: whether the list has that one.
    fn shared_exponent(&self, with_three: impl FnOnce(&State) -> bool) -> Option<State> {
        if self.targets() != [RGBA16F] || self.numbers[DEPTH_FORMAT] != 0 || self.numbers[FIRST_WRITE_MASK] != 0xf {
            return None;
        }
        let mut other = self.clone();
        other.numbers[FIRST_WRITE_MASK] = 7;
        if !with_three(&other) {
            return None;
        }
        other.numbers[FIRST_WRITE_MASK] = 0xf;
        other.numbers[TARGETS + 1] = R9G9B9E5;
        Some(other)
    }

    /// The parts of D3D12's description of a pipeline, each a type, a length and its bytes. (What is not a number, the room between them, is nought.)
    fn write(&self, out: &mut Vec<u8>) {
        let n = &self.numbers;
        let mut part = |kind: u32, words: &[u32]| {
            out.extend(kind.to_le_bytes());
            out.extend((4 * words.len() as u32).to_le_bytes());
            words.iter().for_each(|w| out.extend(w.to_le_bytes()));
        };
        part(8, &n[..SAMPLE_MASK]);
        part(9, &n[SAMPLE_MASK..][..1]);
        let [clamp, slope] = self.clamp_and_slope;
        part(10, &[&n[RASTERIZER..][..4], &[clamp, slope], &n[RASTERIZER + 4..][..5]].concat());
        let stencil_masks = n[DEPTH + 4] | n[DEPTH + 5] << 8;
        part(21, &[&n[DEPTH..][..4], &[stencil_masks], &n[DEPTH + 6..][..8], &[u32::from(self.depth_bounds)]].concat());
        part(13, &n[STRIP_CUT..][..1]);
        part(14, &n[TOPOLOGY..][..1]);
        part(15, &[&n[TARGETS + 1..][..8], &n[TARGETS..][..1]].concat());
        part(16, &n[DEPTH_FORMAT..][..1]);
        part(17, &n[SAMPLES..][..2]);
        if !self.inputs.is_empty() {
            let mut layout = (self.inputs.len() as u32).to_le_bytes().to_vec();
            for (name, words) in &self.inputs {
                layout.extend((name.len() as u32).to_le_bytes());
                layout.extend(name);
                words.iter().for_each(|w| layout.extend(w.to_le_bytes()));
            }
            out.extend(12u32.to_le_bytes());
            out.extend((layout.len() as u32).to_le_bytes());
            out.extend(layout);
        }
    }
}

impl Recipe {
    fn read(entry: &[u8]) -> Result<Recipe, String> {
        let mut r = Reader(entry);
        let learned = r.yes_or_no()?;
        // (Under which settings it was seen, and what Mandy calls it.)
        r.take(2 + 16)?;
        let (mut programs, mut masked) = (Vec::new(), false);
        for _ in 0..r.byte()? {
            let stage = r.byte()?;
            let digest = r.some::<32>()?;
            if stage & MASKED != 0 {
                masked = true;
                r.word()?;
            }
            programs.push((stage & !MASKED, u64::from_be_bytes(*digest.first_chunk().expect("thirty-two are more"))));
        }
        programs.sort_unstable();
        let state = if r.yes_or_no()? { Some(State::read(&mut r)?) } else { None };
        if !r.0.is_empty() {
            return Err("more behind it than belongs there".into());
        }
        Ok(Recipe { learned, masked, programs, state })
    }

    /// Why the engine has no such pipeline. (Its reader refuses a whole list for one of these.)
    fn unlike(&self) -> Option<&'static str> {
        let stages: Vec<u8> = self.programs.iter().map(|p| p.0).collect();
        match (&*stages, &self.state) {
            _ if self.learned && !self.masked => Some("made by Mandy for other targets than the game's"),
            ([COMPUTE], None) | ([VERTEX | MESH] | [VERTEX, PIXEL] | [PIXEL, MESH], Some(_)) => None,
            ([COMPUTE], Some(_)) | (_, None) => Some("programs and states that do not belong together"),
            _ => Some("stages this engine does not have"),
        }
    }
}

/// A pipeline as the engine's list has it, without its length.
fn record(programs: &[Program], state: Option<&State>) -> Vec<u8> {
    let mut out = vec![programs.len() as u8];
    for (stage, hash) in programs {
        out.push(*stage);
        out.extend(hash.to_le_bytes());
    }
    // (How the game passes it: in parts, or as D3D12's one description of a compute pipeline.)
    out.push(u8::from(state.is_some()));
    if let Some(state) = state {
        state.write(&mut out);
    }
    out
}

/// The engine's list out of the bytes of Mandy's. Mandy's is taken whole or not at all.
pub fn turn(recipes: &[u8]) -> Result<(Vec<u8>, Turned), String> {
    let versioned = recipes.strip_prefix(RECIPES).ok_or("not a list of Mandy's pipelines")?;
    let mut r = Reader(versioned.strip_prefix(RECIPES_VERSION).ok_or("a list of Mandy's pipelines of a version that is not known here")?);
    let (mut out, mut turned) = (LIST.to_vec(), Turned::default());
    let (mut known, mut programs, mut screens) = (HashSet::new(), HashSet::new(), Vec::new());
    let mut list = |record: Vec<u8>, known: &mut HashSet<Vec<u8>>| {
        if known.contains(&record) {
            return false;
        }
        out.extend((record.len() as u32).to_le_bytes());
        out.extend(&record);
        known.insert(record)
    };
    let mut all = Vec::new();
    while !r.0.is_empty() {
        let recipe = r.word().and_then(|long| Recipe::read(r.take(long as usize)?));
        all.push(recipe.map_err(|why| format!("recipe {}: {why}", all.len()))?);
    }
    turned.read = all.len();
    // (Behind the plain ones, so that only what nobody else lists is listed for them.)
    all.sort_by_key(|recipe| recipe.masked);
    for mut recipe in all {
        if let Some(why) = recipe.unlike() {
            *turned.left_out.entry(why).or_default() += 1;
            continue;
        }
        turned.masked += usize::from(recipe.masked);
        let (depth, target) = recipe.state.as_mut().map_or((false, false), State::as_the_game_says);
        if !list(record(&recipe.programs, recipe.state.as_ref()), &mut known) {
            turned.again += usize::from(!recipe.masked);
            continue;
        }
        turned.depths += usize::from(depth);
        turned.targets += usize::from(target);
        programs.extend(recipe.programs.iter().copied());
        if let Some(state) = recipe.state.filter(|s| s.targets() == [RGBA16F]) {
            screens.push((recipe.programs, state));
        }
    }
    for (programs, state) in screens {
        if let Some(other) = state.shared_exponent(|three| known.contains(&record(&programs, Some(three)))) {
            turned.either += usize::from(list(record(&programs, Some(&other)), &mut known));
        }
    }
    (turned.written, turned.programs) = (known.len(), programs.len());
    Ok((out, turned))
}

/// Makes the engine's list at `list` out of Mandy's at `recipes`, and says whether it is another one than before.
///
/// Whoever reads it meanwhile, or after the power went, has the old one or the new one whole. One that is right already is not touched: a list with
/// another date has the engine look at every pipeline again (`render/prepare.rs`). On an error what was there stays.
pub fn make(recipes: &Path, list: &Path) -> Result<(Turned, bool), String> {
    let of = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let shipped = std::fs::read(recipes).map_err(|e| of(recipes, e))?;
    let (bytes, turned) = turn(&leonida_packed::plain(&shipped).map_err(|e| of(recipes, e))?).map_err(|why| format!("{}: {why}", recipes.display()))?;
    if turned.written == 0 {
        return Err(format!("{}: there is no pipeline in it", recipes.display()));
    }
    if std::fs::read(list).is_ok_and(|have| have == bytes) {
        return Ok((turned, false));
    }
    let mut beside = list.as_os_str().to_owned();
    beside.push(".part");
    let beside = Path::new(&beside);
    let write = || {
        let mut file = std::fs::File::create(beside)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(beside, list)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(beside);
        of(list, e)
    })?;
    Ok((turned, true))
}

/// The usual programs a pack has. Only its table is read.
fn packed(pack: &Path) -> Result<HashSet<Program>, String> {
    let of = |e: std::io::Error| format!("{}: {e}", pack.display());
    let mut file = std::fs::File::open(pack).map_err(of)?;
    let long = file.metadata().map_err(of)?.len();
    let mut head = [0; PACK_HEAD];
    file.read_exact(&mut head).map_err(of)?;
    let table = PACK_ENTRY * u32::from_le_bytes(*head[8..].first_chunk().expect("eight are more")) as usize;
    if !head.starts_with(PACK) || (PACK_HEAD + table) as u64 > long {
        return Err(format!("{}: no pack of programs, or not all of one", pack.display()));
    }
    let mut all = vec![0; table];
    file.read_exact(&mut all).map_err(of)?;
    let usual = |e: &[u8]| {
        let stage = match e[8] {
            1 => VERTEX,
            2 => PIXEL,
            3 => COMPUTE,
            4 => MESH,
            _ => return None,
        };
        (e[9] == 0).then(|| (stage, u64::from_le_bytes(*e.first_chunk().expect("fifty-six are more"))))
    };
    Ok(all.chunks_exact(PACK_ENTRY).filter_map(usual).collect())
}

/// How many of the programs of the engine's list `list` the pack at `pack` does not have.
pub fn lacking(list: &[u8], pack: &Path) -> Result<Lacking, String> {
    let have = packed(pack)?;
    let mut r = Reader(list.strip_prefix(LIST).ok_or("not a list of this engine's pipelines")?);
    let (mut all, mut without, mut pipelines) = (HashSet::new(), HashSet::new(), 0);
    while !r.0.is_empty() {
        let long = r.word()?;
        let mut record = Reader(r.take(long as usize)?);
        let mut whole = true;
        for _ in 0..record.byte()? {
            let program = (record.byte()?, u64::from_le_bytes(record.some()?));
            all.insert(program);
            if !have.contains(&program) {
                without.insert(program);
                whole = false;
            }
        }
        pipelines += usize::from(!whole);
    }
    Ok(Lacking { programs: all.len(), without: without.len(), pipelines })
}
