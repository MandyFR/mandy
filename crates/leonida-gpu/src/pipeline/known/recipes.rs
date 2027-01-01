// Mandy's `crates/leonida-gpu/src/pipeline/known/recipes.rs`, as it was before the fork (tag avant-fork-0912).
//! `pipeline-recipes.bin`: the descriptions of the pipelines our own tours of the map made, shipped so that a new
//! player's first `leonida warm` makes them before the game starts, from the player's own copy, on the player's card.
//!
//! The book ([`super`]) holds two kinds of things: the title's shader containers (`known-shaders.bin`), which never
//! leave the PC that recorded them, and one record per pipeline (`known-pipelines.bin`, `learned-pipelines.bin`)
//! that names its shaders by the BLAKE3 of their containers. A recipe is such a record and nothing else, checked
//! field by field ([`check_record`]): the 16-byte key, the shaders' count, per shader its stage number (bit 7: a
//! masked twin, followed by its form's row as a `u32`) and the 32-byte hash of its container, then whether a
//! graphics state follows, and that state as the book writes it (depth bounds, depth bias clamp and slope, the
//! blend, rasterizer, depth-stencil, strip cut, topology, target and depth formats, sample mask, count and quality,
//! and the input layout: semantic names, indices, formats, slots, offsets, classes, step rates). A record with a
//! byte more, a value the book would not write back the same, or a semantic name that is not a plain identifier is
//! refused. No container, translation, compiled pipeline or driver cache is read by the export.
//!
//! The player's start ([`plan`], then [`Seeder`]): the recipes whose keys the player's book lacks, under the
//! player's settings ([`super::super::tags::matches`]), are put into the player's book once the containers they
//! name were found by hash in the player's own copy of the title (`shaders.rpf`, which `leonida shaders` already
//! translates before the warm-up); `leonida warm` then makes them as any book entry. A recipe whose container is not
//! found is counted and left out.
//!
//! File: [`MAGIC`], then per recipe `u32` length (of what follows), `u8` origin (0 the book, 1 learned in the game),
//! `u16` tags ([`super::super::tags`], 0 for none) and the record; sorted by key, one record per key. An export
//! can take such files back as inputs beside folders ([`merge_bytes`]), so a shipped list grows with new books.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use super::{GraphicsState, LEARNED, MASKED, PIPELINES, SHADERS, STAGES, walk_entries_read, walk_shaders, walk_shaders_read};
use crate::pipeline::tags;

/// Leonida: the recipes an earlier start could not put into the book (a container they name was not in the
/// player's `shaders.rpf`), one key in hex a line. [`plan`] passes over them, so a start does not read and hash the
/// whole archive again for recipes it cannot use; removing the file makes the next start look again.
///
/// Leonida (this base): the first line is [`SOURCE`] and the print of the shader files the start looked through
/// ([`plan_from`]'s `source`). The keys hold only for those files: under another print, or in a file without that
/// line (written before it), none is passed over, and the next start that leaves recipes out writes the file again.
/// A start that looked in the wrong folder (no `shaders.rpf`) once made every shipped recipe "missing" for good.
const MISSING: &str = "recipes-missing.txt";
/// The start of [`MISSING`]'s first line, before the print of the shader files.
const SOURCE: &str = "source ";
/// Below this many containers wanted, [`Seeder::finish`] does not judge the share found (a few recipes whose
/// containers are only in the title's executable or libraries are left out at every start, and noted).
const FEW_WANTED: usize = 1000;

/// The shipped file's name, beside the executable.
pub const FILE: &str = "pipeline-recipes.bin";
/// The first bytes of the file.
pub const MAGIC: &[u8; 8] = b"LNPRCP01";
/// The starts of the title's shader formats: an export holding one of them anywhere is refused.
const FORBIDDEN: [&[u8]; 4] = [b"DXBC", b"XBCH", b"FSSM", b"\x03\x02\x23\x07"];
/// The longest semantic name taken.
const NAME_MAX: usize = 64;

/// One pipeline's description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub key: [u8; 16],
    /// Learned in the game (`learned-pipelines.bin`), not created by the title.
    pub learned: bool,
    pub tags: u16,
    /// The record, as the book holds it.
    record: Vec<u8>,
    /// Each shader's stage number (without the masked bit) and container hash.
    shaders: Vec<(u8, [u8; 32])>,
}

impl Recipe {
    /// Each shader's stage number and container hash.
    pub fn shaders(&self) -> &[(u8, [u8; 32])] {
        &self.shaders
    }

    /// Whether it is made under the settings `current`.
    pub fn matches(&self, current: u16) -> bool {
        tags::matches(self.tags, current)
    }
}

/// The shaders a book record names (stage without the masked bit, container hash) if the record holds the
/// fields of a recipe and nothing else (module documentation); `None` otherwise.
pub fn check_record(record: &[u8]) -> Option<Vec<(u8, [u8; 32])>> {
    let (_, rest) = record.split_first_chunk::<16>()?;
    let (&count, mut rest) = rest.split_first()?;
    if count == 0 || usize::from(count) > STAGES.len() {
        return None;
    }
    let mut shaders = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let (&stage, after) = rest.split_first()?;
        if stage & !MASKED >= STAGES.len() as u8 {
            return None;
        }
        let (hash, after) = after.split_first_chunk::<32>()?;
        rest = after;
        if stage & MASKED != 0 {
            let (_, after) = rest.split_first_chunk::<4>()?;
            rest = after;
        }
        shaders.push((stage & !MASKED, *hash));
    }
    let (&graphics, rest) = rest.split_first()?;
    match graphics {
        0 if rest.is_empty() => {}
        1 => {
            let g = GraphicsState::get(rest)?;
            let plain = |name: &[u8]| {
                !name.is_empty() && name.len() <= NAME_MAX && name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
            };
            if !g.names.iter().all(|n| plain(n.as_bytes())) {
                return None;
            }
            let mut again = Vec::with_capacity(rest.len());
            g.put(&mut again);
            if again != rest {
                return None;
            }
        }
        _ => return None,
    }
    Some(shaders)
}

/// What [`export`] wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exported {
    pub written: usize,
    /// Records of a key already taken (from an earlier input or the book before the learned list).
    pub duplicates: usize,
    /// Records refused by [`check_record`], and a recipes file's recipes of an unknown origin.
    pub refused: usize,
}

/// What an export merges ([`merge_bytes`]).
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    /// A pipeline cache folder (`cache-2/pipelines`): its book and learned list, with its `pipeline-tags.txt`.
    Folder(&'a Path),
    /// A recipes file written by an earlier export (`pipeline-recipes.bin`), the shipped one included.
    Recipes(&'a [u8]),
}

/// The file's bytes from the pipeline cache folders `dirs` (each a `cache-2/pipelines`): [`merge_bytes`] of
/// folders alone.
pub fn export_bytes(dirs: &[&Path]) -> (Vec<u8>, Exported) {
    let inputs: Vec<Input> = dirs.iter().map(|d| Input::Folder(d)).collect();
    merge_bytes(&inputs).expect("a folder never fails to read")
}

/// The file's bytes from `inputs`, in order: the records of each folder's `known-pipelines.bin` and
/// `learned-pipelines.bin` (the book before the learned list) and the recipes of each recipes file, each checked
/// ([`check_record`]; a file's recipe of an unknown origin is refused too), one per key (the first met), keyed as
/// [`read`] keys them (a masked twin under the key the game gives its variant, so the same pipeline from a book
/// and from a file is one recipe), with the tags merged over every input: a folder's `pipeline-tags.txt`, a file's
/// own tags. Reads nothing else: not `known-shaders.bin`. A recipes file that does not cut into recipes (its first
/// bytes, a length cut short) is an error.
pub fn merge_bytes(inputs: &[Input]) -> Result<(Vec<u8>, Exported), String> {
    let mut tags_of: HashMap<[u8; 16], u16> = HashMap::new();
    for input in inputs {
        if let Input::Folder(dir) = input {
            for (key, entry) in tags::parse(&std::fs::read_to_string(dir.join(tags::FILE)).unwrap_or_default()) {
                *tags_of.entry(super::id_of(&key)).or_default() |= entry.tags;
            }
        }
    }
    let mut all: BTreeMap<[u8; 16], (bool, u16, Vec<u8>)> = BTreeMap::new();
    let mut counts = Exported::default();
    // `origin`: 0 the book, 1 learned in the game; a file's other origins are refused.
    let mut take = |origin: u8, tags: u16, record: &[u8]| {
        if origin > 1 || check_record(record).is_none() {
            counts.refused += 1;
            return;
        }
        let record = keyed_as_read(record);
        let key = *record.first_chunk::<16>().expect("checked");
        match all.entry(key) {
            std::collections::btree_map::Entry::Occupied(mut o) => {
                counts.duplicates += 1;
                o.get_mut().1 |= tags;
            }
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert((origin == 1, tags, record));
            }
        }
    };
    for input in inputs {
        match input {
            Input::Folder(dir) => {
                for (file, origin) in [(PIPELINES, 0), (LEARNED, 1)] {
                    walk_entries_read(&dir.join(file), |_, record| {
                        let tags = record.first_chunk::<16>().and_then(|k| tags_of.get(k)).copied().unwrap_or(0);
                        take(origin, tags, record);
                    });
                }
            }
            Input::Recipes(bytes) => {
                for (origin, tags, record) in entries(&plain(bytes)?)? {
                    take(origin, tags, record);
                }
            }
        }
    }
    let mut out = MAGIC.to_vec();
    for (key, (learned, tags, record)) in &all {
        out.extend((3 + record.len() as u32).to_le_bytes());
        out.push(u8::from(*learned));
        out.extend((tags | tags_of.get(key).copied().unwrap_or(0)).to_le_bytes());
        out.extend(record);
    }
    counts.written = all.len();
    Ok((out, counts))
}

/// Writes [`export_bytes`] of `dirs` to `out`: [`export_inputs`] of folders alone.
pub fn export(dirs: &[&Path], out: &Path) -> std::io::Result<Exported> {
    let inputs: Vec<Input> = dirs.iter().map(|d| Input::Folder(d)).collect();
    export_inputs(&inputs, out)
}

/// Writes [`merge_bytes`] of `inputs` to `out`, after reading what is to be written back as a player's start would
/// ([`read`]) and looking for the start of a shader container anywhere in it: either refuses the whole file.
pub fn export_inputs(inputs: &[Input], out: &Path) -> std::io::Result<Exported> {
    let invalid = |why: String| std::io::Error::new(std::io::ErrorKind::InvalidData, why);
    let (bytes, counts) = merge_bytes(inputs).map_err(invalid)?;
    let back = read(&bytes).map_err(invalid)?;
    if back.len() != counts.written {
        return Err(invalid("the file does not read back whole".into()));
    }
    if let Some(magic) = FORBIDDEN.iter().find(|m| bytes.windows(m.len()).any(|w| w == **m)) {
        return Err(invalid(format!("the bytes {magic:02x?} of a shader format are in the file: not written")));
    }
    // Written beside, then renamed: a file cut short by a crash is never read.
    let part = out.with_extension("part");
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, out)?;
    Ok(counts)
}

/// The recipes of a file's bytes, pressed (as a release ships them) or not; the whole file is refused if any part of it is not
/// a recipe.
pub fn read(bytes: &[u8]) -> Result<Vec<Recipe>, String> {
    let bytes = &*plain(bytes)?;
    let mut all = Vec::new();
    for (origin, tags, record) in entries(bytes)? {
        if origin > 1 {
            return Err(format!("recipe {}: origin {origin}", all.len()));
        }
        let shaders = check_record(record).ok_or_else(|| format!("recipe {}: not a pipeline record", all.len()))?;
        let record = keyed_as_read(record);
        all.push(Recipe { key: *record.first_chunk::<16>().expect("checked"), learned: origin == 1, tags, record, shaders });
    }
    Ok(all)
}

/// The bytes of a file as an export writes them: what a release ships is pressed (`leonida-packed`).
pub fn plain(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    leonida_packed::plain(bytes).map_err(|e| format!("a pressed file that does not open: {e}"))
}

/// A file's entries (origin, tags, record), cut by their lengths and nothing more checked; an error if the bytes
/// do not cut into entries (its first bytes, a length or an entry cut short, an entry without its tags).
fn entries(bytes: &[u8]) -> Result<Vec<(u8, u16, &[u8])>, String> {
    let mut rest = bytes.strip_prefix(MAGIC).ok_or("not a pipeline recipes file (its first bytes)")?;
    let mut all = Vec::new();
    while !rest.is_empty() {
        let (len, after) = rest.split_first_chunk::<4>().ok_or("a length cut short")?;
        let len = u32::from_le_bytes(*len) as usize;
        let (entry, after) = after.split_at_checked(len).ok_or("a recipe cut short")?;
        rest = after;
        let (&origin, entry) = entry.split_first().ok_or("an empty recipe")?;
        let (tags, record) = entry.split_first_chunk::<2>().ok_or("a recipe without tags")?;
        all.push((origin, u16::from_le_bytes(*tags), record));
    }
    Ok(all)
}

/// A checked record under the key [`read`] gives it. Leonida (this base, A2): a masked twin (Mandy's record of a
/// pipeline's masked variant, under her own key) is made as the quad mask variant of its pipeline, and keyed as the
/// game keys that variant ([`quad_variant_key`]): the game finds it in the learned list instead of learning it
/// again, and the precompile's mark is under the key a draw asks for (review A m1).
fn keyed_as_read(record: &[u8]) -> Vec<u8> {
    let mut record = record.to_vec();
    if let Some(key) = quad_variant_key(&record) {
        record[..16].copy_from_slice(&key);
    }
    record
}

/// Leonida (this base, A2): the key the game gives the quad mask variant a masked twin `record` is made as:
/// `make::quad_key` of the key of its shaders and state (`make::key_of`, the mask bit and the row left out). `None`
/// for a record that is no masked twin, or whose state does not read.
fn quad_variant_key(record: &[u8]) -> Option<[u8; 16]> {
    let count = *record.get(16)?;
    let (mut at, mut masked, mut shaders) = (17, false, Vec::new());
    for _ in 0..count {
        let stage = *record.get(at)?;
        let hash: [u8; 32] = record.get(at + 1..at + 33)?.try_into().ok()?;
        let name = *STAGES.get(usize::from(stage & !MASKED))?;
        shaders.push((name, blake3::Hash::from_bytes(hash).to_hex()[..16].to_owned()));
        at += 33;
        if stage & MASKED != 0 {
            masked = true;
            at += 4;
        }
    }
    if !masked {
        return None;
    }
    let g = match *record.get(at)? {
        1 => Some(GraphicsState::get(record.get(at + 1..)?)?),
        _ => None,
    };
    let base = super::super::make::key_of(shaders.iter().map(|(stage, hash)| (*stage, hash.as_str())), g.as_ref());
    Some(super::id_of(&super::super::make::quad_key(&base)))
}

/// What a start does with the recipes ([`plan`]).
#[derive(Debug, Default)]
pub struct Plan {
    /// To put into the book once their containers are found.
    pub recipes: Vec<Recipe>,
    /// In the player's book (or learned list) already.
    pub known: usize,
    /// Seen only under other settings than the player's.
    pub other_settings: usize,
    /// Learned in the game, with `LEONIDA_PIPELINE_LEARN=0` here (the warm-up would not read them).
    pub learned_off: usize,
    /// The containers to find, by hash, with the stage number they are filed under.
    pub need: HashMap<[u8; 32], u8>,
    /// Passed over: an earlier start found a container they name missing ([`MISSING`]), in the same shader files.
    pub missing_before: usize,
    /// Leonida (this base): the print of the shader files the containers are looked for in ([`plan_from`]).
    pub source: String,
}

/// Which of `recipes` the book in `dir` lacks under the settings `current` ([`tags::matches`]), and the containers
/// they name that its `known-shaders.bin` lacks. `learn`: whether the learned ones are taken
/// (`LEONIDA_PIPELINE_LEARN`).
pub fn plan(dir: &Path, recipes: Vec<Recipe>, current: u16, learn: bool) -> Plan {
    plan_from(dir, recipes, current, learn, "")
}

/// Leonida (this base): [`plan`] for containers looked for in the shader files whose print is `source` (the
/// player's `shaders.rpf` or game folder: their paths and sizes). The recipes noted missing ([`MISSING`]) are passed
/// over only when they were noted for the same `source`.
pub fn plan_from(dir: &Path, recipes: Vec<Recipe>, current: u16, learn: bool, source: &str) -> Plan {
    let mut keys = HashSet::new();
    for file in [PIPELINES, LEARNED] {
        walk_entries_read(&dir.join(file), |_, e| {
            keys.extend(e.first_chunk::<16>().copied());
        });
    }
    let missing = missing_noted(&std::fs::read_to_string(dir.join(MISSING)).unwrap_or_default(), source);
    let mut have = HashSet::new();
    walk_shaders(dir, |_, hash, _, _| {
        have.insert(hash);
    });
    let mut plan = Plan { source: source.to_owned(), ..Plan::default() };
    for recipe in recipes {
        if keys.contains(&recipe.key) {
            plan.known += 1;
        } else if missing.contains(&recipe.key) {
            plan.missing_before += 1;
        } else if !tags::matches(recipe.tags, current) {
            plan.other_settings += 1;
        } else if recipe.learned && !learn {
            plan.learned_off += 1;
        } else {
            for &(stage, hash) in &recipe.shaders {
                if !have.contains(&hash) {
                    plan.need.entry(hash).or_insert(stage);
                }
            }
            keys.insert(recipe.key);
            plan.recipes.push(recipe);
        }
    }
    plan
}

/// What [`Seeder::finish`] put into the book.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seeded {
    /// Recipes put into the book (or the learned list).
    pub imported: usize,
    /// Recipes left out: a container they name was not found.
    pub missing: usize,
    /// Containers added to `known-shaders.bin`.
    pub containers: usize,
    /// Leonida (this base): why the recipes left out were not noted as missing ([`Seeder::no_archive`], or almost
    /// none of the containers wanted found): the next start looks for them again.
    pub not_noted: Option<&'static str>,
}

/// Puts a [`Plan`] into the book of `dir`: the containers the plan needs are handed in as they are found
/// ([`Seeder::offer`], written to `known-shaders.bin` at once), then [`Seeder::finish`] appends the records whose
/// containers are all there. Run before the warm-up, while no game writes the book.
pub struct Seeder {
    dir: std::path::PathBuf,
    plan: Plan,
    found: HashSet<[u8; 32]>,
    shaders: std::io::BufWriter<std::fs::File>,
    /// Leonida (this base): no shader archive among the files looked through ([`Seeder::no_archive`]).
    no_archive: bool,
}

impl Seeder {
    pub fn new(dir: &Path, plan: Plan) -> std::io::Result<Seeder> {
        std::fs::create_dir_all(dir)?;
        // A run that died while writing leaves half an entry at the end of a book file; the game cuts it off
        // before it appends (`known.rs`), and so does this, or every entry written after it would not read back.
        let ends = [
            walk_shaders_read(dir, |_, _, _, _| {}),
            walk_entries_read(&dir.join(PIPELINES), |_, _| {}),
            walk_entries_read(&dir.join(LEARNED), |_, _| {}),
        ];
        for (file, end) in [SHADERS, PIPELINES, LEARNED].iter().zip(ends) {
            let path = dir.join(file);
            if let Some(end) = end
                && std::fs::metadata(&path).is_ok_and(|m| m.len() > end)
            {
                std::fs::OpenOptions::new().write(true).open(&path)?.set_len(end)?;
            }
        }
        let shaders =std::fs::OpenOptions::new().create(true).append(true).open(dir.join(SHADERS))?;
        Ok(Seeder {
            dir: dir.to_path_buf(),
            plan,
            found: HashSet::new(),
            shaders: std::io::BufWriter::new(shaders),
            no_archive: false,
        })
    }

    /// Leonida (this base): the files looked through hold no shader archive (`shaders.rpf`): what is left out is not
    /// noted as missing ([`MISSING`]), as the files were not the title's.
    pub fn no_archive(&mut self) {
        self.no_archive = true;
    }

    /// How many containers are still to be found.
    pub fn wanted(&self) -> usize {
        self.plan.need.len() - self.found.len()
    }

    /// A container of the player's copy: written down if a recipe needs it and it was not yet. Whether it was.
    pub fn offer(&mut self, container: &[u8]) -> std::io::Result<bool> {
        let hash = *blake3::hash(container).as_bytes();
        let Some(&stage) = self.plan.need.get(&hash) else { return Ok(false) };
        if !self.found.insert(hash) {
            return Ok(false);
        }
        let Ok(len) = u32::try_from(container.len()) else { return Ok(false) };
        // One entry in one piece.
        let mut entry = Vec::with_capacity(1 + 32 + 4 + container.len());
        entry.push(stage);
        entry.extend_from_slice(&hash);
        entry.extend_from_slice(&len.to_le_bytes());
        entry.extend_from_slice(container);
        self.shaders.write_all(&entry)?;
        Ok(true)
    }

    /// Writes the containers, then the records whose containers are all in the book now.
    pub fn finish(mut self) -> std::io::Result<Seeded> {
        self.shaders.flush()?;
        drop(self.shaders);
        let mut seeded = Seeded { containers: self.found.len(), ..Seeded::default() };
        let (mut book, mut learned, mut missing) = (Vec::new(), Vec::new(), String::new());
        for recipe in &self.plan.recipes {
            let there = recipe.shaders.iter().all(|(_, h)| !self.plan.need.contains_key(h) || self.found.contains(h));
            if !there {
                seeded.missing += 1;
                missing.push_str(&key_hex(&recipe.key));
                missing.push('\n');
                continue;
            }
            let to = if recipe.learned { &mut learned } else { &mut book };
            to.extend((recipe.record.len() as u32).to_le_bytes());
            to.extend(&recipe.record);
            seeded.imported += 1;
        }
        for (file, bytes) in [(PIPELINES, &book), (LEARNED, &learned)] {
            if !bytes.is_empty() {
                std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(file))?.write_all(bytes)?;
            }
        }
        seeded.not_noted = not_noted(self.no_archive, self.plan.need.len(), self.found.len());
        if !missing.is_empty() && seeded.not_noted.is_none() {
            let path = self.dir.join(MISSING);
            let header = format!("{SOURCE}{}", self.plan.source);
            let before = std::fs::read_to_string(&path).unwrap_or_default();
            if before.lines().next() == Some(header.as_str()) {
                std::fs::OpenOptions::new().append(true).open(&path)?.write_all(missing.as_bytes())?;
            } else {
                // Another print, or a file written before the print: its keys held for other files, written again.
                std::fs::write(&path, format!("{header}\n{missing}"))?;
            }
        }
        Ok(seeded)
    }
}

/// Leonida (this base): the keys of a [`MISSING`] file's `text` that hold for the shader files whose print is
/// `source`: none unless its first line is [`SOURCE`] and that print.
fn missing_noted(text: &str, source: &str) -> HashSet<[u8; 16]> {
    let mut lines = text.lines();
    match lines.next() {
        Some(first) if first.strip_prefix(SOURCE) == Some(source) => lines.filter_map(key_from_hex).collect(),
        _ => HashSet::new(),
    }
}

/// Leonida (this base): why the recipes left out by a start are not to be noted as missing ([`MISSING`]): no shader
/// archive among its files, or, of many containers wanted (`need`), less than 1 % found.
fn not_noted(no_archive: bool, need: usize, found: usize) -> Option<&'static str> {
    if no_archive {
        Some("no shaders.rpf in the files looked through")
    } else if need >= FEW_WANTED && found * 100 < need {
        Some("less than 1 % of the containers wanted were found")
    } else {
        None
    }
}

fn key_hex(key: &[u8; 16]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_from_hex(line: &str) -> Option<[u8; 16]> {
    let line = line.trim();
    if line.len() != 32 {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(line.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::sync::Arc;

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::PCSTR;

    use super::super::super::{Shader, make::Pending, shader};
    use super::super::{encode, id_of};
    use super::*;

    /// Hand-made stand-ins for containers: never a title's shader.
    const VERTEX: &[u8] = b"hand-made vertex stand-in, not a shader";
    const PIXEL: &[u8] = b"hand-made pixel stand-in, not a shader";
    const COMPUTE: &[u8] = b"hand-made compute stand-in, not a shader";

    fn state() -> GraphicsState {
        let mut g = GraphicsState { sample_mask: u32::MAX, ..Default::default() };
        g.rasterizer.DepthBias = 2;
        g.rasterizer.SlopeScaledDepthBias = 0.5;
        g.targets.NumRenderTargets = 1;
        g.targets.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;
        g.samples.Count = 1;
        g.names = vec![CString::new("POSITION").unwrap()];
        g.inputs = vec![D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(g.names[0].as_ptr().cast()),
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            ..Default::default()
        }];
        g
    }

    /// A pipeline cache folder whose book holds `book` and whose learned list holds `learned` (records as the
    /// game writes them, [`encode`]), with `tags` as its `pipeline-tags.txt`.
    #[allow(clippy::type_complexity)]
    fn folder(
        book: &[(&Pending, &[Arc<Shader>], Option<&GraphicsState>)],
        learned: &[(&Pending, &[Arc<Shader>], Option<&GraphicsState>)],
        tags: &str,
    ) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let mut known = HashSet::new();
        let mut new = [Vec::new(), Vec::new()];
        // Leonida (this base): the title's creations are no quad mask variant; the learned ones here are (`three`).
        for (p, shaders, g) in book {
            encode(id_of(p.key()), shaders, *g, &mut known, &mut new, false);
        }
        let mut more = [Vec::new(), Vec::new()];
        for (p, shaders, g) in learned {
            encode(id_of(p.key()), shaders, *g, &mut known, &mut more, true);
        }
        new[0].extend(&more[0]);
        std::fs::write(dir.path().join(SHADERS), &new[0]).unwrap();
        std::fs::write(dir.path().join(PIPELINES), &new[1]).unwrap();
        std::fs::write(dir.path().join(LEARNED), &more[1]).unwrap();
        std::fs::write(dir.path().join(tags::FILE), tags).unwrap();
        dir
    }

    struct Three {
        graphics: Pending,
        g_shaders: Vec<Arc<Shader>>,
        g: GraphicsState,
        compute: Pending,
        c_shaders: Vec<Arc<Shader>>,
        masked: Pending,
        m_shaders: Vec<Arc<Shader>>,
    }

    /// Leonida (this base): the masked twin is the quad mask variant of the graphics pipeline (`Pending::quad_of`;
    /// a shader has no mask here), written with the flag ([`encode`], `folder`).
    fn three() -> Three {
        let (vertex, pixel) = (shader("vertex", VERTEX), shader("pixel", PIXEL));
        let g = state();
        let g_shaders = vec![vertex.clone(), pixel.clone()];
        let graphics = Pending::new(g_shaders.clone(), Some(Arc::new(g.clone())));
        let c_shaders = vec![shader("compute", COMPUTE)];
        let compute = Pending::new(c_shaders.clone(), None);
        let m_shaders = vec![vertex, pixel];
        let masked = Pending::quad_of(&Arc::new(Pending::new(m_shaders.clone(), Some(Arc::new(g.clone())))));
        Three { graphics, g_shaders, g, compute, c_shaders, masked, m_shaders }
    }

    fn hex(key: &str) -> [u8; 16] {
        id_of(key)
    }

    /// Two PCs' folders give one file: one record per key, sorted, the learned one marked, the tags of both
    /// PCs merged; it reads back, holds none of the containers' bytes and passes as no shader format.
    #[test]
    fn the_export_merges_folders_and_writes_records_only() {
        let t = three();
        let tag_line = |p: &Pending, tags: u16| format!("{} {tags:04x} 1 0 0\n", p.key());
        let one = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            &format!("{}\n{}", tags::HEADER, tag_line(&t.graphics, tags::RT_OFF)),
        );
        let two = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g))],
            &[],
            &format!("{}\n{}", tags::HEADER, tag_line(&t.graphics, tags::RT_ON)),
        );
        let out = one.path().join(FILE);
        let counts = export(&[one.path(), two.path()], &out).unwrap();
        assert_eq!(counts, Exported { written: 3, duplicates: 1, refused: 0 });
        let bytes = std::fs::read(&out).unwrap();
        for container in [VERTEX, PIXEL, COMPUTE] {
            assert!(!bytes.windows(container.len()).any(|w| w == container), "a container's bytes were written");
        }
        let back = read(&bytes).unwrap();
        let mut keys: Vec<[u8; 16]> = [&t.graphics, &t.compute, &t.masked].iter().map(|p| hex(p.key())).collect();
        keys.sort();
        assert_eq!(back.iter().map(|r| r.key).collect::<Vec<_>>(), keys);
        let of = |p: &Pending| back.iter().find(|r| r.key == hex(p.key())).unwrap();
        assert_eq!(of(&t.graphics).tags, tags::RT_OFF | tags::RT_ON);
        assert_eq!((of(&t.compute).tags, of(&t.compute).learned), (0, false));
        assert!(of(&t.masked).learned);
        assert_eq!(of(&t.graphics).shaders[1], (1, *blake3::hash(PIXEL).as_bytes()));
    }

    /// A record with a byte more, an unknown stage, a graphics flag the book does not write, a value the book
    /// would write back otherwise, or a semantic name that is not an identifier is refused, by the check and by
    /// the export.
    #[test]
    fn a_record_with_anything_else_is_refused() {
        let t = three();
        let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
        encode(id_of(t.graphics.key()), &t.g_shaders, Some(&t.g), &mut known, &mut new, false);
        let record = new[1][4..].to_vec();
        assert!(check_record(&record).is_some());
        let mut longer = record.clone();
        longer.push(0);
        assert!(check_record(&longer).is_none(), "a byte more");
        assert!(check_record(&record[..record.len() - 1]).is_none(), "cut short");
        let mut stage = record.clone();
        stage[17] = 9;
        assert!(check_record(&stage).is_none(), "an unknown stage");
        // The graphics flag is after the key, the count and two shaders of 33 bytes.
        let flag = 16 + 1 + 2 * 33;
        let mut flagged = record.clone();
        flagged[flag] = 2;
        assert!(check_record(&flagged).is_none(), "a graphics flag of 2");
        let mut bounds = record.clone();
        bounds[flag + 1] = 7;
        assert!(check_record(&bounds).is_none(), "depth bounds the book writes as 0 or 1");
        let mut g = t.g.clone();
        g.names = vec![CString::new("POS ITION").unwrap()];
        g.inputs[0].SemanticName = PCSTR(g.names[0].as_ptr().cast());
        let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
        encode(id_of(t.graphics.key()), &t.g_shaders, Some(&g), &mut known, &mut new, false);
        assert!(check_record(&new[1][4..]).is_none(), "a name that is not an identifier");
        // In a book, the export leaves it out and counts it.
        let dir = tempfile::tempdir().unwrap();
        let mut book = (longer.len() as u32).to_le_bytes().to_vec();
        book.extend(&longer);
        book.extend((record.len() as u32).to_le_bytes());
        book.extend(&record);
        std::fs::write(dir.path().join(PIPELINES), &book).unwrap();
        let (bytes, counts) = export_bytes(&[dir.path()]);
        assert_eq!(counts, Exported { written: 1, duplicates: 0, refused: 1 });
        assert_eq!(read(&bytes).unwrap().len(), 1);
    }

    /// A recipes file and a folder give their union: the file's recipes and the folder's records, one per key (the
    /// file's first, as given first), the tags of both merged; the masked twin in both is one recipe.
    #[test]
    fn a_recipes_file_and_a_folder_merge_into_their_union() {
        let t = three();
        let tag_line = |p: &Pending, tags: u16| format!("{} {tags:04x} 1 0 0\n", p.key());
        let shipped = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g))],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            &format!("{}\n{}", tags::HEADER, tag_line(&t.graphics, tags::RT_OFF)),
        );
        let (file, _) = export_bytes(&[shipped.path()]);
        let books = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            &format!("{}\n{}", tags::HEADER, tag_line(&t.graphics, tags::RT_ON)),
        );
        let out = books.path().join(FILE);
        let counts = export_inputs(&[Input::Recipes(&file), Input::Folder(books.path())], &out).unwrap();
        assert_eq!(counts, Exported { written: 3, duplicates: 2, refused: 0 });
        let back = read(&std::fs::read(&out).unwrap()).unwrap();
        let mut keys: Vec<[u8; 16]> = [&t.graphics, &t.compute, &t.masked].iter().map(|p| hex(p.key())).collect();
        keys.sort();
        assert_eq!(back.iter().map(|r| r.key).collect::<Vec<_>>(), keys, "the union, once each");
        let of = |p: &Pending| back.iter().find(|r| r.key == hex(p.key())).unwrap();
        assert_eq!(of(&t.graphics).tags, tags::RT_OFF | tags::RT_ON);
        assert!(of(&t.masked).learned);
        assert!(!of(&t.compute).learned);
    }

    /// In a recipes file given to the export, a recipe whose record the check refuses, or of an unknown origin, is
    /// left out and counted; a file that does not cut into recipes is an error.
    #[test]
    fn a_refused_recipe_of_a_file_is_counted() {
        let t = three();
        let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
        encode(id_of(t.graphics.key()), &t.g_shaders, Some(&t.g), &mut known, &mut new, false);
        let record = new[1][4..].to_vec();
        let mut longer = record.clone();
        longer.push(0);
        let mut file = MAGIC.to_vec();
        for (origin, record) in [(0u8, &longer), (2, &record), (0, &record)] {
            file.extend((3 + record.len() as u32).to_le_bytes());
            file.push(origin);
            file.extend(0u16.to_le_bytes());
            file.extend(record.as_slice());
        }
        assert!(read(&file).is_err(), "read refuses the whole file");
        let (bytes, counts) = merge_bytes(&[Input::Recipes(&file)]).unwrap();
        assert_eq!(counts, Exported { written: 1, duplicates: 0, refused: 2 });
        assert_eq!(read(&bytes).unwrap()[0].key, hex(t.graphics.key()));
        assert!(merge_bytes(&[Input::Recipes(&file[..file.len() - 1])]).is_err(), "cut short");
        assert!(merge_bytes(&[Input::Recipes(&file[1..])]).is_err(), "its first bytes");
    }

    /// An exported file given back to the export alone gives the same bytes, and the same recipes.
    #[test]
    fn an_exported_file_reads_back_the_same() {
        let t = three();
        let ours = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            &format!("{}\n{} {:04x} 1 0 0\n", tags::HEADER, t.graphics.key(), tags::RT_ON),
        );
        let (first, _) = export_bytes(&[ours.path()]);
        let (again, counts) = merge_bytes(&[Input::Recipes(&first)]).unwrap();
        assert_eq!(counts, Exported { written: 3, duplicates: 0, refused: 0 });
        assert_eq!(again, first);
        assert_eq!(read(&again).unwrap(), read(&first).unwrap());
    }

    /// A file that is not wholly recipes is refused whole.
    #[test]
    fn a_file_with_anything_else_is_refused_whole() {
        let t = three();
        let dir = folder(&[(&t.compute, &t.c_shaders, None)], &[], "");
        let (bytes, _) = export_bytes(&[dir.path()]);
        assert_eq!(read(&bytes).unwrap().len(), 1);
        assert!(read(&bytes[1..]).is_err(), "its first bytes");
        assert!(read(&bytes[..bytes.len() - 1]).is_err(), "cut short");
        let mut origin = bytes.clone();
        origin[MAGIC.len() + 4] = 2;
        assert!(read(&origin).is_err(), "an origin of 2");
        let mut more = bytes.clone();
        more.extend([1, 0, 0, 0, 0]);
        assert!(read(&more).is_err(), "a recipe of one byte");
    }

    /// A new player's empty folder: the recipes of the player's settings go into the book with the containers
    /// found in the player's copy; one whose container is not found is left out and counted; the warm-up then
    /// reads them as the book's own and makes them to the same keys. A second start has nothing to do.
    #[test]
    fn recipes_seed_a_new_players_book_from_their_own_containers() {
        let t = three();
        let ours = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            "",
        );
        let (bytes, _) = export_bytes(&[ours.path()]);
        let player = tempfile::tempdir().unwrap();
        let plan = plan(player.path(), read(&bytes).unwrap(), 0, true);
        assert_eq!((plan.recipes.len(), plan.known, plan.need.len()), (3, 0, 3));
        // A run that died while writing left half a container entry at the end of the book: cut off first.
        std::fs::write(player.path().join(SHADERS), [1u8, 7, 7, 7]).unwrap();
        let mut seeder = Seeder::new(player.path(), plan).unwrap();
        // The player's copy holds the vertex and pixel containers, not the compute one, and other bytes.
        assert!(!seeder.offer(b"another container of the copy").unwrap());
        assert!(seeder.offer(VERTEX).unwrap());
        assert!(!seeder.offer(VERTEX).unwrap(), "once");
        assert!(seeder.offer(PIXEL).unwrap());
        assert_eq!(seeder.wanted(), 1);
        let seeded = seeder.finish().unwrap();
        assert_eq!(seeded, Seeded { imported: 2, missing: 1, containers: 2, not_noted: None });
        assert_eq!(super::super::learned_from(player.path()), 1);
        let wanted: HashSet<String> = [&t.graphics, &t.compute, &t.masked].iter().map(|p| p.key().to_owned()).collect();
        // Leonida (this base): a quad mask variant is made to its pipeline's `quad_key`, as the game asks for it.
        let made: Vec<String> = super::super::recipes(player.path(), &wanted)
            .into_iter()
            .map(|(s, g, quad)| {
                let p = Pending::new(s, g.map(Arc::from));
                if quad { super::super::super::make::quad_key(p.key()) } else { p.key().to_owned() }
            })
            .collect();
        let mut expected = vec![t.graphics.key().to_owned()];
        if super::super::learn_on() {
            expected.push(t.masked.key().to_owned());
        }
        assert_eq!(made, expected);
        // The two containers read back whole after the cut.
        let mut back = HashSet::new();
        walk_shaders(player.path(), |_, hash, _, _| {
            back.insert(hash);
        });
        assert_eq!(back.len(), 2);
        // The next start: both are known, and the compute one, whose container was missing, is passed over
        // without reading the archive again; without the note it is planned again.
        let again = super::plan(player.path(), read(&bytes).unwrap(), 0, true);
        assert_eq!((again.known, again.recipes.len(), again.need.len(), again.missing_before), (2, 0, 0, 1));
        std::fs::remove_file(player.path().join(MISSING)).unwrap();
        let fresh = super::plan(player.path(), read(&bytes).unwrap(), 0, true);
        assert_eq!((fresh.recipes.len(), fresh.need.len(), fresh.missing_before), (1, 1, 0));
    }

    /// Leonida (this base): a seed from the shader files of print `source` that finds the vertex and pixel
    /// containers, not the compute one (`no_archive`: none of the files was a shader archive). The player's folder.
    fn seeded_from(bytes: &[u8], source: &str, no_archive: bool) -> (tempfile::TempDir, Seeded) {
        let player = tempfile::tempdir().unwrap();
        let plan = plan_from(player.path(), read(bytes).unwrap(), 0, true, source);
        let mut seeder = Seeder::new(player.path(), plan).unwrap();
        if no_archive {
            seeder.no_archive();
        }
        seeder.offer(VERTEX).unwrap();
        seeder.offer(PIXEL).unwrap();
        let seeded = seeder.finish().unwrap();
        (player, seeded)
    }

    fn shipped_three() -> Vec<u8> {
        let t = three();
        let ours = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            "",
        );
        export_bytes(&[ours.path()]).0
    }

    /// Leonida (this base): recipes noted missing while looking in the shader files of one print are planned again
    /// when the files are others (a game folder found again, the archive there now), and the file is written again
    /// for the new print; under the same print they stay passed over.
    #[test]
    fn missing_notes_hold_only_for_the_same_shader_files() {
        let bytes = shipped_three();
        let (player, seeded) = seeded_from(&bytes, "a", false);
        assert_eq!((seeded.missing, seeded.not_noted), (1, None));
        let text = std::fs::read_to_string(player.path().join(MISSING)).unwrap();
        assert_eq!(text.lines().next(), Some("source a"));
        let same = plan_from(player.path(), read(&bytes).unwrap(), 0, true, "a");
        assert_eq!((same.recipes.len(), same.missing_before), (0, 1), "the same files: passed over");
        let other = plan_from(player.path(), read(&bytes).unwrap(), 0, true, "b");
        assert_eq!((other.recipes.len(), other.missing_before, other.need.len()), (1, 0, 1), "other files: again");
        // Not found under "b" either: the notes are those of "b" now, once.
        let seeder = Seeder::new(player.path(), other).unwrap();
        assert_eq!(seeder.finish().unwrap().missing, 1);
        let text = std::fs::read_to_string(player.path().join(MISSING)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert_eq!(text.lines().next(), Some("source b"));
        assert_eq!(plan_from(player.path(), read(&bytes).unwrap(), 0, true, "a").missing_before, 0);
        assert_eq!(plan_from(player.path(), read(&bytes).unwrap(), 0, true, "b").missing_before, 1);
    }

    /// Leonida (this base): a notes file written before the print (keys only, as v2.0.x wrote it) holds for no
    /// files: every recipe it names is planned again.
    #[test]
    fn missing_notes_without_a_print_are_not_read() {
        let bytes = shipped_three();
        let player = tempfile::tempdir().unwrap();
        let keys: String = read(&bytes).unwrap().iter().map(|r| format!("{}\n", key_hex(&r.key))).collect();
        std::fs::write(player.path().join(MISSING), keys).unwrap();
        let p = plan_from(player.path(), read(&bytes).unwrap(), 0, true, "a");
        assert_eq!((p.recipes.len(), p.missing_before), (3, 0));
        assert_eq!(plan(player.path(), read(&bytes).unwrap(), 0, true).missing_before, 0);
    }

    /// Leonida (this base): with no shader archive among the files, or almost none of many containers found, what is
    /// left out is not noted: the next start looks again.
    #[test]
    fn a_start_without_the_archive_notes_nothing_missing() {
        let bytes = shipped_three();
        let (player, seeded) = seeded_from(&bytes, "a", true);
        assert_eq!(seeded.missing, 1);
        assert!(seeded.not_noted.is_some());
        assert!(!player.path().join(MISSING).exists());
        assert_eq!(plan_from(player.path(), read(&bytes).unwrap(), 0, true, "a").recipes.len(), 1);
        assert_eq!(not_noted(false, FEW_WANTED, 9), Some("less than 1 % of the containers wanted were found"));
        assert_eq!(not_noted(false, FEW_WANTED, 10), None);
        assert_eq!(not_noted(false, 77, 0), None, "a few wanted: the share is not judged");
    }

    /// Recipes seen only under other settings, or learned ones with the learning off, are not taken.
    #[test]
    fn a_start_takes_the_recipes_of_its_settings() {
        let t = three();
        let ours = folder(
            &[(&t.graphics, &t.g_shaders, Some(&t.g)), (&t.compute, &t.c_shaders, None)],
            &[(&t.masked, &t.m_shaders, Some(&t.g))],
            &format!("{}\n{} {:04x} 1 0 0\n", tags::HEADER, t.graphics.key(), tags::RT_ON),
        );
        let (bytes, _) = export_bytes(&[ours.path()]);
        let player = tempfile::tempdir().unwrap();
        let p = plan(player.path(), read(&bytes).unwrap(), tags::RT_OFF, false);
        assert_eq!((p.recipes.len(), p.other_settings, p.learned_off), (1, 1, 1));
        assert_eq!(p.recipes[0].key, hex(t.compute.key()));
        let p = plan(player.path(), read(&bytes).unwrap(), tags::RT_ON, true);
        assert_eq!((p.recipes.len(), p.other_settings, p.learned_off), (3, 0, 0));
    }
}
