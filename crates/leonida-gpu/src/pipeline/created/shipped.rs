//! The pipeline list shipped with the program ([`FILE_NAME`]), and its
//! import into a player's lists, so that a first start knows every
//! pipeline the title creates before the title runs.
//!
//! The shipped file is a list as the game keeps one (`created-pipelines.bin`: its
//! tag, then each record behind its length): per record its shaders by
//! stage and the first 8 bytes of their container's BLAKE3, and the
//! subobjects of its stream that the graphics state reads. It holds no
//! container. An [`Import`] works out which records the player's list
//! lacks (by key, as the game keys them), takes the containers those name
//! that the player's store lacks from the player's own files as the caller
//! hands them in ([`Import::take`], written to `created-shaders.bin` at
//! once), then appends to the player's list the records whose containers
//! are all there ([`Import::finish`]): the player's own records stay as
//! they are (a torn last record is cut, as the game's own save cuts it),
//! and the list never names a container the store has not. A record whose
//! container was not found is noted ([`MISSING`]) against the game's files
//! as the caller names them, and passed over by later imports against the
//! same files, so that a start does not read the archive again for it; a
//! repaired or updated game is looked in again. A finished import leaves a
//! mark ([`DONE`]): while the shipped list, the game's files and the lists
//! it wrote are as it left them, a start plans nothing ([`Import::up_to_date`]).
//! Keying never asks the host device ([`key_without_device`]). Run it
//! while no game uses the folder: a list or store another program changed
//! since the plan is not written over, but nothing locks them.
//!
//! [`convert`] made the shipped file from the earlier line's
//! `pipeline-recipes.bin` (`LNPRCP01`): its records held each shader's whole
//! BLAKE3 and the graphics state as that line had decoded it. Each recipe
//! becomes a record whose subobjects the reading gives the same state
//! (`GraphicsState::read`: the formats it maps are kept as decoded, which
//! it maps to themselves), and the key this base works out for the record
//! must be the recipe's, or the record is left out. Masked twins (this
//! base makes quad mask variants of a pipeline instead) and states that
//! line keyed as `depth-bounds-always` (a key this base never works out)
//! are left out. The recipes' setting tags have no counterpart here and
//! are dropped. A list that holds the first bytes of a shader container
//! is refused whole.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::{
    FILE, FileFingerprint, GraphicsStates, INPUT_LAYOUT, Listed, Reader, SHADERS_FILE, SHADERS_TAG, STAGES, TAG,
    append, append_quads, buffered_writer, decode_graphics_state, listed, open_at, read_fingerprinted, short_hash,
    visit_listed, visit_shaders,
};
use crate::resource::TARGET_STAND_INS;

/// The shipped list's name: beside the executable in a package.
pub const FILE_NAME: &str = "shipped-pipelines.bin";
/// The keys of the shipped records an import left out because a container
/// they name was not in the player's files, beside the lists: a first line
/// `game <the files>`, then a key a line.
const MISSING: &str = "shipped-missing.txt";
/// Left by a finished import: `shipped <BLAKE3 of the list>`, `game <the
/// files>`, then per list its name, its length and its [`mark`].
const DONE: &str = "shipped-done.txt";
/// The bytes a [`mark`] samples at a list's start and before its end.
const MARK_BYTES: u64 = 64 * 1024;
/// The first bytes of the earlier line's recipes file.
const OLD_MAGIC: &[u8; 8] = b"LNPRCP01";
/// In a recipe, a stage's number with this bit: a masked twin, its form's
/// row (`u32`) after the hash.
const MASKED: u8 = 0x80;
/// The longest semantic name taken.
const NAME_MAX: usize = 64;
/// The starts of the title's shader formats: a list holding one anywhere
/// is refused.
const FORBIDDEN: [&[u8]; 4] = [b"DXBC", b"XBCH", b"FSSM", b"\x03\x02\x23\x07"];

/// Where a recipe's state keeps each field among its 120 numbers (the
/// earlier line's `GraphicsState::put`, in the order of its `numbers!`).
mod field {
    /// Alpha to coverage, independent blend, then 8 targets of 10 numbers
    /// (blend and logic op enables, the six blends and ops, the logic op,
    /// the write mask).
    pub(super) const BLEND: usize = 0;
    pub(super) const SAMPLE_MASK: usize = 82;
    /// Fill mode, cull mode, front counter-clockwise, depth bias, depth
    /// clip, multisample, antialiased lines, forced sample count,
    /// conservative raster (the bias clamp and slope come before the
    /// numbers).
    pub(super) const RASTERIZER: usize = 83;
    /// Depth enable, write mask, function, stencil enable, read and write
    /// masks, then the front and back faces' fail, depth fail and pass ops
    /// and function.
    pub(super) const DEPTH: usize = 92;
    pub(super) const STRIP_CUT: usize = 106;
    pub(super) const TOPOLOGY: usize = 107;
    /// The count of targets, then their 8 formats.
    pub(super) const TARGETS: usize = 108;
    pub(super) const DEPTH_FORMAT: usize = 117;
    /// Count and quality.
    pub(super) const SAMPLES: usize = 118;
    pub(super) const ALL: usize = 120;
}

/// What [`convert`] made of the earlier line's recipes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Converted {
    /// Recipes in the file.
    pub read: usize,
    /// Masked twins, which this base makes as quad mask variants: dropped.
    pub masked: usize,
    /// Recipes whose state the earlier line named `depth-bounds-always`, a
    /// key this base never computes: left out.
    pub depth_bounds_always: usize,
    /// Records whose key, worked out again as this base does, is the recipe's.
    pub keys_matched: usize,
    /// Records whose key came back otherwise: left out.
    pub keys_mismatched: usize,
    /// Records written.
    pub written: usize,
    /// Distinct containers the records written name.
    pub containers: usize,
}

/// One recipe of the earlier line.
struct Old<'a> {
    key: [u8; 16],
    /// Stage number, masked twin, BLAKE3 of the container.
    shaders: Vec<(u8, bool, [u8; 32])>,
    state: Option<OldState<'a>>,
}

/// A recipe's graphics state as that line wrote it.
struct OldState<'a> {
    bounds: bool,
    /// The depth bias clamp and slope, as their bits.
    clamp: u32,
    slope: u32,
    n: [u32; field::ALL],
    /// Semantic name, then index, format, slot, offset, class, step rate.
    inputs: Vec<(&'a [u8], [u32; 6])>,
}

impl OldState<'_> {
    /// Depth bounds on, depth off, a depth format: what that line's
    /// `describe` named `depth-bounds-always`.
    fn always(&self) -> bool {
        self.bounds && self.n[field::DEPTH] == 0 && self.n[field::DEPTH_FORMAT] != 0
    }

    /// The subobjects of a stream that `GraphicsState::read` makes this
    /// state of: each its type, its length and its data, as a record
    /// holds them.
    fn subobjects(&self) -> Vec<u8> {
        fn words(out: &mut Vec<u8>, words: &[u32]) {
            out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        }
        let n = &self.n;
        let mut out = Vec::new();
        let mut sub = |kind: u32, data: &[u8]| {
            out.extend(kind.to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(data);
        };
        // D3D12_BLEND_DESC: each target's write mask is a byte, padded to 4.
        let mut blend = Vec::with_capacity(328);
        words(&mut blend, &n[field::BLEND..field::BLEND + 2]);
        for target in n[field::BLEND + 2..field::SAMPLE_MASK].chunks_exact(10) {
            words(&mut blend, &target[..9]);
            blend.extend([target[9] as u8, 0, 0, 0]);
        }
        sub(8, &blend);
        sub(9, &n[field::SAMPLE_MASK].to_le_bytes());
        // D3D12_RASTERIZER_DESC: the bias clamp and slope after the bias.
        let r = &n[field::RASTERIZER..field::DEPTH];
        let mut rasterizer = Vec::with_capacity(44);
        words(&mut rasterizer, &[r[0], r[1], r[2], r[3], self.clamp, self.slope, r[4], r[5], r[6], r[7], r[8]]);
        sub(10, &rasterizer);
        // D3D12_DEPTH_STENCIL_DESC (11), or its second form with the depth
        // bounds test (21): the stencil masks are bytes, padded to 4.
        let d = &n[field::DEPTH..field::STRIP_CUT];
        let mut depth = Vec::with_capacity(56);
        words(&mut depth, &d[..4]);
        depth.extend([d[4] as u8, d[5] as u8, 0, 0]);
        words(&mut depth, &d[6..]);
        if self.bounds {
            words(&mut depth, &[1]);
            sub(21, &depth);
        } else {
            sub(11, &depth);
        }
        // The input layout as a record holds it: its count, then per
        // element its name behind its length and its six numbers.
        if !self.inputs.is_empty() {
            let mut layout = Vec::new();
            words(&mut layout, &[self.inputs.len() as u32]);
            for (name, fields) in &self.inputs {
                words(&mut layout, &[name.len() as u32]);
                layout.extend(*name);
                words(&mut layout, fields);
            }
            sub(INPUT_LAYOUT, &layout);
        }
        sub(13, &n[field::STRIP_CUT].to_le_bytes());
        sub(14, &n[field::TOPOLOGY].to_le_bytes());
        // D3D12_RT_FORMAT_ARRAY: the formats, then their count.
        let mut targets = Vec::with_capacity(36);
        words(&mut targets, &n[field::TARGETS + 1..field::DEPTH_FORMAT]);
        words(&mut targets, &[n[field::TARGETS]]);
        sub(15, &targets);
        sub(16, &n[field::DEPTH_FORMAT].to_le_bytes());
        let mut samples = Vec::with_capacity(8);
        words(&mut samples, &n[field::SAMPLES..field::ALL]);
        sub(17, &samples);
        out
    }
}

/// The recipes of a file; the whole file is refused if any part of it is
/// not a recipe as that line wrote one.
fn old_recipes(bytes: &[u8]) -> Result<Vec<Old<'_>>, String> {
    let mut rest = bytes.strip_prefix(OLD_MAGIC).ok_or("not a pipeline recipes file (its first bytes)")?;
    let mut all = Vec::new();
    while !rest.is_empty() {
        let mut at = Reader(rest);
        let len = at.u32().ok_or("a length cut short")? as usize;
        let entry = at.bytes(len).ok_or("a recipe cut short")?;
        rest = at.0;
        let n = all.len();
        let mut entry = Reader(entry);
        let origin = entry.u8().ok_or_else(|| format!("recipe {n}: empty"))?;
        if origin > 1 {
            return Err(format!("recipe {n}: origin {origin}"));
        }
        // Its setting tags: no counterpart here.
        entry.bytes(2).ok_or_else(|| format!("recipe {n}: no tags"))?;
        all.push(old_recipe(entry.0).ok_or_else(|| format!("recipe {n}: not a pipeline record"))?);
    }
    Ok(all)
}

fn old_recipe(record: &[u8]) -> Option<Old<'_>> {
    let mut at = Reader(record);
    let key = at.bytes(16)?.try_into().ok()?;
    let count = at.u8()?;
    if count == 0 || usize::from(count) > STAGES.len() {
        return None;
    }
    let mut shaders = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let stage = at.u8()?;
        if stage & !MASKED >= STAGES.len() as u8 {
            return None;
        }
        let hash = at.bytes(32)?.try_into().ok()?;
        let masked = stage & MASKED != 0;
        if masked {
            at.bytes(4)?;
        }
        shaders.push((stage & !MASKED, masked, hash));
    }
    let state = match at.u8()? {
        0 => None,
        1 => Some(old_state(&mut at)?),
        _ => return None,
    };
    at.0.is_empty().then_some(Old { key, shaders, state })
}

fn old_state<'a>(at: &mut Reader<'a>) -> Option<OldState<'a>> {
    let bounds = match at.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let (clamp, slope) = (at.u32()?, at.u32()?);
    let mut n = [0; field::ALL];
    for v in &mut n {
        *v = at.u32()?;
    }
    // Write masks and stencil masks are bytes.
    let mut bytes = (0..8).map(|t| field::BLEND + 2 + 10 * t + 9).chain([field::DEPTH + 4, field::DEPTH + 5]);
    if bytes.any(|i| n[i] > 0xff) {
        return None;
    }
    let count = at.u8()?;
    let mut inputs = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let len = at.u8()?;
        let name = at.bytes(usize::from(len))?;
        let plain = !name.is_empty()
            && name.len() <= NAME_MAX
            && name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_');
        if !plain {
            return None;
        }
        let mut fields = [0; 6];
        for v in &mut fields {
            *v = at.u32()?;
        }
        inputs.push((name, fields));
    }
    Some(OldState { bounds, clamp, slope, n, inputs })
}

/// A recipe as a record of this base's list.
fn body(old: &Old) -> Vec<u8> {
    let mut body = vec![old.shaders.len() as u8];
    for (stage, _, hash) in &old.shaders {
        body.push(*stage);
        body.extend(u64::from_be_bytes(hash[..8].try_into().expect("8 bytes")).to_le_bytes());
    }
    body.push(u8::from(old.state.is_some()));
    if let Some(state) = &old.state {
        body.extend(state.subobjects());
    }
    body
}

fn hex(key: &[u8; 16]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// The shipped list's records from the earlier line's `pipeline-recipes.bin`
/// (module documentation), with what was made of them.
pub fn convert(old: &[u8]) -> Result<(Vec<u8>, Converted), String> {
    let recipes = old_recipes(old)?;
    let mut counts = Converted { read: recipes.len(), ..Converted::default() };
    let mut made = Vec::with_capacity(recipes.len());
    for recipe in &recipes {
        if recipe.shaders.iter().any(|&(_, masked, _)| masked) {
            counts.masked += 1;
        } else if recipe.state.as_ref().is_some_and(OldState::always) {
            counts.depth_bounds_always += 1;
        } else {
            made.push((hex(&recipe.key), body(recipe)));
        }
    }
    let mut list = TAG.to_vec();
    let mut containers = HashSet::new();
    let mut states = GraphicsStates::default();
    for (key, body) in &made {
        let Some(record) = listed(body) else { return Err("a record made does not read".into()) };
        if key_without_device(&record, &mut states) != *key {
            counts.keys_mismatched += 1;
            continue;
        }
        counts.keys_matched += 1;
        containers.extend(record.shaders().iter().map(|&(_, hash)| hash));
        list.extend((body.len() as u32).to_le_bytes());
        list.extend(body);
    }
    drop(states);
    counts.written = counts.keys_matched;
    counts.containers = containers.len();
    let mut back = 0;
    if visit_listed(&list, |_| back += 1) != list.len() as u64 || back != counts.written {
        return Err("the list does not read back whole".into());
    }
    if let Some(magic) = FORBIDDEN.iter().find(|m| list.windows(m.len()).any(|w| w == **m)) {
        return Err(format!("the bytes {magic:02x?} that start a shader format are in the list: not written"));
    }
    Ok((list, counts))
}

/// What an import did, or would do ([`Import::dry`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// Records in the shipped list.
    pub shipped: usize,
    /// In the player's list already (by key).
    pub known: usize,
    /// Passed over: an earlier import did not find a container they name.
    pub missing_before: usize,
    /// To add.
    pub wanted: usize,
    /// Distinct containers those name that the player's store lacked.
    pub needed: usize,
    /// Containers found in the player's files and added to the store.
    pub containers: usize,
    /// Records added to the player's list.
    pub added: usize,
    /// Records left out: a container they name was not found.
    pub missing: usize,
    /// Nothing was planned: an earlier import finished with this list and
    /// these game files, and the lists it wrote are still there.
    pub up_to_date: bool,
}

impl std::fmt::Display for Imported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.up_to_date {
            return f.write_str(
                "shipped pipelines: put into these lists already (the list, the game's files and the lists are as the \
                 last import left them)",
            );
        }
        write!(
            f,
            "{} shipped pipelines: {} in the list already, {} added ({} of {} containers found in the game's files), \
             {} left out (a container not found), {} passed over (not found before)",
            self.shipped, self.known, self.added, self.containers, self.needed, self.missing, self.missing_before
        )
    }
}

/// The first 8 bytes of a container's BLAKE3, as the lists name it.
pub fn short_of(container: &[u8]) -> u64 {
    short_hash(blake3::hash(container))
}

/// A file's length; 0 for a missing file.
fn length(path: &Path) -> io::Result<u64> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.len()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn invalid(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// A file this build does not read (another tag): never written over.
fn ours(path: &Path, tag: &[u8; 8]) -> io::Result<()> {
    let mut head = Vec::new();
    match File::open(path) {
        Ok(file) => {
            file.take(tag.len() as u64).read_to_end(&mut head)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    // Empty, or a tag cut short: the next append writes the tag anew.
    if tag.starts_with(&head) {
        return Ok(());
    }
    Err(invalid(format!("{} is not a file this build reads: left as it is", path.display())))
}

fn changed(path: &Path) -> io::Error {
    io::Error::other(format!("{} changed while the shipped list was imported: run it again", path.display()))
}

/// Whether the file at `path` still holds what `seen` fingerprinted (its
/// content, not only its length; missing if it was missing).
fn unchanged(path: &Path, seen: FileFingerprint) -> bool {
    match seen {
        FileFingerprint::Missing => seen.matches_at(path, 0),
        FileFingerprint::Present { len, .. } => seen.matches_at(path, len),
    }
}

/// A record's key as the game gives it on a card that takes the render
/// target stand-ins (`resource::target_format`), worked out without the
/// host device. Keying reads the target formats through `target_format`,
/// which asks the device about the formats it may stand in for: it would
/// make a device in this process, and where none can be made it would keep
/// the title's formats, which no shipped record holds (their states hold
/// the stand-ins the recording card took). So the stand-ins are put in
/// first. On a card that takes the title's formats themselves, such a
/// record keys as its stand-in version, which the title never asks for
/// there: at worst a shipped record the title would not use is not added.
fn key_without_device<'a>(record: &Listed<'a>, states: &mut GraphicsStates<'a>) -> String {
    match record.state.and_then(with_stand_ins) {
        Some(raw) => record.key_with(&decode_graphics_state(&raw).describe()),
        None => record.key_cached(states),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
}

/// A stream's subobjects with each render target format a host may refuse
/// replaced by its stand-in; `None` when it holds none.
fn with_stand_ins(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    let mut at = 0;
    while let (Some(kind), Some(len)) = (u32_at(raw, at), u32_at(raw, at + 4)) {
        let data = at + 8;
        let end = data.saturating_add(len as usize).min(raw.len());
        if kind == 15 {
            // D3D12_RT_FORMAT_ARRAY: its 8 formats, then their count.
            for format_at in (data..end).step_by(4).take(8) {
                let Some(format) = u32_at(raw, format_at).filter(|_| format_at + 4 <= end) else { break };
                if let Some(&(_, stand_in)) = TARGET_STAND_INS.iter().find(|&&(title, _)| title == format) {
                    out.get_or_insert_with(|| raw.to_vec())[format_at..format_at + 4]
                        .copy_from_slice(&stand_in.to_le_bytes());
                }
            }
        }
        at = end;
    }
    out
}

/// What a [`DONE`] mark keeps of a list `len` bytes long: BLAKE3 of the
/// length and of its first and last [`MARK_BYTES`] before `len`; `None`
/// when the file is shorter (or missing, unless `len` is 0). The game only
/// appends to the lists: a list rewritten, cut or removed changes its mark.
fn mark(path: &Path, len: u64) -> io::Result<Option<String>> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&len.to_le_bytes());
    if len > 0 {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if file.metadata()?.len() < len {
            return Ok(None);
        }
        let sample = len.min(MARK_BYTES);
        let mut bytes = vec![0; sample as usize];
        file.read_exact(&mut bytes)?;
        hasher.update(&bytes);
        file.seek(SeekFrom::Start(len - sample))?;
        file.read_exact(&mut bytes)?;
        hasher.update(&bytes);
    }
    Ok(Some(hasher.finalize().to_hex().to_string()))
}

/// The keys noted missing against the game's files `game`; `None` when no
/// note was made against them.
fn noted_missing(dir: &Path, game: &str) -> io::Result<Option<HashSet<String>>> {
    let text = match std::fs::read_to_string(dir.join(MISSING)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut lines = text.lines().map(str::trim);
    if lines.next().and_then(|first| first.strip_prefix("game ")) != Some(game) {
        return Ok(None);
    }
    Ok(Some(lines.filter(|line| !line.is_empty()).map(str::to_owned).collect()))
}

/// The shipped list's records: key, where the body lies, its containers.
type Wanted = (String, Range<usize>, Vec<u64>);

fn shipped_records(bytes: &[u8]) -> Option<Vec<Wanted>> {
    if !bytes.starts_with(TAG) {
        return None;
    }
    let mut states = GraphicsStates::default();
    let mut all = Vec::new();
    let mut at = TAG.len();
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let range = at + 4..(at + 4).checked_add(len)?;
        let record = listed(bytes.get(range.clone())?)?;
        let shaders = record.shaders().iter().map(|&(_, hash)| hash).collect();
        all.push((key_without_device(&record, &mut states), range.clone(), shaders));
        at = range.end;
    }
    Some(all)
}

/// An import of the shipped list into the lists of one pipelines folder
/// (module documentation). Run while no game writes that folder.
pub struct Import {
    dir: PathBuf,
    shipped: Vec<u8>,
    /// The game's files as the caller names them.
    game: String,
    /// Whether [`MISSING`] was made against them.
    noted: bool,
    wanted: Vec<Wanted>,
    /// The containers the records to add name that the store lacked.
    need: HashSet<u64>,
    found: HashSet<u64>,
    /// The list as read, and its last whole record's end.
    list: (FileFingerprint, u64),
    /// The same of the store, read only when a record is to be added.
    store: Option<(FileFingerprint, u64)>,
    writer: Option<BufWriter<File>>,
    counts: Imported,
}

impl Import {
    /// Reads the shipped list's bytes and the lists in `dir` (which need not
    /// exist): which records to add and which containers they need. Writes
    /// nothing. A shipped list that does not read whole, or a list or store
    /// of another kind, is an error.
    /// Whether an import of `shipped` against the game's files `game` (as
    /// the caller names them: no line break) finished in `dir`, and the
    /// lists are as it left them but for what the game appended since
    /// ([`DONE`]): then there is nothing to plan.
    pub fn up_to_date(dir: &Path, shipped: &[u8], game: &str) -> io::Result<bool> {
        let text = match std::fs::read_to_string(dir.join(DONE)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut lines = text.lines();
        if lines.next() != Some(format!("shipped {}", blake3::hash(shipped).to_hex()).as_str())
            || lines.next() != Some(format!("game {game}").as_str())
        {
            return Ok(false);
        }
        for file in [FILE, SHADERS_FILE] {
            let mut fields = lines.next().unwrap_or_default().split(' ');
            let (Some(name), Some(Ok(len)), Some(kept)) = (fields.next(), fields.next().map(str::parse), fields.next())
            else {
                return Ok(false);
            };
            if name != file || mark(&dir.join(file), len)?.as_deref() != Some(kept) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The [`DONE`] mark of the lists in the folder now.
    fn done_mark(&self) -> io::Result<String> {
        let mut text = format!("shipped {}\ngame {}\n", blake3::hash(&self.shipped).to_hex(), self.game);
        for file in [FILE, SHADERS_FILE] {
            let path = self.dir.join(file);
            let len = length(&path)?;
            let kept = mark(&path, len)?.ok_or_else(|| changed(&path))?;
            text.push_str(&format!("{file} {len} {kept}\n"));
        }
        Ok(text)
    }

    pub fn plan(dir: &Path, shipped: Vec<u8>, game: &str) -> io::Result<Import> {
        if game.contains(['\n', '\r']) {
            return Err(invalid("the game's files are named on one line".into()));
        }
        let records = shipped_records(&shipped).ok_or_else(|| invalid("the shipped list does not read whole".into()))?;
        let list_path = dir.join(FILE);
        ours(&list_path, TAG)?;
        let (bytes, list_seen) = read_fingerprinted(&list_path)?;
        let mut keys = HashSet::new();
        let mut states = GraphicsStates::default();
        let whole = visit_listed(&bytes, |record| {
            keys.insert(key_without_device(&record, &mut states));
        });
        drop(states);
        let list = (list_seen, whole);
        drop(bytes);
        let noted = noted_missing(dir, game)?;
        let noted_here = noted.is_some();
        let missing = noted.unwrap_or_default();
        let mut counts = Imported { shipped: records.len(), ..Imported::default() };
        let mut wanted = Vec::new();
        for record in records {
            if keys.contains(&record.0) {
                counts.known += 1;
            } else if missing.contains(&record.0) {
                counts.missing_before += 1;
            } else if keys.insert(record.0.clone()) {
                wanted.push(record);
            }
        }
        counts.wanted = wanted.len();
        let (mut need, mut store) = (HashSet::new(), None);
        if !wanted.is_empty() {
            let store_path = dir.join(SHADERS_FILE);
            ours(&store_path, SHADERS_TAG)?;
            let (bytes, seen) = read_fingerprinted(&store_path)?;
            let mut stored = HashSet::new();
            let whole = visit_shaders(&bytes, |full, _| {
                stored.insert(short_hash(full));
            });
            store = Some((seen, whole));
            need = wanted.iter().flat_map(|w| w.2.iter().copied()).filter(|h| !stored.contains(h)).collect();
        }
        counts.needed = need.len();
        Ok(Import {
            dir: dir.to_path_buf(),
            shipped,
            game: game.to_owned(),
            noted: noted_here,
            wanted,
            need,
            found: HashSet::new(),
            list,
            store,
            writer: None,
            counts,
        })
    }

    /// How many containers are still to be found.
    pub fn still_needed(&self) -> usize {
        self.need.len() - self.found.len()
    }

    /// Whether the container of this short hash ([`short_of`]) is still to be found.
    pub fn needs(&self, short: u64) -> bool {
        self.need.contains(&short) && !self.found.contains(&short)
    }

    /// A container of the player's files: written to the store at once if
    /// a record to add needs it and it was not yet. Whether it was.
    pub fn take(&mut self, container: &[u8]) -> io::Result<bool> {
        self.take_hashed(short_of(container), container)
    }

    /// [`Import::take`] of a container whose [`short_of`] the caller has.
    pub fn take_hashed(&mut self, short: u64, container: &[u8]) -> io::Result<bool> {
        debug_assert_eq!(short, short_of(container));
        if !self.needs(short) {
            return Ok(false);
        }
        let len = u32::try_from(container.len()).map_err(|_| invalid("a container of 4 GiB or more".into()))?;
        if self.writer.is_none() {
            let path = self.dir.join(SHADERS_FILE);
            let (seen, whole) = self.store.expect("a container is needed only once the store was read");
            if !unchanged(&path, seen) {
                return Err(changed(&path));
            }
            std::fs::create_dir_all(&self.dir)?;
            let mut out = buffered_writer(open_at(&path, whole)?);
            if whole == 0 {
                out.write_all(SHADERS_TAG)?;
            }
            self.writer = Some(out);
        }
        let out = self.writer.as_mut().expect("opened above");
        out.write_all(&len.to_le_bytes())?;
        out.write_all(container)?;
        self.found.insert(short);
        Ok(true)
    }

    /// Whether every container of a record to add is in the store now, or
    /// in `found`.
    fn whole(&self, record: &Wanted, found: &HashSet<u64>) -> bool {
        record.2.iter().all(|h| !self.need.contains(h) || found.contains(h))
    }

    /// What [`Import::finish`] would do had the containers of `found` been
    /// taken; writes nothing.
    pub fn dry(&self, found: &HashSet<u64>) -> Imported {
        let mut counts = self.counts;
        counts.containers = found.intersection(&self.need).count();
        for record in &self.wanted {
            if self.whole(record, found) {
                counts.added += 1;
            } else {
                counts.missing += 1;
            }
        }
        counts
    }

    /// Writes the containers taken, then appends to the list the records
    /// whose containers are all in the store, and notes the others.
    pub fn finish(mut self) -> io::Result<Imported> {
        if let Some(out) = self.writer.take() {
            out.into_inner().map_err(io::IntoInnerError::into_error)?.sync_data()?;
        }
        let counts = self.dry(&self.found);
        let (mut bodies, mut missing) = (Vec::new(), Vec::new());
        for record in &self.wanted {
            if self.whole(record, &self.found) {
                bodies.push(&self.shipped[record.1.clone()]);
            } else {
                missing.push(record.0.clone());
            }
        }
        std::fs::create_dir_all(&self.dir)?;
        if !bodies.is_empty() {
            let path = self.dir.join(FILE);
            if !unchanged(&path, self.list.0) {
                return Err(changed(&path));
            }
            append(&path, self.list.1, TAG, bodies.into_iter())?;
        }
        let note = self.dir.join(MISSING);
        if !self.noted {
            // Made against other files, or none yet: started anew.
            let mut text = format!("game {}\n", self.game);
            missing.iter().for_each(|key| text.extend([key.as_str(), "\n"]));
            std::fs::write(&note, text)?;
        } else if !missing.is_empty() {
            append_quads(&note, &missing)?;
        }
        std::fs::write(self.dir.join(DONE), self.done_mark()?)?;
        Ok(counts)
    }
}

#[cfg(test)]
#[path = "shipped_tests.rs"]
mod tests;
