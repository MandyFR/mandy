//! `native.pack`: the finished PC programs of the whole game in one file.
//!
//! The file, all numbers little endian: `LNPACK02`, the number of programs (u32), nought (u32); for each program 56 bytes, by rising key:
//! hash (u64), stage (u8, the order of [`Stage`]), form (u8), nought (u16), length of the code (u32), place in the file (u64), the first 24
//! bytes of the BLAKE3 of what lies there, length of the binding data (u32), nought (u32); then for each its binding data and its code, a
//! DXIL container.
//!
//! It is mapped, not read: 800 MB of which a place of the game needs a few dozen, and the driver takes the code from where it lies.
//! A program's binding data is read when it is first asked for and kept.
//!
//! Of the forms three are of use here. [`USUAL`] is the program as it is. [`JOINED`] is one half of a pair of a mesh and a pixel program
//! whose values between them would not fit a mesh program's output if the mesh program handed on all it can: there the usual mesh program
//! hands on its positions alone (what the depth passes want), and the joined one the values the pixel program reads. A joined program
//! reads the same bindings as its usual form, so the file has none beside it. [`super::joined`] says which are whose. [`PLAIN`] is the program
//! once more, made another way, for a driver that refuses its usual form; it, too, reads the same bindings. A fourth, [`PACKED`], stands in a file
//! of its own beside the pack ([`super::packed`]). So does a fifth, [`WOVEN`] ([`super::woven`]).
//!
//! A file can come to harm on a disk with its length, its name and its list as they were: one had nothing but noughts behind two thirds of its
//! list, and the picture was black. So where a program does not read, or the card refuses it, its digest is looked at, and a word beside the
//! file ([`DAMAGED`]) has `leonida.exe` make it anew.
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::File;
use std::ops::Deref;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY, PrefetchVirtualMemory, UnmapViewOfFile,
    WIN32_MEMORY_RANGE_ENTRY,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use super::bindings::Bindings;
use super::desc::Stage;
use super::{sampler_places, samplers};

const TAG: &[u8; 8] = b"LNPACK02";
const HEAD: usize = 16;
const ENTRY: usize = 56;
const STAGES: [Stage; 5] = [Stage::Quad, Stage::Vertex, Stage::Pixel, Stage::Compute, Stage::Mesh];

/// A program as it is.
const USUAL: u8 = 0;
/// One half of a mesh and pixel pair joined with each other.
const JOINED: u8 = 2;
/// A program for a driver that refuses its usual form.
const PLAIN: u8 = 3;

/// A mesh or a pixel program that hands on, or takes, 16-bit values two to a dword. With its bindings, which are to be those of the usual form.
pub(super) const PACKED: u8 = 4;
pub(super) const WOVEN: u8 = 5;
/// A pixel program that leaves pixels out by their depth ([`super::by_depth`]). It reads the bindings of its usual form.
const BY_DEPTH: u8 = 6;

/// The end of the name of the file beside a pack that came to harm (`apps/an earlier port`'s `making.rs` looks for it).
const DAMAGED: &str = "damaged";

/// The file in memory, for as long as anything of it is in use.
struct Map {
    at: *const u8,
    len: usize,
    /// Part of this program, not a file.
    ours: bool,
}
// SAFETY: a read-only view of a file, unmapped by the last owner.
unsafe impl Send for Map {}
// SAFETY: as above, nobody writes it.
unsafe impl Sync for Map {}

impl Map {
    fn of(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| format!("{}: {e}", path.display()))?.len();
        // (An empty file cannot be mapped.)
        if len < HEAD as u64 {
            return Err(format!("{}: {len} bytes are no pack of programs", path.display()));
        }
        // SAFETY: a read-only mapping of the whole open file. The view keeps the mapping and the file alive by itself, so both handles
        // may go. Opened as `File` opens it, others may still replace the file by renaming another over it, but not shorten it while it
        // is mapped.
        let at = unsafe {
            let mapping = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).map_err(|e| format!("{}: {e}", path.display()))?;
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            let why = windows::core::Error::from_thread();
            let _ = CloseHandle(mapping);
            if view.Value.is_null() {
                return Err(format!("{}: {why}", path.display()));
            }
            view.Value
        };
        Ok(Self { at: at.cast::<u8>(), len: len as usize, ours: false })
    }

    fn ours(code: &'static [u8]) -> Self {
        Self { at: code.as_ptr(), len: code.len(), ours: true }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the view is `len` bytes and lives as long as this.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        if self.ours {
            return;
        }
        // SAFETY: the view made in `of`, unmapped once.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast_mut().cast() });
        }
    }
}

struct Entry {
    hash: u64,
    stage: Stage,
    form: u8,
    at: usize,
    bindings: usize,
    code: usize,
    /// The digest of both.
    mark: [u8; 24],
    read: OnceLock<Result<Arc<Bindings>, String>>,
}

impl Entry {
    fn key(&self) -> (u64, Stage, u8) {
        (self.hash, self.stage, self.form)
    }
}

/// The code of a program: a DXIL container in the mapped file.
#[derive(Clone)]
pub struct Code {
    map: Arc<Map>,
    at: usize,
    len: usize,
}

impl Deref for Code {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.map.bytes()[self.at..self.at + self.len]
    }
}

impl Code {
    /// Whether it is the very same place of the same file.
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.map, &other.map) && self.at == other.at
    }
}

/// A finished program.
#[derive(Clone)]
pub struct Program {
    pub code: Code,
    pub bindings: Arc<Bindings>,
}

pub struct Pack {
    map: Arc<Map>,
    /// The programs of the two forms, by rising key.
    programs: Vec<Entry>,
    /// See [`Self::with_others`].
    others: Option<PathBuf>,
    /// See [`Self::with_raw`].
    raw: Option<Box<Pack>>,
    /// See [`Self::with_more`].
    more: Option<Box<Pack>>,
    /// See [`Self::with_packed`].
    packed: Option<Box<Pack>>,
    /// See [`Self::with_woven`].
    woven: Option<Box<Pack>>,
    /// It is such a pack of raw forms.
    is_raw: bool,
    file: PathBuf,
    /// It came to harm, and the word is beside it.
    damaged: AtomicBool,
    /// See [`Self::keeps_faces`].
    faces: OnceLock<bool>,
    /// See [`Self::shorter_name`].
    twins: OnceLock<Twins>,
}

/// What [`super::shorter`] has for the card.
struct Twins {
    /// The programs it knows, by rising hash.
    known: Vec<(u64, Stage)>,
    /// The digests of those the pack has, and whose they are.
    marks: HashMap<([u8; 24], Stage), u64>,
}

/// What program `hash` is called in its raw form. (Its own inverse.)
pub(super) fn raw_of(hash: u64) -> u64 {
    hash ^ 0x7261_775f_7261_7973
}

impl Pack {
    /// Has Windows read all of the file, in order, while others go on. For whoever is about to look into every program: one by one, a hard disk
    /// takes ten times as long.
    pub fn read_ahead(&self) {
        let map = self.map.clone();
        let read = move || {
            let all = WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: map.at.cast_mut().cast(), NumberOfBytes: map.len };
            // SAFETY: the view is there as long as this.
            if let Err(e) = unsafe { PrefetchVirtualMemory(GetCurrentProcess(), &[all], 0) } {
                tracing::debug!("the programs are read as they are needed: {e}");
            }
        };
        let _ = std::thread::Builder::new().name("pc-pack".into()).spawn(read);
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let map = Map::of(path)?;
        let programs = index(map.bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { map: Arc::new(map), programs, others: None, raw: None, more: None, packed: None, woven: None, is_raw: false, file: path.to_owned(), damaged: AtomicBool::new(false), faces: OnceLock::new(), twins: OnceLock::new() })
    }

    /// As one that stands beside another, which speaks for both ([`Self::keeps_faces`]).
    fn aside(self) -> Self {
        Self { faces: OnceLock::from(false), ..self }
    }

    /// Whether one word is kept of a triangle beside a structure for rays, and not its corners: where that is asked for and ours run in the place of every
    /// program of this pack that looks triangles up ([`super::renewed::keeps_faces`]).
    ///
    /// Both sides go by this, what is written ([`super::rays::Rays`]) and who reads it ([`Self::newer`]), so it is found out once, when it is asked first, and stays
    /// for as long as the pack is open. The game opens one when it starts and no other until it ends; one that is made anew is for the next start.
    pub(crate) fn keeps_faces(&self) -> bool {
        *self.faces.get_or_init(|| {
            super::renewed::keeps_faces(|hash| {
                let key = (hash, Stage::Compute, USUAL);
                let another = self.behind(key).is_some() || self.raw.as_ref().is_some_and(|raw| raw.has(raw_of(hash), Stage::Compute)) || self.other_file(hash, Stage::Compute).is_some_and(|file| file.is_file());
                if another { Some(None) } else { self.entry(key).map(|entry| Some(self.code(entry))) }
            })
        })
    }

    /// This driver does not get through with what is on this list. Is one of those that look triangles up among it, the corners are kept for all: the pack's own runs in
    /// its place then, and would find no triangle among words. To be said before anybody asks what is kept ([`Self::keeps_faces`]): what is found out by then stays.
    pub(super) fn goes_by(&self, broken: &super::broken::Broken) {
        let of: Vec<String> = broken.computes().into_iter().filter(|&hash| super::renewed::looks_up_triangles(hash)).map(|hash| format!("{hash:016x}")).collect();
        if !of.is_empty() && self.faces.set(false).is_ok() {
            tracing::warn!("PC renderer: this driver's compiler does not get through with {}, so the three corners of each triangle are kept beside structures for rays, 36 bytes and not 4", of.join(", "));
        }
    }

    /// With the programs of `file` as the raw forms of its own ([`raw_of`]), if it is there: [`super::rr`]'s `made` has it made for players who want raw
    /// reflections. Without them it is the same pack.
    pub(crate) fn with_raw(self, file: &Path) -> Self {
        if !file.is_file() {
            return self;
        }
        match Self::open(file) {
            Ok(raw) => Self { raw: Some(Box::new(Self { is_raw: true, ..raw.aside() })), ..self },
            Err(why) => {
                tracing::warn!("PC renderer: no raw reflections: {why}");
                self
            }
        }
    }

    /// With the programs of `file` behind its own, if it is there: those the game's files do not have, as mods bring them. ([`super::met`] writes down what
    /// the engine asks for in vain, and the next start of `leonida.exe` makes a pack of that.)
    pub(crate) fn with_more(self, file: &Path) -> Self {
        if !file.is_file() {
            return self;
        }
        match Self::open(file) {
            Ok(more) => {
                tracing::info!("PC renderer: {} programs the game's own files do not have (a mod's, as a rule)", more.programs().count());
                Self { more: Some(Box::new(more.aside())), ..self }
            }
            Err(why) => {
                tracing::warn!("PC renderer: programs of mods are left out: {why}");
                self
            }
        }
    }

    /// With the packed forms of `file` ([`super::packed`]), if it is there. Without them it is the same pack.
    pub(crate) fn with_packed(self, file: Option<&Path>) -> Self {
        let Some(file) = file.filter(|file| file.is_file()) else { return self };
        match Self::open(file) {
            Ok(packed) => {
                tracing::info!("PC renderer: {} mesh and pixel programs with 16-bit values two to a dword (LEONIDA_NATIVE_HALF_PAIRS)", packed.programs.iter().filter(|e| e.form == PACKED).count());
                Self { packed: Some(Box::new(packed)), ..self }
            }
            Err(why) => {
                tracing::warn!("PC renderer: no 16-bit values two to a dword: {why}");
                self
            }
        }
    }

    /// With the mesh programs of `file` that take several lanes in a thread ([`super::woven`]), if it is there, in the place of its own.
    pub(crate) fn with_woven(self, file: Option<&Path>) -> Self {
        let Some(file) = file.filter(|file| file.is_file()) else { return self };
        match Self::open(file) {
            Ok(woven) => {
                tracing::info!("PC renderer: {} mesh programs with several lanes in a thread (LEONIDA_NATIVE_SHADER_LANES)", woven.programs.iter().filter(|e| e.form == WOVEN).count());
                Self { woven: Some(Box::new(woven)), ..self }
            }
            Err(why) => {
                tracing::warn!("PC renderer: no mesh programs with several lanes in a thread: {why}");
                self
            }
        }
    }

    /// The form of `entry` with several lanes in a thread, if both bind the very same.
    fn woven(&self, entry: &Entry) -> Option<Code> {
        let woven = self.woven.as_deref().filter(|_| entry.stage == Stage::Mesh && entry.form == USUAL)?;
        let form = woven.entry((entry.hash, Stage::Mesh, WOVEN))?;
        (self.binds(entry) == woven.binds(form)).then(|| woven.code(form))
    }

    /// Whether `runs` is such a form of program `hash`.
    pub(super) fn is_woven(&self, hash: u64, stage: Stage, runs: &Code) -> bool {
        self.entry((hash, stage, USUAL)).and_then(|entry| self.woven(entry)).is_some_and(|woven| woven.is(runs))
    }

    /// The packed form of program `hash` of `stage`, where `runs` is what would run of it. Only of this pack's own code, and only if both bind the very
    /// same: a mod's or a raw one that runs in its place has no packed form, and a program of another version has none either. (One with several lanes in a
    /// thread is its own: the packed form is made the same way.) A shorter one of ours has one only where it was made
    /// ([`super::shorter::packed`]); where that does not fit, the pack's runs: what a mesh program hands on weighs more than what it does.
    pub(super) fn packed(&self, hash: u64, stage: Stage, runs: &Code) -> Option<Code> {
        let packed = self.packed.as_deref()?;
        let (own, entry) = (self.entry((hash, stage, USUAL))?, packed.entry((hash, stage, PACKED))?);
        if self.binds(own) != packed.binds(entry) {
            return None;
        }
        let (usual, code) = (self.code(own), packed.code(entry));
        if runs.is(&usual) || self.is_woven(hash, stage, runs) {
            return Some(code);
        }
        let known = self.shorter_name(own);
        if stage != Stage::Mesh || !super::shorter::is_also_packed(known, runs) {
            return None;
        }
        Some(match super::shorter::packed(known, packed.binds(entry), &code) {
            Some(shorter) => Code { map: Arc::new(Map::ours(shorter)), at: 0, len: shorter.len() },
            None => code,
        })
    }

    /// The hash under which [`super::shorter`] knows the program of `entry`. The game has many of its programs, rigid meshes most of all, several times under
    /// another hash each, and the pack has the same code with the same binding data for them, byte for byte (the digest of both is the same). What is there for
    /// one is there for all of them, and what is off for one is off for all. But a mesh program the pack has a packed form of keeps to the pack's where ours has
    /// none: what it hands on weighs more than what it does.
    fn shorter_name(&self, entry: &Entry) -> u64 {
        let twins = self.twins.get_or_init(|| self.twins_of(super::shorter::names()));
        if entry.form != USUAL || twins.known.binary_search(&(entry.hash, entry.stage)).is_ok() {
            return entry.hash;
        }
        let Some(&known) = twins.marks.get(&(entry.mark, entry.stage)) else { return entry.hash };
        let is_packed = entry.stage == Stage::Mesh && self.packed.as_ref().is_some_and(|packed| packed.entry((entry.hash, Stage::Mesh, PACKED)).is_some());
        if is_packed && !super::shorter::has_packed(known) { entry.hash } else { known }
    }

    fn twins_of(&self, known: impl Iterator<Item = (u64, Stage)>) -> Twins {
        let mut known: Vec<(u64, Stage)> = known.collect();
        known.sort_unstable();
        // (Of several that are the same the last one stays: one with a packed form, if there is any.)
        let (with, without): (Vec<_>, Vec<_>) = known.iter().partition(|(hash, _)| super::shorter::has_packed(*hash));
        let marks = without.into_iter().chain(with).filter_map(|&(hash, stage)| self.entry((hash, stage, USUAL)).map(|e| ((e.mark, stage), hash))).collect();
        Twins { known, marks }
    }

    fn binds(&self, entry: &Entry) -> &[u8] {
        &self.map.bytes()[entry.at..entry.at + entry.bindings]
    }

    /// The other pack, where this one does not have the program.
    fn behind(&self, key: (u64, Stage, u8)) -> Option<&Self> {
        self.more.as_deref().filter(|more| self.entry(key).is_none() && more.entry(key).is_some())
    }

    /// Whether program `hash` of `stage` has a raw form.
    pub(super) fn has_raw(&self, hash: u64, stage: Stage) -> bool {
        self.raw.as_ref().is_some_and(|raw| raw.has(hash, stage))
    }

    /// Whether any has.
    pub(crate) fn any_raw(&self) -> bool {
        self.raw.as_ref().is_some_and(|raw| !raw.programs.is_empty())
    }

    /// Programs of a folder run in the place of the pack's, for tests: the code of `<hash>.<stage>.dxil`, with the bindings of the one it
    /// stands in for.
    pub(crate) fn with_others(self, folder: Option<PathBuf>) -> Self {
        Self { others: folder, ..self }
    }

    fn other_file(&self, hash: u64, stage: Stage) -> Option<PathBuf> {
        Some(self.others.as_ref()?.join(format!("{hash:016x}.{}.dxil", name(stage).replace(' ', "-"))))
    }

    fn other(&self, hash: u64, stage: Stage) -> Option<Code> {
        let file = self.other_file(hash, stage)?;
        let map = Map::of(&file).ok()?;
        tracing::warn!(file = %file.display(), "PC renderer: a program of a folder runs in the place of the pack's");
        Some(Code { at: 0, len: map.len, map: Arc::new(map) })
    }

    /// Whether it has a finished program `hash` of `stage`.
    pub(super) fn has(&self, hash: u64, stage: Stage) -> bool {
        self.entry((hash, stage, USUAL)).is_some() || self.behind((hash, stage, USUAL)).is_some()
    }

    fn entry(&self, key: (u64, Stage, u8)) -> Option<&Entry> {
        self.programs.binary_search_by(|e| e.key().cmp(&key)).ok().map(|i| &self.programs[i])
    }

    /// Program `hash` of `stage`; none where the pack does not have it or its binding data does not read ([`Self::program`] says which).
    pub fn find(&self, hash: u64, stage: Stage) -> Option<Program> {
        self.program(hash, stage).ok()
    }

    /// [`Self::find`] with the reason.
    pub fn program(&self, hash: u64, stage: Stage) -> Result<Program, String> {
        if let Some(raw) = self.raw.as_ref().filter(|raw| raw.has(raw_of(hash), stage)) {
            return raw.program(raw_of(hash), stage);
        }
        if let Some(more) = self.behind((hash, stage, USUAL)) {
            return more.program(hash, stage);
        }
        let entry = self.entry((hash, stage, USUAL)).ok_or_else(|| format!("no finished {} program {hash:016x} in the pack", name(stage)))?;
        let bindings = entry.read.get_or_init(|| {
            let mut read = Bindings::read(&self.map.bytes()[entry.at..entry.at + entry.bindings])?;
            sampler_places::of_program(hash, &mut read.static_samplers, samplers::programs_finer());
            let of = if stage == Stage::Quad { Stage::Pixel } else { stage };
            if read.stage == of { Ok(Arc::new(read)) } else { Err(format!("its binding data is that of a {} program", name(read.stage))) }
        });
        if bindings.is_err() {
            self.look(entry);
        }
        let bindings = bindings.clone().map_err(|e| format!("{} program {hash:016x}: {e}", name(stage)))?;
        let code = self.other(hash, stage).unwrap_or_else(|| {
            let code = self.code(entry);
            // (The newer ones are all of the usual form: in the place of a raw one it would be as if nobody had asked for that.)
            match self.newer(entry, &code).filter(|_| !self.is_raw) {
                Some(newer) => Code { map: Arc::new(Map::ours(newer)), at: 0, len: newer.len() },
                None => self.woven(entry).unwrap_or(code),
            }
        });
        Ok(Program { code, bindings })
    }

    /// What of ours runs in the place of `code`, which the pack has for `entry`.
    fn newer(&self, entry: &Entry, code: &[u8]) -> Option<&'static [u8]> {
        let bindings = &self.map.bytes()[entry.at..entry.at + entry.bindings];
        super::renewed::of(entry.hash, entry.stage, code)
            .or_else(|| super::renewed::face(entry.hash, entry.stage, code).filter(|_| self.keeps_faces()))
            .or_else(|| super::shorter::of(self.shorter_name(entry), entry.stage, bindings, code))
    }

    /// Has the journal name the shorter programs none of its own makes room for ([`super::shorter`]).
    pub(super) fn say_what_is_not_shorter(&self) {
        super::shorter::say_left_out(|hash, stage| {
            let of = self.behind((hash, stage, USUAL)).unwrap_or(self);
            let entry = of.entry((hash, stage, USUAL))?;
            let (bindings, code) = of.map.bytes()[entry.at..entry.at + entry.bindings + entry.code].split_at(entry.bindings);
            super::renewed::of(hash, stage, code).is_none().then_some((bindings, code))
        });
    }

    /// The programs of `stage` it has in `form`.
    #[cfg(test)]
    pub(super) fn all(&self, stage: Stage, form: u8) -> Vec<u64> {
        self.programs.iter().filter(|e| e.stage == stage && e.form == form).map(|e| e.hash).collect()
    }

    /// The binding data and the code the file has for a program in its usual form.
    #[cfg(test)]
    pub(super) fn parts(&self, hash: u64, stage: Stage) -> Option<(&[u8], &[u8])> {
        let entry = self.entry((hash, stage, USUAL))?;
        Some(self.map.bytes()[entry.at..entry.at + entry.bindings + entry.code].split_at(entry.bindings))
    }

    /// What the file has of a program in `form`.
    #[cfg(test)]
    pub(super) fn form(&self, hash: u64, stage: Stage, form: u8) -> Option<Code> {
        self.entry((hash, stage, form)).map(|entry| self.code(entry))
    }

    /// The pack's own code of program `hash`, where `ours` is the newer one that runs in its place, or the one with several lanes in a thread.
    pub(super) fn own(&self, hash: u64, stage: Stage, ours: &[u8]) -> Option<Code> {
        if let Some(more) = self.behind((hash, stage, USUAL)) {
            return more.own(hash, stage, ours);
        }
        let entry = self.entry((hash, stage, USUAL))?;
        let code = self.code(entry);
        let is_other = match self.newer(entry, &code) {
            Some(newer) => newer == ours,
            None => *self.woven(entry)? == *ours,
        };
        (is_other && *code != *ours).then_some(code)
    }

    /// Whether `code` is what the pack itself has for program `hash`.
    #[cfg(test)]
    pub(super) fn is_its_own(&self, hash: u64, stage: Stage, code: &[u8]) -> bool {
        self.entry((hash, stage, USUAL)).is_some_and(|entry| *self.code(entry) == *code)
    }

    /// The code of a joined program: of `stage` `Mesh` under a key of [`super::joined`], of `Pixel` or `Quad` under the program's hash.
    /// What it reads stands with the usual form.
    pub fn joined(&self, key: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((key, stage, JOINED)).unwrap_or(self);
        of.entry((key, stage, JOINED)).map(|e| of.code(e))
    }

    /// The code of program `hash` for a driver that refuses its usual form.
    pub(super) fn plain(&self, hash: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((hash, stage, PLAIN)).unwrap_or(self);
        of.entry((hash, stage, PLAIN)).map(|e| of.code(e))
    }

    /// The code of pixel program `hash` that leaves pixels out by their depth.
    pub(super) fn by_depth(&self, hash: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((hash, stage, BY_DEPTH)).unwrap_or(self);
        of.entry((hash, stage, BY_DEPTH)).map(|e| of.code(e))
    }

    /// Whether what lies in the file for `entry`, of which something is wrong, is what was written there; if it is not, the word goes beside
    /// the file.
    fn look(&self, entry: &Entry) {
        let there = || blake3::hash(&self.map.bytes()[entry.at..entry.at + entry.bindings + entry.code]);
        if self.damaged.load(Relaxed) || there().as_bytes()[..24] == entry.mark || self.damaged.swap(true, Relaxed) {
            return;
        }
        let what = format!("{} program {:016x}", name(entry.stage), entry.hash);
        let beside = PathBuf::from(format!("{}.{DAMAGED}", self.file.display()));
        match std::fs::write(&beside, &what) {
            Ok(()) => tracing::warn!("PC renderer: {} came to harm on the disk ({what} is not what was written); the next start makes it anew", self.file.display()),
            Err(why) => tracing::warn!("PC renderer: {} came to harm on the disk ({what} is not what was written): delete it, and the next start makes it anew ({why})", self.file.display()),
        }
    }

    /// The same for a code the card refuses. (One that is not out of the file has nothing to do with it.)
    pub(super) fn look_at(&self, code: &Code) {
        for pack in [Some(self), self.raw.as_deref(), self.more.as_deref(), self.packed.as_deref(), self.woven.as_deref()].into_iter().flatten().filter(|pack| Arc::ptr_eq(&pack.map, &code.map) && !pack.damaged.load(Relaxed)) {
            pack.programs.iter().filter(|e| e.at + e.bindings == code.at && e.code == code.len).for_each(|e| pack.look(e));
        }
    }

    fn code(&self, entry: &Entry) -> Code {
        Code { map: self.map.clone(), at: entry.at + entry.bindings, len: entry.code }
    }

    /// The keys of its joined programs of `stage`, rising.
    #[cfg(test)]
    pub(crate) fn joined_keys(&self, stage: Stage) -> impl Iterator<Item = u64> + '_ {
        self.programs.iter().filter(move |e| e.form == JOINED && e.stage == stage).map(|e| e.hash)
    }

    /// The programs it has as they are.
    pub fn programs(&self) -> impl Iterator<Item = (u64, Stage)> + '_ {
        let more = self.more.iter().flat_map(|more| &more.programs).filter(|e| self.entry(e.key()).is_none());
        self.programs.iter().chain(more).filter(|e| e.form == USUAL).map(|e| (e.hash, e.stage))
    }
}

/// The stage's name in a message.
pub(super) fn name(stage: Stage) -> &'static str {
    match stage {
        Stage::Quad => "quad mask pixel",
        Stage::Vertex => "vertex",
        Stage::Pixel => "pixel",
        Stage::Compute => "compute",
        Stage::Mesh => "mesh",
    }
}

/// The entries of the forms we use, sorted, every one inside the file and every code a container of its length.
fn index(file: &[u8]) -> Result<Vec<Entry>, String> {
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().expect("four bytes"));
    let u64_at = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().expect("eight bytes"));
    if file.len() < HEAD || !file.starts_with(TAG) {
        return Err("not a pack of programs".to_owned());
    }
    let count = u32_at(8) as usize;
    let data = HEAD + count * ENTRY;
    if data > file.len() {
        return Err(format!("a list of {count} programs in {} bytes", file.len()));
    }
    let mut out = Vec::with_capacity(count);
    for e in (HEAD..data).step_by(ENTRY) {
        let (hash, stage, form) = (u64_at(e), file[e + 8], file[e + 9]);
        let (code, at, bindings) = (u32_at(e + 12) as usize, u64_at(e + 16), u32_at(e + 48) as usize);
        let end = at.checked_add((bindings + code) as u64);
        if at < data as u64 || end.is_none_or(|end| end > file.len() as u64) {
            return Err(format!("program {hash:016x} lies outside the file"));
        }
        let Some(&stage) = STAGES.get(usize::from(stage)) else {
            return Err(format!("program {hash:016x} of stage number {stage}"));
        };
        if [USUAL, JOINED, PLAIN, PACKED, WOVEN, BY_DEPTH].contains(&form) {
            let mark = *file[e + 24..].first_chunk().expect("inside a row");
            out.push(Entry { hash, stage, form, at: at as usize, bindings, code, mark, read: OnceLock::new() });
        }
    }
    // (Written in this order; what a search depends on is not taken on trust.)
    out.sort_by_key(Entry::key);
    match out.windows(2).find(|p| p[0].key().cmp(&p[1].key()) == Ordering::Equal) {
        Some(twice) => Err(format!("program {:016x} stands in it twice", twice[0].hash)),
        None => Ok(out),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::bindings::tests::{COMPUTE, Data, MESH, PIXEL, VERTEX};
    use super::*;

    /// The pack of this PC, for the tests that go through all of it (another one: `LEONIDA_NATIVE_TEST_PACK=<file>`).
    pub(crate) fn real() -> PathBuf {
        std::env::var_os("LEONIDA_NATIVE_TEST_PACK").map_or_else(|| PathBuf::from(r"WORK\Mandy\bin-htest\shader-replace\native.pack"), PathBuf::from)
    }

    /// A pack to write: hash, stage, form, binding data, code.
    pub(crate) fn written(programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut at = (HEAD + ENTRY * programs.len()) as u64;
        let mut out = TAG.to_vec();
        out.extend((programs.len() as u32).to_le_bytes());
        out.extend([0; 4]);
        for (hash, stage, form, bindings, code) in programs {
            out.extend(hash.to_le_bytes());
            out.extend([*stage, *form, 0, 0]);
            out.extend((code.len() as u32).to_le_bytes());
            out.extend(at.to_le_bytes());
            out.extend(&blake3::hash(&[&bindings[..], code].concat()).as_bytes()[..24]);
            out.extend((bindings.len() as u32).to_le_bytes());
            out.extend([0; 4]);
            at += (bindings.len() + code.len()) as u64;
        }
        for (.., bindings, code) in programs {
            out.extend(bindings);
            out.extend(code);
        }
        out
    }

    /// A pack of these programs from a file of its own.
    pub(crate) fn pack(name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)]) -> Pack {
        let dir = std::env::temp_dir().join("leonida_native_pc_render_test");
        std::fs::create_dir_all(&dir).unwrap();
        // (Tests side by side may ask for the same name, and a file that is mapped cannot be written.)
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = dir.join(format!("{name}-{}-{}.pack", std::process::id(), MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&path, written(programs)).unwrap();
        let pack = Pack::open(&path).unwrap();
        // (Mapped, it may not go. It is a small one.)
        let _ = std::fs::remove_file(&path);
        pack
    }

    #[test]
    fn a_program_is_found_by_hash_and_stage_with_its_bindings() {
        let pixel = Data::of(PIXEL).with_words(3).written();
        let pack = pack(
            "found",
            &[
                (7, 0, 0, Data::of(PIXEL).with_words(6).written(), b"the quad one".to_vec()),
                (7, 2, 0, pixel, b"the pixel one".to_vec()),
                (7, 2, 1, vec![1], b"another form".to_vec()),
                (7, 2, 2, vec![], b"joined".to_vec()),
                (7, 2, 3, vec![], b"plain".to_vec()),
                (3, 4, 0, Data::of(MESH).written(), b"a mesh".to_vec()),
                (4, 1, 0, Data::of(PIXEL).written(), b"says pixel".to_vec()),
                (5, 1, 0, b"VSH5 and nonsense".to_vec(), b"x".to_vec()),
            ],
        );
        let found = pack.find(7, Stage::Pixel).unwrap();
        assert_eq!((&found.code[..], found.bindings.word_count()), (&b"the pixel one"[..], 4));
        assert_eq!(pack.find(7, Stage::Quad).unwrap().bindings.word_count(), 8);
        assert_eq!(&pack.find(3, Stage::Mesh).unwrap().code[..], b"a mesh");
        assert_eq!(&pack.joined(7, Stage::Pixel).unwrap()[..], b"joined");
        assert_eq!(&pack.plain(7, Stage::Pixel).unwrap()[..], b"plain");
        assert!(pack.joined(3, Stage::Mesh).is_none() && pack.plain(3, Stage::Mesh).is_none() && pack.find(3, Stage::Vertex).is_none());
        assert_eq!(pack.program(3, Stage::Vertex).err().unwrap(), "no finished vertex program 0000000000000003 in the pack");
        assert!(pack.program(4, Stage::Vertex).err().unwrap().contains("that of a pixel program"));
        assert!(pack.program(5, Stage::Vertex).err().unwrap().contains("digest"));
        assert_eq!(pack.programs().count(), 5);
        // Read once, the binding data is the same one for everybody; the code outlives the pack.
        assert!(Arc::ptr_eq(&found.bindings, &pack.find(7, Stage::Pixel).unwrap().bindings));
        drop(pack);
        assert_eq!(&found.code[..], b"the pixel one");
    }

    #[test]
    fn the_waters_program_has_its_samplers_with_16_texels() {
        let plain = [0x15, 1, 1, 1, 0, 1, 1, 0, 0, 12f32.to_bits()];
        let bindings = || Data { static_samplers: vec![plain], ..Data::of(PIXEL) }.written();
        let water = super::super::sampler_places::PLAIN_TOO[0];
        let pack = pack("water", &[(7, 2, 0, bindings(), b"another".to_vec()), (water, 2, 0, bindings(), b"water".to_vec()), (water, 0, 0, bindings(), b"the quad one".to_vec())]);
        let of = |hash, stage| pack.find(hash, stage).unwrap().bindings.static_samplers.iter().map(|s| (s.filter, s.max_anisotropy)).collect::<Vec<_>>();
        let finer = if super::super::samplers::programs_finer() { (0x55, 16) } else { (0x15, 1) };
        assert_eq!([of(7, Stage::Pixel), of(water, Stage::Pixel), of(water, Stage::Quad)], [[(0x15, 1)], [finer], [finer]]);
    }

    #[test]
    fn programs_of_mods_stand_behind_the_games_own() {
        let words = |n| Data::of(PIXEL).with_words(n).written();
        let dir = std::env::temp_dir().join(format!("leonida_native_pc_render_more_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("render.more.pack");
        let own = || pack("own", &[(1, 2, 0, words(3), b"the game's".to_vec()), (1, 2, 3, vec![], b"plain".to_vec())]);
        // (Without the file it is the same pack.)
        assert!(own().with_more(&file).program(2, Stage::Pixel).is_err());
        std::fs::write(&file, written(&[(1, 2, 0, words(5), b"another".to_vec()), (2, 2, 0, words(6), b"a mod's".to_vec()), (2, 2, 2, vec![], b"half".to_vec()), (2, 2, 3, vec![], b"its plain".to_vec())])).unwrap();
        let both = own().with_more(&file);
        let of = |hash| both.program(hash, Stage::Pixel).map(|p| (p.code.to_vec(), p.bindings.word_count()));
        assert_eq!((of(1), of(2)), (Ok((b"the game's".to_vec(), 4)), Ok((b"a mod's".to_vec(), 8))));
        assert_eq!([1, 2, 3].map(|hash| both.has(hash, Stage::Pixel)), [true, true, false]);
        assert_eq!(both.program(3, Stage::Pixel).err().unwrap(), "no finished pixel program 0000000000000003 in the pack");
        assert_eq!(both.programs().collect::<Vec<_>>(), [(1, Stage::Pixel), (2, Stage::Pixel)]);
        assert_eq!([1, 2].map(|hash| both.plain(hash, Stage::Pixel).unwrap().to_vec()), [b"plain".to_vec(), b"its plain".to_vec()]);
        assert_eq!(&both.joined(2, Stage::Pixel).unwrap()[..], b"half");
        // One that is no pack costs nobody the other.
        std::fs::write(dir.join("broken.pack"), b"nothing of the kind, but long enough").unwrap();
        assert!(own().with_more(&dir.join("broken.pack")).has(1, Stage::Pixel));
        drop(both);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What looks up the triangles that rays hit is ours for every program, or the pack's own for every one, and the renderer writes for them by the same word. It is
    /// found out once: what is asked for before, after or again is of the same kind.
    #[test]
    fn triangles_are_read_by_one_kind_of_programs_alone() {
        use super::super::renewed::faces::{as_a_pack_has_them, that_binds_otherwise};
        let six = as_a_pack_has_them();
        let rows = |of: &[(u64, Vec<u8>)]| of.iter().map(|(hash, code)| (*hash, 3, 0, Data::of(COMPUTE).written(), code.clone())).collect::<Vec<_>>();
        // (How many of them are not the pack's own.)
        let ours = |pack: &Pack, of: &[(u64, Vec<u8>)]| of.iter().filter(|(hash, _)| !pack.is_its_own(*hash, Stage::Compute, &pack.program(*hash, Stage::Compute).unwrap().code)).count();

        let whole = pack("faces", &rows(&six));
        assert_eq!(ours(&whole, &six[..1]), 1, "asked for before anybody asked what is kept");
        assert!(whole.keeps_faces() && whole.keeps_faces());
        assert_eq!(ours(&whole, &six), 6);
        for (hash, theirs) in &six {
            let code = whole.program(*hash, Stage::Compute).unwrap().code;
            assert_eq!(whole.own(*hash, Stage::Compute, &code).as_deref(), Some(&theirs[..]), "{hash:016x} has the pack's own behind it");
        }

        // One that binds something else, and all six stay the pack's own.
        for odd in 0..6 {
            let mut other = six.clone();
            other[odd].1 = that_binds_otherwise();
            let pack = pack("faces-odd", &rows(&other));
            assert_eq!((ours(&pack, &other), pack.keeps_faces(), ours(&pack, &other)), (0, false, 0), "{:016x}", six[odd].0);
        }

        // A mod's in the place of one that the game's pack lacks, and a raw form of one: nobody knows what those read.
        let dir = std::env::temp_dir().join(format!("leonida_native_pc_render_faces_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (more, raw) = (dir.join("render.more.pack"), dir.join("render.raw.pack"));
        std::fs::write(&more, written(&rows(&six[5..]))).unwrap();
        std::fs::write(&raw, written(&rows(&[(raw_of(six[2].0), six[2].1.clone())]))).unwrap();
        let with_more = pack("faces-more", &rows(&six[..5])).with_more(&more);
        assert_eq!((with_more.keeps_faces(), ours(&with_more, &six[..5])), (false, 0));
        assert_eq!(with_more.program(six[5].0, Stage::Compute).unwrap().code.to_vec(), six[5].1, "a mod's is its own, too");
        assert!(!pack("faces-raw", &rows(&six)).with_raw(&raw).keeps_faces());
        // (A mod's pack beside a whole one changes nothing.)
        assert!(pack("faces-beside", &rows(&six)).with_more(&more).keeps_faces());
        drop(with_more);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new version has made its pack, and what the one before made beside it is still there. The game and its preparation take the same files, and so do
    /// the names of what is prepared.
    #[test]
    fn other_forms_are_taken_where_they_were_made_for_it() {
        use super::super::{beside, packed, start::Places, woven};
        let dir = std::env::temp_dir().join(format!("leonida_native_pc_render_beside_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let places = Places { programs: dir.join("render.pack"), pipelines: dir.clone() };
        let bytes = written(&[(1, 2, 0, Data::of(PIXEL).with_words(3).written(), b"one".to_vec())]);
        let note = |name: &str, words: &str| std::fs::write(dir.join(format!("{name}.from")), format!("{words} {}", bytes.len())).unwrap();
        ["render.pack", packed::FILE, woven::FILE].iter().for_each(|name| std::fs::write(dir.join(name), &bytes).unwrap());
        note("render.pack", "game nvidia-32 7.1");
        let taken = |wanted, forms: &str| {
            note(packed::FILE, &packed::made_for(forms));
            note(woven::FILE, &woven::made_for(forms));
            beside::TEST_WANTED.set(Some(wanted));
            let pack = places.with_other_forms(Pack::open(&places.programs).unwrap());
            let named = places.packed().is_some_and(|file| file.is_ok());
            beside::TEST_WANTED.set(None);
            [pack.packed.is_some(), pack.woven.is_some(), named]
        };
        assert_eq!(taken(true, "game nvidia-32 7.1"), [true; 3]);
        assert_eq!(taken(true, "game nvidia-32 6.1"), [false; 3], "of the version before");
        assert_eq!(taken(false, "game nvidia-32 7.1"), [false; 3], "nobody wants them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_word_goes_beside_a_pack_that_came_to_harm() {
        let dir = std::env::temp_dir().join(format!("leonida_native_pc_render_damaged_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, word) = (dir.join("render.pack"), dir.join("render.pack.damaged"));
        let bindings = || Data::of(PIXEL).with_words(3).written();
        // (The third never read, whole as it is: the fault is in what made it, and another would be the same.)
        let good = written(&[(1, 2, 0, bindings(), b"one".to_vec()), (2, 2, 0, bindings(), b"two".to_vec()), (3, 2, 0, b"VSH5 and nonsense".to_vec(), b"three".to_vec())]);
        let at = |hash: u8| HEAD + 3 * ENTRY + usize::from(hash - 1) * (bindings().len() + 3);
        let opened = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = good.clone();
            change(&mut bytes);
            std::fs::write(&file, bytes).unwrap();
            Pack::open(&file).unwrap()
        };
        let pack = opened(&|_| {});
        let codes = [1, 2].map(|hash| pack.find(hash, Stage::Pixel).unwrap().code);
        codes.iter().for_each(|code| pack.look_at(code));
        assert!(pack.program(3, Stage::Pixel).is_err() && !word.exists());
        drop((codes, pack));
        // The binding data of the second is noughts.
        let pack = opened(&|bytes| bytes[at(2)..][..bindings().len()].fill(0));
        assert!(pack.program(1, Stage::Pixel).is_ok() && !word.exists());
        assert!(pack.program(2, Stage::Pixel).err().unwrap().contains("without its tag"));
        assert!(std::fs::read_to_string(&word).unwrap().contains("pixel program 0000000000000002"));
        std::fs::remove_file(&word).unwrap();
        drop(pack);
        // Its code is: only the card says so. A code from elsewhere says nothing of this file.
        let pack = opened(&|bytes| bytes[at(3) - 3..at(3)].fill(0));
        let of = |hash| pack.find(hash, Stage::Pixel).unwrap().code;
        pack.look_at(&of(1));
        pack.look_at(&Code { map: Arc::new(Map::ours(b"two")), ..of(2) });
        assert!(!word.exists());
        pack.look_at(&of(2));
        assert!(word.exists());
        drop(pack);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "reads all of this PC's pack (`LEONIDA_NATIVE_TEST_PACK=<file>`)"]
    fn every_program_of_this_pcs_pack_is_as_it_was_written() {
        let pack = Pack::open(&real()).unwrap();
        let whole = |e: &&Entry| blake3::hash(&pack.map.bytes()[e.at..e.at + e.bindings + e.code]).as_bytes()[..24] == e.mark;
        let n = pack.programs.iter().filter(whole).count();
        println!("{n} of {}", pack.programs.len());
        assert_eq!(n, pack.programs.len());
    }

    #[test]
    fn a_program_of_a_folder_runs_in_the_place_of_the_packs() {
        let folder = std::env::temp_dir().join(format!("leonida_native_pc_render_others_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let code = b"another program of the same bindings";
        std::fs::write(folder.join("0000000000000007.quad-mask-pixel.dxil"), code).unwrap();
        let words = |n| Data::of(PIXEL).with_words(n).written();
        let programs = [(7, 0, 0, words(6), b"the quad one".to_vec()), (7, 2, 0, words(3), b"the pixel one".to_vec())];
        let pack = pack("others", &programs).with_others(Some(folder.clone()));
        let quad = pack.find(7, Stage::Quad).unwrap();
        assert_eq!((&quad.code[..], quad.bindings.word_count()), (&code[..], 8));
        assert_eq!(&pack.find(7, Stage::Pixel).unwrap().code[..], b"the pixel one");
        drop((quad, pack));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_raw_form_stands_beside_the_usual_one() {
        const OF: u64 = 0x11;
        const ALONE: u64 = 0x22;
        let one = |hash: u64, code: &[u8]| (hash, 3u8, USUAL, Data::of(COMPUTE).written(), code.to_vec());
        let file = std::env::temp_dir().join(format!("leonida-native-raw-{}.pack", std::process::id()));
        std::fs::write(&file, written(&[one(OF, b"raw")])).unwrap();
        let both = pack("raw", &[one(OF, b"usual"), one(ALONE, b"alone")]).with_raw(&file);
        let code = |hash| both.program(hash, Stage::Compute).map(|p| p.code.to_vec());
        assert_eq!([code(OF), code(raw_of(OF)), code(ALONE)], [Ok(b"usual".to_vec()), Ok(b"raw".to_vec()), Ok(b"alone".to_vec())]);
        assert!(code(raw_of(ALONE)).is_err());
        assert!(both.any_raw() && both.has_raw(OF, Stage::Compute) && !both.has_raw(ALONE, Stage::Compute) && !both.has_raw(OF, Stage::Pixel));
        // (What is not there, or no pack, changes nothing.)
        assert!(!pack("raw-none", &[one(OF, b"usual")]).with_raw(Path::new(r"C:\there is no such pack")).any_raw());
        // (A mapped file cannot be written.)
        drop(both);
        std::fs::write(&file, [1; 64]).unwrap();
        assert!(!pack("raw-broken", &[one(OF, b"usual")]).with_raw(&file).any_raw());
        let _ = std::fs::remove_file(&file);
    }

    /// Of a program that a newer usual form runs in the place of ([`super::super::renewed`]), the raw form stays the raw pack's.
    #[test]
    fn a_newer_program_does_not_take_the_place_of_a_raw_form() {
        const HASH: u64 = 0x0e90_505e_ff27_4aa4;
        const NEWER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/0e90505eff274aa4.dxil"));
        // (Another program that binds the same.)
        let other = |mark: u8| {
            let mut code = NEWER.to_vec();
            code[4..20].fill(mark);
            code
        };
        let one = |code: Vec<u8>| (HASH, 3u8, USUAL, Data::of(COMPUTE).written(), code);
        let file = std::env::temp_dir().join(format!("leonida-native-raw-newer-{}.pack", std::process::id()));
        std::fs::write(&file, written(&[one(other(2))])).unwrap();
        let both = pack("raw-newer", &[one(other(1))]).with_raw(&file);
        let code = |hash| both.program(hash, Stage::Compute).unwrap().code.to_vec();
        assert!(code(HASH) == NEWER && code(raw_of(HASH)) == other(2));
        drop(both);
        let _ = std::fs::remove_file(&file);
    }

    /// What the game has under another hash, byte for byte, is known by the hash it has in [`super::super::shorter`].
    #[test]
    fn a_shorter_program_is_there_under_each_of_its_hashes() {
        let one = |hash, stage, form, binds: &[u8], code: &[u8]| (hash, stage, form, binds.to_vec(), code.to_vec());
        let usual = [
            one(9, 2, USUAL, b"binds", b"code"), one(1, 2, USUAL, b"binds", b"code"), one(2, 2, USUAL, b"binds", b"other code"), one(3, 2, USUAL, b"other", b"code"),
            one(4, 2, PLAIN, b"binds", b"code"), one(5, 0, USUAL, b"binds", b"code"), one(8, 4, USUAL, b"binds", b"mesh"), one(6, 4, USUAL, b"binds", b"mesh"), one(7, 4, USUAL, b"binds", b"mesh"),
        ];
        // (The pack has a packed form of one of the two mesh programs that are another's twins, and ours has none.)
        let pack = Pack { packed: Some(Box::new(pack("twins-packed", &[one(7, 4, PACKED, b"binds", b"packed")]))), ..pack("twins", &usual) };
        assert!(pack.twins.set(pack.twins_of([(9, Stage::Pixel), (8, Stage::Mesh)].into_iter())).is_ok());
        let name = |hash, stage, form| pack.shorter_name(pack.entry((hash, stage, form)).unwrap());
        assert_eq!([9, 1, 2, 3].map(|hash| name(hash, Stage::Pixel, USUAL)), [9, 9, 2, 3]);
        assert_eq!([name(4, Stage::Pixel, PLAIN), name(5, Stage::Quad, USUAL)], [4, 5]);
        assert_eq!([8, 6, 7].map(|hash| name(hash, Stage::Mesh, USUAL)), [8, 8, 7]);
    }

    #[test]
    fn a_file_that_is_no_pack_is_refused() {
        let good = written(&[(1, 2, 0, vec![1, 2], vec![3])]);
        assert_eq!(index(&good).unwrap().len(), 1);
        for n in 0..good.len() {
            assert!(index(&good[..n]).is_err(), "cut at {n}");
        }
        let mut huge = good.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(index(&huge).err().unwrap().contains("4294967295 programs"));
        let mut far = good.clone();
        far[HEAD + 16..HEAD + 24].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(index(&far).err().unwrap().contains("outside"));
        let mut stage = good;
        stage[HEAD + 8] = 5;
        assert!(index(&stage).err().unwrap().contains("stage number 5"));
        assert!(index(&written(&[(1, 2, 0, vec![], vec![]), (1, 2, 0, vec![], vec![])])).err().unwrap().contains("twice"));
        assert!(Pack::open(Path::new(r"C:\there is no such pack")).is_err());
    }

    /// The order the file is written in is not what the search depends on.
    #[test]
    fn a_pack_in_another_order_is_searched_as_well() {
        let programs: Vec<_> = [9u64, 2, 5, 7, 1].iter().map(|&h| (h, 1, 0, Data::of(VERTEX).written(), h.to_le_bytes().to_vec())).collect();
        let pack = pack("order", &programs);
        for h in [9u64, 2, 5, 7, 1] {
            assert_eq!(&pack.find(h, Stage::Vertex).unwrap().code[..], h.to_le_bytes());
        }
    }

    /// (a) Every program of the real pack reads, as a program of its stage, and its code is one whole container.
    #[test]
    #[ignore = "needs the pack of the game's programs"]
    fn every_finished_program_reads() {
        let began = std::time::Instant::now();
        let pack = Pack::open(&real()).unwrap();
        let opened = began.elapsed();
        let mut count = std::collections::BTreeMap::new();
        let mut refused = Vec::new();
        for (hash, stage) in pack.programs() {
            match pack.program(hash, stage) {
                Ok(p) => {
                    let len = u32::from_le_bytes(p.code[24..28].try_into().unwrap()) as usize;
                    assert!(p.code.starts_with(b"DXBC") && len == p.code.len(), "{hash:016x}");
                    *count.entry(stage).or_insert(0) += 1;
                }
                Err(e) => refused.push(e),
            }
        }
        println!("opened in {opened:?}, all read after {:?}: {count:?}; refused: {refused:?}", began.elapsed());
        assert!(refused.is_empty());
        assert_eq!(count.values().sum::<usize>(), pack.programs().count());
    }
}
