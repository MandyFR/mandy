// Mandy's `crates/leonida-gpu/src/pipeline/known.rs`, as it was before the fork (tag avant-fork-0912).
//! Every pipeline the title has ever created, kept on disk
//! (`LEONIDA_PIPELINE_BOOK`, on unless `0`), and their host pipelines made ahead of a run
//! (`leonida warm`), so that the driver's own cache on disk has them before
//! a draw asks for one.
//!
//! The title creates 84,000 pipelines while it loads and draws with some
//! 2,000 of them; which ones is known from earlier runs (`library`), and
//! those are made during loading. One met for the first time (a place never
//! seen, or everything after a change of the translator or of the driver) is
//! compiled when a draw wants it. Making all of them in the running title
//! (`LEONIDA_EARLY_ALL=1`) ended it inside the driver's compiler; made here,
//! a compiler that crashes or hangs ends a child process, costs that pipeline
//! alone and is named in `warm-bad.txt`: tried again once, then out for good
//! if it ends a process again ([`TWICE`]).
//!
//! Two files beside the library, both only ever added to (a torn end is cut
//! off): `known-shaders.bin` (stage, hash, length, container) and
//! `known-pipelines.bin` (length, then the key, the shaders' stages and
//! hashes, and the graphics state). They hold the title's own code: they stay
//! in the cache folder.
//!
//! `LEONIDA_PIPELINE_LEARN` (on unless `0`, with the book on): a third file
//! beside them, `learned-pipelines.bin`, of the same records, holds the host
//! pipelines the game made that the title never created (one made again for
//! the formats bound at a draw, a masked twin: [`learn`]), and the lists of
//! `leonida warm` and of the precompilation read it after the book
//! ([`walk_listed`]). A masked twin's shader is written with its form
//! ([`MASKED`]). It stays on this PC, in the cache folder.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::Shader;
use super::host::{GraphicsState, HostPipeline};
use super::unanswered::NoAnswer;

pub mod recipes;
// Leonida (this base): the tests of the forced adaptations and of the shipped file.
#[cfg(test)]
pub(super) mod base_tests;

const SHADERS: &str = "known-shaders.bin";
const PIPELINES: &str = "known-pipelines.bin";
/// The pipelines the game made that the title never created ([`learn`]), as [`PIPELINES`].
const LEARNED: &str = "learned-pipelines.bin";
/// In a record, a stage's number with this bit set: the shader is a masked twin (`Shader::masked`), and the
/// row of its form follows the hash (u32, little-endian; `u32::MAX` for none). Only learned records have it.
const MASKED: u8 = 0x80;
/// Stages by their number in the files.
const STAGES: [&str; 8] =
    ["vertex", "pixel", "domain", "hull", "geometry", "compute", "amplification", "mesh"];

/// `LEONIDA_PIPELINE_BOOK` (on by default on this line; `0`: off): the pipelines the title creates are kept.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_BOOK").is_none_or(|v| v != "0"))
}

/// `LEONIDA_PIPELINE_LEARN` (on by default on this line; `0`: off): the host pipelines the game made that the title never
/// created (made again for the formats bound at a draw, the masked twins of its pixel shaders) are put down
/// in `learned-pipelines.bin` beside the book, on this PC alone ([`learn`]), and the next `leonida warm`
/// and precompilation (`LEONIDA_PRECOMPILE_ALL`) make them with the book's ([`walk_listed`]): the book holds
/// what the title creates, some 89,000 pipelines, and a session draws with these others too, each compiled
/// in the game the first time. Needs the book (`LEONIDA_PIPELINE_BOOK`, on by default) in the game: the learned
/// records name its shaders' file.
pub fn learn_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_LEARN").is_none_or(|v| v != "0"))
}

struct Book {
    dir: PathBuf,
    keys: HashSet<[u8; 16]>,
    shaders: HashSet<[u8; 32]>,
    /// Not yet written: shaders, then pipelines.
    new: [Vec<u8>; 2],
    added: usize,
    /// The learned pipelines' keys ([`learn`]), those not written yet, how many they are, and how many this
    /// run learned.
    learned: HashSet<[u8; 16]>,
    new_learned: Vec<u8>,
    learned_added: usize,
    learned_run: usize,
}

static BOOK: OnceLock<Option<Mutex<Book>>> = OnceLock::new();

fn book() -> Option<&'static Mutex<Book>> {
    BOOK.get_or_init(|| super::make::reading(read_book)).as_ref()
}

fn read_book() -> Option<Mutex<Book>> {
    let dir = super::library::folder().filter(|_| on())?;
    std::fs::create_dir_all(&dir).ok()?;
    let mut keys = HashSet::new();
    let mut shaders = HashSet::new();
    let mut learned = HashSet::new();
    // Where each file's last whole entry ends; `None` when the file could not be read (held by another
    // program, a read error): it is then not cut, where an end of 0 cut the whole book away.
    let ends = [
        walk_shaders_read(&dir, |_, hash, _, _| {
            let _ = shaders.insert(hash);
        }),
        walk_pipelines_read(&dir, |_, bytes| {
            keys.extend(bytes.first_chunk::<16>().copied());
        }),
        // (Not read without the switch: the file is left as it is.)
        if learn_on() {
            walk_entries_read(&dir.join(LEARNED), |_, bytes| {
                learned.extend(bytes.first_chunk::<16>().copied());
            })
        } else {
            None
        },
    ];
    for (file, end) in [SHADERS, PIPELINES, LEARNED].iter().zip(ends) {
        let path = dir.join(file);
        if let Some(end) = end
            && std::fs::metadata(&path).is_ok_and(|m| m.len() > end)
            && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path)
        {
            let _ = f.set_len(end);
        }
    }
    tracing::info!(pipelines = keys.len(), shaders = shaders.len(), "title pipelines known from earlier runs");
    if learn_on() {
        tracing::info!(learned = learned.len(), "pipelines learned in the game by earlier runs (LEONIDA_PIPELINE_LEARN)");
    }
    let _ = WRITER.set(writer::Writer::start(flush).ok()?);
    Some(Mutex::new(Book {
        dir,
        keys,
        shaders,
        new: Default::default(),
        added: 0,
        learned,
        new_learned: Vec::new(),
        learned_added: 0,
        learned_run: 0,
    }))
}

/// The 16 bytes a key's 32 hex digits stand for (zeros where they do not read).
fn id_of(key: &str) -> [u8; 16] {
    let mut id = [0u8; 16];
    for (at, b) in id.iter_mut().enumerate() {
        *b = key.get(2 * at..2 * at + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0);
    }
    id
}

/// The title created a pipeline.
pub(super) fn note(key: &str, shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>) {
    let Some(book) = book() else { return };
    let id = id_of(key);
    let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
    if shaders.is_empty() || !book.keys.insert(id) {
        return;
    }
    let book = &mut *book;
    // Leonida (this base): the title's creations are never a quad mask variant (`quad`, [`encode`]).
    encode(id, shaders, graphics, &mut book.shaders, &mut book.new, false);
    book.added += 1;
}

/// The game made the host pipeline `key` of `shaders` and `graphics` (`LEONIDA_PIPELINE_LEARN`): one the
/// title never created (its creations are in the book from the moment it makes them) is put down once,
/// for the next precompile, with the shaders the book lacks. Whether it was new.
///
/// Leonida (this base): `quad`, the pipeline is the quad mask variant of `shaders` and `graphics` (beta's
/// `Pending::quad_of`, Mandy's masked twin): a shader has no mask here ([`encode`]).
pub(super) fn learn(key: &str, shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>, quad: bool) -> bool {
    if !learn_on() || shaders.is_empty() {
        return false;
    }
    let Some(book) = book() else { return false };
    let id = id_of(key);
    let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
    learn_into(&mut book, id, shaders, graphics, quad)
}

// Leonida (this base): `quad`, as [`learn`].
fn learn_into(book: &mut Book, id: [u8; 16], shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>, quad: bool) -> bool {
    if book.keys.contains(&id) || !book.learned.insert(id) {
        return false;
    }
    let mut new = [std::mem::take(&mut book.new[0]), Vec::new()];
    encode(id, shaders, graphics, &mut book.shaders, &mut new, quad);
    let [shaders_new, entry] = new;
    book.new[0] = shaders_new;
    book.new_learned.extend(entry);
    book.learned_added += 1;
    book.learned_run += 1;
    true
}

/// Appends the pipeline `id` to `new` (shaders' file, then pipelines' file), and the shaders of it
/// `known` does not hold yet to the first. A masked twin's stage has [`MASKED`] and its form after the hash.
///
/// Leonida (this base): a shader has no mask (`Shader::mask`); with `quad` the pipeline is a quad mask variant
/// (beta's `Pending::quad_of`), written as Mandy wrote a masked twin whose form has no row
/// (`PixelMask { position_row: None }`): its pixel stage, or its last stage where it has none, with [`MASKED`]
/// and the row `u32::MAX`.
fn encode(
    id: [u8; 16],
    shaders: &[Arc<Shader>],
    graphics: Option<&GraphicsState>,
    known: &mut HashSet<[u8; 32]>,
    new: &mut [Vec<u8>; 2],
    quad: bool,
) {
    let mut entry = id.to_vec();
    entry.push(shaders.len() as u8);
    // Leonida (this base): the stage that carries the mask ([`MASKED`]) of a quad mask variant.
    let masked = quad.then(|| shaders.iter().position(|s| s.stage == "pixel").unwrap_or(shaders.len().saturating_sub(1)));
    for (at, s) in shaders.iter().enumerate() {
        let hash = *blake3::hash(&s.container).as_bytes();
        let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u8;
        entry.push(if masked == Some(at) { stage | MASKED } else { stage });
        entry.extend(hash);
        if masked == Some(at) {
            entry.extend(u32::MAX.to_le_bytes());
        }
        if known.insert(hash) {
            new[0].push(stage);
            new[0].extend(hash);
            new[0].extend((s.container.len() as u32).to_le_bytes());
            new[0].extend(&s.container);
        }
    }
    entry.push(u8::from(graphics.is_some()));
    if let Some(g) = graphics {
        g.put(&mut entry);
    }
    new[1].extend((entry.len() as u32).to_le_bytes());
    new[1].extend(entry);
}

/// The thread that writes what was noted, every two seconds or when asked
/// ([`flush_on_gpu_failure`]).
static WRITER: OnceLock<writer::Writer> = OnceLock::new();

/// A host GPU failure ends the process at once, and what was noted in the
/// last two seconds (the pipelines the next run needs most: those made just
/// before the device was lost) was not written yet. Asks the writer thread
/// to write it and waits a quarter of a second at most: the failing thread
/// may hold a lock the write needs, so it takes none itself. Best effort:
/// it returns once the write was tried, and a write that fails drops what
/// it was writing, as the periodic write does. After Yoshi-233's fix in
/// TaynanGT/Vice-Tay (33439c8), suggested by sharan104.
pub fn flush_on_gpu_failure() {
    if let Some(writer) = WRITER.get() {
        writer.request_flush(std::time::Duration::from_millis(250));
    }
}

/// The run ends as the console ends a title (the process is terminated
/// right after): as [`flush_on_gpu_failure`], the pipelines noted since the
/// last write are written first, waiting two seconds at most.
pub fn flush_on_exit() {
    if let Some(writer) = WRITER.get() {
        writer.request_flush(std::time::Duration::from_secs(2));
    }
}

mod writer {
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::time::Duration;

    /// The book's writer thread: writes every two seconds, and at once when
    /// asked, answering the request once the write is done.
    pub(super) struct Writer {
        requests: Sender<Sender<()>>,
    }

    impl Writer {
        pub(super) fn start(flush: impl Fn() + Send + 'static) -> std::io::Result<Self> {
            let (requests, pending) = mpsc::channel::<Sender<()>>();
            std::thread::Builder::new().name("leonida-known".into()).spawn(move || {
                loop {
                    let done = match pending.recv_timeout(Duration::from_secs(2)) {
                        Ok(done) => Some(done),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    flush();
                    if let Some(done) = done {
                        let _ = done.send(());
                    }
                }
            })?;
            Ok(Self { requests })
        }

        /// Asks for a write and waits for it up to `timeout`. The answer
        /// means the write was tried, not that it succeeded.
        pub(super) fn request_flush(&self, timeout: Duration) {
            let (done, finished) = mpsc::channel();
            if self.requests.send(done).is_ok() {
                let _ = finished.recv_timeout(timeout);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_request_returns_after_the_writer_wrote() {
            let (wrote, seen) = mpsc::channel();
            let writer = Writer::start(move || {
                let _ = wrote.send(());
            })
            .unwrap();
            writer.request_flush(Duration::from_secs(1));
            seen.try_recv().expect("written before the request returned");
        }

        #[test]
        fn a_stalled_write_does_not_hold_the_failing_thread() {
            let (started, entered) = mpsc::channel();
            let (release, stalled) = mpsc::channel::<()>();
            let writer = Writer::start(move || {
                let _ = started.send(());
                let _ = stalled.recv();
            })
            .unwrap();
            let (returned, finished) = mpsc::channel();
            std::thread::spawn(move || {
                writer.request_flush(Duration::from_millis(25));
                let _ = returned.send(());
            });
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
            finished.recv_timeout(Duration::from_secs(2)).expect("the request gave up waiting");
            let _ = release.send(());
        }
    }
}

/// Writes what was noted: the shaders first, which the pipelines of both lists name.
fn flush() {
    let Some(Some(book)) = BOOK.get() else { return };
    let (dir, new, added, learned, learned_added, learned_run, learned_held) = {
        let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
        if book.added == 0 && book.learned_added == 0 {
            return;
        }
        (
            book.dir.clone(),
            std::mem::take(&mut book.new),
            std::mem::take(&mut book.added),
            std::mem::take(&mut book.new_learned),
            std::mem::take(&mut book.learned_added),
            book.learned_run,
            book.learned.len(),
        )
    };
    for (file, bytes) in [SHADERS, PIPELINES, LEARNED].iter().zip([&new[0], &new[1], &learned]) {
        if bytes.is_empty() {
            continue;
        }
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(file))
            .and_then(|mut f| f.write_all(bytes));
        if let Err(e) = written {
            tracing::warn!(error = %e, file, "title pipelines not written down");
            return;
        }
    }
    if added > 0 {
        tracing::info!(pipelines = added, "title pipelines written down");
    }
    if learned_added > 0 {
        tracing::info!(
            written = learned_added,
            learned_this_run = learned_run,
            in_the_list = learned_held,
            "pipelines learned in the game written down for the next precompile (LEONIDA_PIPELINE_LEARN)"
        );
    }
}

/// Calls `f` with each container's stage, hash, place and length; where the
/// last whole one ends.
fn walk_shaders(dir: &Path, f: impl FnMut(u8, [u8; 32], u64, u32)) -> u64 {
    walk_shaders_read(dir, f).unwrap_or(0)
}

/// [`walk_shaders`]; `None` when the file could not be opened or read to its
/// end (an error other than a cut last entry).
fn walk_shaders_read(dir: &Path, mut f: impl FnMut(u8, [u8; 32], u64, u32)) -> Option<u64> {
    let file = std::fs::File::open(dir.join(SHADERS)).ok()?;
    let len = file.metadata().ok()?.len();
    let mut file = std::io::BufReader::new(file);
    let mut at = 0;
    let mut head = [0u8; 37];
    loop {
        match file.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return None,
        }
        let size = u32::from_le_bytes([head[33], head[34], head[35], head[36]]);
        if at + 37 + u64::from(size) > len {
            break;
        }
        file.seek_relative(i64::from(size)).ok()?;
        let mut hash = [0; 32];
        hash.copy_from_slice(&head[1..33]);
        f(head[0], hash, at + 37, size);
        at += 37 + u64::from(size);
    }
    Some(at)
}

/// The stage named by its number in the files.
pub(super) fn stage_name(n: u8) -> Option<&'static str> {
    STAGES.get(usize::from(n)).copied()
}

/// Calls `f` with the stage, the place, the length and the bytes of each container of `known-shaders.bin`
/// in `dir`, in file order; nothing if the file is not there. The whole file is read once, a container
/// at a time. For the fingerprint index of method 0x1c8 ([`super::deserialized_graphics`]).
pub(super) fn each_container(dir: &Path, mut f: impl FnMut(u8, u64, u32, &[u8])) {
    let mut places = Vec::new();
    walk_shaders(dir, |stage, _, place, size| places.push((stage, place, size)));
    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return };
    let mut bytes = Vec::new();
    for (stage, place, size) in places {
        bytes.resize(size as usize, 0);
        if file.seek(SeekFrom::Start(place)).is_ok() && file.read_exact(&mut bytes).is_ok() {
            f(stage, place, size, &bytes);
        }
    }
}

/// The container of `size` bytes at `place` in `known-shaders.bin` of `dir`.
pub(super) fn read_container(dir: &Path, place: u64, size: u32) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(dir.join(SHADERS)).ok()?;
    file.seek(SeekFrom::Start(place)).ok()?;
    let mut bytes = vec![0u8; size as usize];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// Calls `f` with each pipeline's number and entry; where the last whole one
/// ends.
fn walk_pipelines(dir: &Path, f: impl FnMut(usize, &[u8])) -> u64 {
    walk_pipelines_read(dir, f).unwrap_or(0)
}

/// [`walk_pipelines`]; `None` when the file could not be read.
fn walk_pipelines_read(dir: &Path, f: impl FnMut(usize, &[u8])) -> Option<u64> {
    walk_entries_read(&dir.join(PIPELINES), f)
}

/// Calls `f` with each entry's number and bytes of the file at `path` (each behind its length); where the last
/// whole one ends, `None` when the file could not be read.
fn walk_entries_read(path: &Path, mut f: impl FnMut(usize, &[u8])) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let (mut at, mut n) = (0, 0);
    while let Some(head) = bytes.get(at..at + 4) {
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(entry) = bytes.get(at + 4..at + 4 + size) else { break };
        f(n, entry);
        (at, n) = (at + 4 + size, n + 1);
    }
    Some(at as u64)
}

/// The pipelines to make ahead in `dir`: the book's, then with `LEONIDA_PIPELINE_LEARN` the learned ones
/// ([`LEARNED`]), numbered on from the book's. `leonida warm` hands its processes these numbers.
fn walk_listed(dir: &Path, f: impl FnMut(usize, &[u8])) {
    walk_listed_with(dir, learn_on(), f);
}

fn walk_listed_with(dir: &Path, learned: bool, mut f: impl FnMut(usize, &[u8])) {
    let mut book = 0;
    walk_pipelines(dir, |n, e| {
        book = n + 1;
        f(n, e);
    });
    if learned {
        walk_entries_read(&dir.join(LEARNED), |n, e| f(book + n, e));
    }
}

/// How many pipelines are known in `dir` (the learned ones included, [`walk_listed`]).
pub fn count(dir: &Path) -> usize {
    let mut n = 0;
    walk_listed(dir, |_, _| n += 1);
    n
}

/// The number of the first learned pipeline in [`keys`] (the book's count): those from it on were learned in
/// the game ([`learn`]).
pub fn learned_from(dir: &Path) -> usize {
    let mut n = 0;
    walk_pipelines(dir, |_, _| n += 1);
    n
}

/// The key of each pipeline known in `dir`, as the early list has it (the learned ones after the book's,
/// [`walk_listed`]).
pub fn keys(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    walk_listed(dir, |_, e| {
        all.push(e.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect());
    });
    all
}

/// The shaders of each pipeline of `dir` whose key is in `keys`: its key, and the stage and the hash of each, as the logs
/// name them (`vertex 0123456789abcdef pixel ...`). Nothing is translated.
pub fn shaders_of(dir: &Path, keys: &HashSet<&str>) -> HashMap<String, String> {
    let mut found = HashMap::new();
    if keys.is_empty() {
        return found;
    }
    // (With the learned ones, whatever `LEONIDA_PIPELINE_LEARN` says: a line of `warm-bad.txt` may be of one.)
    walk_listed_with(dir, true, |_, e| {
        let key: String = e.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect();
        if keys.contains(key.as_str())
            && let Some(shaders) = stages_said(e)
        {
            found.insert(key, shaders);
        }
    });
    found
}

/// Of the pipelines of `dir` whose key is in `keys`, those with a program that has a file among the replacements
/// (`crate::shader_replace::in_folder`), each with those programs, as [`shaders_of`] says them.
pub fn replaced_of(dir: &Path, keys: &HashSet<&str>) -> HashMap<String, String> {
    let replaced = |said: String| {
        let words: Vec<&str> = said.split(' ').collect();
        let of = words.chunks_exact(2).filter(|p| crate::shader_replace::in_folder(p[1], p[0]));
        of.map(|p| p.join(" ")).collect::<Vec<_>>().join(" ")
    };
    let of = shaders_of(dir, keys).into_iter().map(|(key, said)| (key, replaced(said)));
    of.filter(|(_, programs)| !programs.is_empty()).collect()
}

/// The stages of a pipeline's entry ([`encode`]) and their shaders' hashes; `None` for one cut short.
fn stages_said(entry: &[u8]) -> Option<String> {
    let (&count, mut rest) = entry.get(16..)?.split_first()?;
    let mut said = Vec::new();
    for _ in 0..count {
        let (head, after) = rest.split_first_chunk::<33>()?;
        let masked = head[0] & MASKED != 0;
        let hash: String = head[1..9].iter().map(|b| format!("{b:02x}")).collect();
        said.push(format!("{} {hash}", STAGES.get(usize::from(head[0] & !MASKED))?));
        rest = if masked { after.get(4..)? } else { after };
    }
    Some(said.join(" "))
}

/// Leonida: the key of each pipeline the game learned in `dir` (`learned-pipelines.bin`), whatever
/// `LEONIDA_PIPELINE_LEARN` says: with it off, [`keys`] leaves them out, and a `warm-bad.txt` line of one is neither
/// made again nor to be taken out (the game still makes such a pipeline when it meets it).
pub fn learned_keys(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    walk_entries_read(&dir.join(LEARNED), |_, e| {
        all.push(e.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect());
    });
    all
}

/// `LEONIDA_WARM_BAD_FP` (on unless `0`): `warm-bad.txt` lines carry the fingerprint
/// ([`fingerprint`]) a pipeline ended a process on, and [`bad_keys`] keeps it out only under that
/// one; the game's guard reads it the same way. A driver or a translation that mends the pipeline
/// thus gets it back: without, its draws were left out in every later version. Off: every line is
/// out for good, as before.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `bad_keys`; author of that file in
/// Darner's history: trustno1-coder; Darner at https://git.gtahub.st/TrustNo1/Darner), GPL-3.0.
pub fn bad_fp_on() -> bool {
    leonida_core::switch::on_by_default("LEONIDA_WARM_BAD_FP")
}

/// The keys `warm-bad.txt` (`text`) holds against `fingerprint`: lines `<key> fp=<fingerprint>
/// <why>`, `<fingerprint> <key>`, or `<key> <why>` without one (out whatever the fingerprint).
/// A pipeline that ended a process stays out until the translator or the driver changes; a line
/// whose reason is the end of a process that was interrupted ([`interrupted`]) keeps none out.
pub fn bad_keys<'a>(text: &'a str, fingerprint: &str) -> HashSet<&'a str> {
    text.lines().filter_map(|line| bad_entry(line, fingerprint)).map(|(key, _)| key).collect()
}

/// One line of `warm-bad.txt` as [`bad_keys`] reads it under `fingerprint`: the key it keeps out
/// and the reason it gives ([`bad_why`]; none for `<fingerprint> <key>`).
pub fn bad_entry<'a>(line: &'a str, fingerprint: &str) -> Option<(&'a str, &'a str)> {
    let (key, recorded, why) = bad_words(line)?;
    let ours = recorded.is_none_or(|fp| fp.eq_ignore_ascii_case(fingerprint));
    (is_hex(key, 32) && ours && !interrupted(why)).then_some((key, why))
}

fn is_hex(word: &str, len: usize) -> bool {
    word.len() == len && word.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The key of a `warm-bad.txt` line, the fingerprint it names if it names one, and its reason.
fn bad_words(line: &str) -> Option<(&str, Option<&str>, &str)> {
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let second = words.next();
    Some(match second {
        Some(key) if is_hex(first, 16) && is_hex(key, 32) => (key, Some(first), ""),
        _ => {
            let recorded = second.and_then(|word| word.strip_prefix("fp=")).filter(|fp| is_hex(fp, 16));
            (first, recorded, bad_why(line))
        }
    })
}

/// Whether a `warm-bad.txt` line names the translation and driver its pipeline ended a process on. One that does not
/// (every line up to 2.1.4) may be of a driver or of a translation long gone.
pub fn bad_names_a_fingerprint(line: &str) -> bool {
    bad_words(line).is_some_and(|(_, recorded, _)| recorded.is_some())
}

/// What a `warm-bad.txt` line says after its key, and after the `fp=` that follows the key if it
/// has one: why the pipeline is listed ("" when the line says nothing more).
pub fn bad_why(line: &str) -> &str {
    fn after_word(s: &str) -> &str {
        s.trim_start().split_once(char::is_whitespace).map_or("", |(_, rest)| rest.trim_start())
    }
    let why = after_word(line);
    let why = if why.starts_with("fp=") { after_word(why) } else { why };
    why.trim_end()
}

/// The pipelines kept out, beside the pipeline library: each ended a precompile's process (`leonida warm`), and the
/// game never makes one (`guard`), nor does any earlier build that shares the folder.
pub const BAD_FILE: &str = "warm-bad.txt";

/// What a [`BAD_FILE`] line's reason ends with when its pipeline ended a precompile's process a second time, in a
/// precompile after the one of its first line: out for good (under the translation and driver the line names,
/// [`bad_fp_on`]). A line without it (every line an earlier build wrote) is
/// a first end, which a process ended from outside (Task Manager, `Stop-Process`, a bench that ends the game, the game
/// itself ended) cannot be told from by its exit code: the next precompile makes that pipeline again, and takes the
/// line out once it is made. Every line keeps the pipeline out of the game meanwhile, in this build and in earlier
/// ones (which read the first word of each line).
pub const TWICE: &str = "(twice)";

/// Whether `why`, what a [`BAD_FILE`] line says after its key ([`bad_why`]), ends with [`TWICE`]: its pipeline is out
/// for good.
pub fn twice(why: &str) -> bool {
    let why = why.trim_end();
    why == TWICE || why.strip_suffix(TWICE).is_some_and(|rest| rest.ends_with(char::is_whitespace))
}

/// How a process ends that was interrupted: STATUS_CONTROL_C_EXIT (Ctrl+C or Ctrl+Break in its
/// console, or the console closed).
const INTERRUPTED_EXIT: u32 = 0xC000_013A;

/// Whether `why`, what `leonida warm` says of the end of one of its processes (and writes in
/// `warm-bad.txt` after the key), is the end of a process that was interrupted
/// ([`INTERRUPTED_EXIT`], which `std` writes `exit code: 0xc000013a`; read in any case and
/// spacing). The precompile was stopped: the pipeline the process was at did nothing wrong.
pub fn interrupted(why: &str) -> bool {
    let Some((said, code)) = why.split_once(':') else { return false };
    let code = code.trim();
    let hex = code.strip_prefix("0x").or_else(|| code.strip_prefix("0X"));
    said.trim().eq_ignore_ascii_case("exit code")
        && hex.and_then(|hex| u32::from_str_radix(hex, 16).ok()) == Some(INTERRUPTED_EXIT)
}

/// What a driver's cached pipelines depend on besides the title's: the
/// translator with its settings, the driver, and the Direct3D 12 runtime
/// where it is not the one Mandy ships ([`crate::d3d12_runtime::other`]).
pub fn fingerprint() -> String {
    // The host first: whether it is an AMD card is part of the translation's key
    // (`leonida_shader::emit::amd::key_sources`), known once the host is made.
    let driver = crate::host::host().map(|host| host.driver());
    fingerprint_on(driver)
}

/// [`fingerprint`] with the driver `driver`, `None` with no host.
fn fingerprint_on(driver: Option<i64>) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&crate::shader_cache::translation());
    if let Some(driver) = driver {
        h.update(&driver.to_le_bytes());
        runtime_into(&mut h);
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// The Direct3D 12 runtime into `h`, where it is not the one Mandy ships: nothing with that one.
fn runtime_into(h: &mut blake3::Hasher) {
    if let Some(runtime) = crate::d3d12_runtime::other() {
        h.update(&crate::d3d12_runtime::bytes(runtime));
    }
}

/// Leonida: what a driver's cached pipelines depend on besides what is in each of them (its name, [`names`]):
/// the driver, the Direct3D 12 runtime as in [`fingerprint`], and the list of static samplers in `dir` (`static-samplers.txt`), made in its order at the start
/// so that the driver finds a pipeline with static samplers again (NVIDIA keeps their places). Not the
/// translator: a pipeline whose translated code, root signature and state a change of the translator or of its
/// settings left as they were keeps its name, and the driver keeps it by what is in it.
pub fn made_for(dir: &Path) -> String {
    made_on(dir, crate::host::host().map(|host| host.driver()))
}

/// [`made_for`] with the driver `driver`, `None` with no host.
fn made_on(dir: &Path, driver: Option<i64>) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"by content
");
    if let Some(driver) = driver {
        h.update(&driver.to_le_bytes());
        runtime_into(&mut h);
    }
    h.update(&std::fs::read(dir.join("static-samplers.txt")).unwrap_or_default());
    h.finalize().to_hex()[..16].to_owned()
}

/// Leonida: the library name of each pipeline of `which` (numbers in the file), in that order, as this process
/// would make it ([`HostPipeline::name_of`]): the hash of its translated code, root signature and graphics state.
/// `None` where it has no host pipeline here (a translation that fails, a stage the host lacks). Named on
/// `threads` threads; nothing is compiled. After Darner's `known::names` (TrustNo1/Darner, GPL-3.0).
pub fn names(dir: &Path, which: &[usize], threads: usize) -> Vec<Option<String>> {
    if which.is_empty() {
        return Vec::new();
    }
    let mut places = HashMap::new();
    walk_shaders(dir, |_, hash, at, len| {
        let _ = places.insert(hash, (at, len));
    });
    let wanted: HashMap<usize, usize> = which.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    let mut entries = vec![Vec::new(); which.len()];
    walk_listed(dir, |n, bytes| {
        if let Some(&i) = wanted.get(&n) {
            entries[i] = bytes.to_vec();
        }
    });
    let threads = threads.clamp(1, which.len());
    let (places, entries) = (&places, &entries);
    let mut named = vec![None; which.len()];
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                s.spawn(move || {
                    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return Vec::new() };
                    let mut read = |hash: &[u8; 32]| {
                        let &(at, len) = places.get(hash)?;
                        let mut bytes = vec![0; len as usize];
                        file.seek(SeekFrom::Start(at)).ok()?;
                        file.read_exact(&mut bytes).ok()?;
                        Some(bytes)
                    };
                    (t..entries.len())
                        .step_by(threads)
                        .map(|i| {
                            // Leonida (this base): with the quad mask variant's flag ([`parse`]).
                            let name = parse(&entries[i], &mut read)
                                .and_then(|(shaders, g, quad)| HostPipeline::name_of(&shaders, super::plain_raster::state(&shaders, g.as_deref()).as_deref(), quad));
                            (i, name)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for worker in workers {
            for (i, name) in worker.join().unwrap_or_default() {
                named[i] = name;
            }
        }
    });
    named
}

/// The translations of earlier runs are in `dir` (the pipeline library is
/// not used: what is made here is the driver's to keep). The static
/// samplers the game has listed beside the library are made at their places
/// first, as the game makes them, so that the driver keeps what is made here
/// for the game's pipelines (`super::places::use_list`).
///
/// Leonida (this base): no list of static samplers (`places.rs` is not on this base: the device makes its fixed
/// table, `super::samplers::prime`); the replacement shaders are opened, as the game opens them
/// (`apps/leonida/src/run.rs`), so that a replaced program has the same translation, and its pipeline the same
/// blob name, here as in the game.
pub fn use_translations(dir: PathBuf) {
    crate::shader_cache::use_shader_cache(dir);
    if let Err(e) = crate::shader_replace::open() {
        tracing::warn!(error = %e, "replacement shaders: not opened");
    }
}

/// Leonida: the pipeline cache in `dir` is used as the game uses it ([`store`]): named host pipelines are kept
/// as blobs there. Before anything makes the host device: the static samplers' places are then the game's, from
/// the list beside it.
pub fn use_library(dir: PathBuf) {
    super::library::use_pipeline_cache(dir);
}

/// Leonida: waits for the blob writer to write every blob a precompile process kept (ten minutes at most), without
/// the lists beside them, which the precompile's one store process writes (several processes write blobs at once;
/// each blob is written whole under a temporary name, the lists are not).
pub fn flush_blobs() {
    if !super::blobs::flush(std::time::Duration::from_secs(600)) {
        tracing::warn!("pipeline blobs: the writer has not written all it was given in ten minutes");
    }
}

/// Leonida: waits for the blob writer to write every blob [`store`] kept (ten minutes at most), then writes the
/// lists beside them: the process ends next.
pub fn save_library() {
    if !super::blobs::flush(std::time::Duration::from_secs(600)) {
        tracing::warn!("pipeline blobs: the writer has not written all it was given in ten minutes");
    }
    super::library::save(true);
}

/// Leonida: as [`make`], on `threads` threads (as the game's pipeline workers), with the pipeline
/// cache in use ([`use_library`]), as the game makes pipelines: each whose blob is kept under the name the game
/// looks it up by is passed over, the others are made (from the driver's cache, which [`make`]'s processes
/// filled, where it still has it) and their blob kept. `each` is told the number before, and after it the
/// milliseconds and how it came: 1 its blob is kept now, 4 the host refuses the pipeline as it is described
/// (`super::refused::take_described`: no blob of it can be kept here, and asking again changes nothing), 0 not kept.
///
/// The driver's own cache on disk does not keep all that the precompile's processes compile: of 400
/// pipelines a precompile had just made, 116 were compiled again by the next process to ask for them
/// (138 s; the other 284 in about 2 ms each), and a run of the game compiled some 1,700 in the world
/// right after a precompile (run d287, 2026-12-01). The blobs are ours: what is kept stays.
///
/// Where the card is lost, or has no memory for one ([`NoAnswer`]), none is begun after it, and it is not told.
pub fn store(
    dir: &Path,
    which: &[usize],
    threads: usize,
    each: impl FnMut(usize, Option<(f64, u8)>) + Send,
) -> Option<NoAnswer> {
    super::unanswered::watch();
    go_through(dir, which, threads, Through::Store, None, each).unanswered
}

/// Leonida: the pipelines of `which` (numbers in the file) whose blob is kept, each made once from its blob and let go
/// at once, on `threads` threads, as [`store`] goes through them: the driver sees the blob before the game, and keeps
/// what it makes of it in its own cache for this executable. One without a blob kept is passed over, nothing
/// compiled for it ([`super::library::only_if_kept`]). `each` is told the number before, and after it the
/// milliseconds and how it came: 1 made from its blob, 2 made again without it (its blob refused by the driver or
/// damaged: replaced, as the game does), 0 passed over (no blob kept, or not in the book), 3 not made though its blob
/// is kept (refused, and the making without it failed too). Past `until` no other pipeline is begun: those left are
/// not told. False when one was not made though its blob is kept (no other is begun after it) or the device is gone
/// at the end: the step's process then ends in error, and nothing is marked done.
///
/// Why: a blob the driver accepts is not always whole without its own cache. With that cache cold for a new
/// executable, a pipeline made from its blob in the game took 1,687 ms of driver time where it took 96 (RTX 5090,
/// 2026-12-15: "made from their blob" `longest`, none refused): a compile behind an accepted blob.
pub fn present(
    dir: &Path,
    which: &[usize],
    threads: usize,
    until: Option<std::time::Instant>,
    each: impl FnMut(usize, Option<(f64, u8)>) + Send,
) -> bool {
    let well = go_through(dir, which, threads, Through::Present, until, each).well;
    // SAFETY: a plain query on the host device.
    let device_there = crate::host::host().is_none_or(|host| unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    if !device_there {
        tracing::warn!("driver blobs: the device is gone");
    }
    well && device_there
}

/// How [`go_through`] ended.
struct Went {
    /// No pipeline whose blob is kept was left unmade ([`present`]).
    well: bool,
    /// Why none was begun any more ([`store`]).
    unanswered: Option<NoAnswer>,
}

/// What [`go_through`] does with each pipeline.
#[derive(Clone, Copy, PartialEq)]
enum Through {
    /// [`store`]: passed over when its blob is kept, else made and its blob kept.
    Store,
    /// [`present`]: made from its blob when one is kept, else passed over.
    Present,
}

/// [`store`] and [`present`]: the pipelines of `which` on `threads` threads, as `how` says, none begun past `until`.
/// `each` is told 1 for a pipeline kept ([`store`]) or made from its blob ([`present`]), 2 for one [`present`] made
/// again without its blob, 3 for one [`present`] did not make though its blob is kept (none begun after it: false),
/// 4 for one the host refuses as it is described ([`store`]), 0 otherwise. One of [`store`]'s that was not made for
/// nothing of its own ([`no_answer`]) is not told, and none is begun after it.
fn go_through(
    dir: &Path,
    which: &[usize],
    threads: usize,
    how: Through,
    until: Option<std::time::Instant>,
    each: impl FnMut(usize, Option<(f64, u8)>) + Send,
) -> Went {
    let mut places = HashMap::new();
    walk_shaders(dir, |stage, hash, at, len| {
        let _ = places.insert(hash, (stage, at, len));
    });
    let wanted: HashSet<usize> = which.iter().copied().collect();
    let mut entries = HashMap::new();
    walk_listed(dir, |n, bytes| {
        if wanted.contains(&n) {
            entries.insert(n, bytes.to_vec());
        }
    });
    let each = Mutex::new(each);
    let tell = |n: usize, came: Option<(f64, u8)>| (each.lock().unwrap_or_else(|e| e.into_inner()))(n, came);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::atomic::AtomicBool::new(false);
    let unanswered = Mutex::new(None);
    // (Fewer begin another while the PC is short of memory: `super::admission`.)
    let (memory, _) = super::precompile::Memory::new(threads.max(1), false);
    let left = || {
        next.load(std::sync::atomic::Ordering::Relaxed) < which.len()
            && until.is_none_or(|until| std::time::Instant::now() < until)
    };
    let take = |worker: &super::precompile::Worker| {
        worker.wait(left, |said| tracing::info!("pipelines: {said}"));
        which.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    };
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                let worker = memory.worker();
                let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return };
                let mut read = |hash: &[u8; 32]| {
                    let &(_, at, len) = places.get(hash)?;
                    let mut bytes = vec![0; len as usize];
                    file.seek(SeekFrom::Start(at)).ok()?;
                    file.read_exact(&mut bytes).ok()?;
                    Some(bytes)
                };
                while let Some(&n) = take(&worker) {
                    if until.is_some_and(|until| std::time::Instant::now() >= until) {
                        // (Every thread stops here: those left are not begun.)
                        next.store(which.len(), std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    let Some(entry) = entries.get(&n) else {
                        // Not in the book: answered all the same, so that the driver-blobs step goes past it.
                        if how == Through::Present {
                            tell(n, Some((0.0, 0)));
                        }
                        continue;
                    };
                    tell(n, None);
                    let began = std::time::Instant::now();
                    // Leonida (this base): with the quad mask variant's flag ([`parse`]). The host pipeline is let go
                    // as soon as it is made (`is_some`): nothing is held for the game.
                    let mut make = || {
                        parse(entry, &mut read)
                            .and_then(|(shaders, g, quad)| HostPipeline::new(&shaders, super::plain_raster::state(&shaders, g.as_deref()).as_deref(), quad))
                            .is_some()
                    };
                    let told = match how {
                        Through::Store => {
                            let _ = super::library::take_last_kept();
                            // A pipeline whose blob is kept is passed over: not made again.
                            let (made, passed) = super::library::unless_kept(&mut make);
                            let kept = super::library::take_last_kept();
                            match (made || passed, kept) {
                                (true, true) => 1,
                                (false, _) if super::refused::take_described() => 4,
                                _ => 0,
                            }
                        }
                        Through::Present => {
                            let _ = super::library::take_last_came();
                            let (made, _, asked) = super::library::only_if_kept(&mut make);
                            // Made from its blob (1), or made without it after its blob was refused or damaged (2);
                            // not made with its blob kept (3): the device gone, or refused twice. No other is begun.
                            match (made, super::library::take_last_came()) {
                                (true, 1) => 1,
                                (true, 2) => 2,
                                (false, _) if asked => {
                                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                                    next.store(which.len(), std::sync::atomic::Ordering::Relaxed);
                                    3
                                }
                                _ => 0,
                            }
                        }
                    };
                    if told == 0
                        && how == Through::Store
                        && let Some(why) = no_answer(began)
                    {
                        *unanswered.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
                        next.store(which.len(), std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    tell(n, Some((began.elapsed().as_secs_f64() * 1e3, told)));
                }
            });
        }
    });
    Went { well: !failed.into_inner(), unanswered: unanswered.into_inner().unwrap_or_else(|e| e.into_inner()) }
}

/// Makes the host pipelines of those of `which` (numbers in the file) and
/// lets each go again: the driver's cache on disk keeps them. `each` is told
/// the number before, and what came of it after: milliseconds, and 0 for none,
/// 1 for one, 2 for one that runs a translation where the driver refused a
/// replacement (`super::refused`) or the precompile gave one up (`super::fallback`): its name ([`names`]) is, or was
/// when the pipelines were named, the replacement's.
///
/// Where the card is lost, or has no memory for one ([`NoAnswer`]), nothing is told of that one and none comes after it.
/// `ask` says whether that is so of one that was not made ([`no_answer`]).
pub fn make(
    dir: &Path,
    which: &[usize],
    mut each: impl FnMut(usize, Option<(f64, u8)>),
    ask: impl Fn(std::time::Instant) -> Option<NoAnswer>,
) -> Option<NoAnswer> {
    let mut places = HashMap::new();
    walk_shaders(dir, |stage, hash, at, len| {
        let _ = places.insert(hash, (stage, at, len));
    });
    let mut file = std::fs::File::open(dir.join(SHADERS)).ok()?;
    let wanted: HashSet<usize> = which.iter().copied().collect();
    let mut entries = HashMap::new();
    walk_listed(dir, |n, bytes| {
        if wanted.contains(&n) {
            entries.insert(n, bytes.to_vec());
        }
    });
    let mut read = |hash: &[u8; 32]| {
        let &(_, at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    super::unanswered::watch();
    for n in which {
        let Some(entry) = entries.get(n) else { continue };
        each(*n, None);
        let began = std::time::Instant::now();
        // Leonida (this base): with the quad mask variant's flag ([`parse`]).
        let parsed = parse(entry, &mut read);
        let given_up = parsed.as_ref().is_some_and(|(shaders, ..)| gives_up(&key_said(entry), shaders));
        let made = parsed.and_then(|(shaders, g, quad)| HostPipeline::new(&shaders, super::plain_raster::state(&shaders, g.as_deref()).as_deref(), quad)).is_some();
        if !made && let Some(why) = ask(began) {
            return Some(why);
        }
        let came = if made { 1 + u8::from(super::refused::take_own() || given_up) } else { 0 };
        each(*n, Some((began.elapsed().as_secs_f64() * 1e3, came)));
    }
    None
}

/// Of the pipeline this thread asked for last, at `began`, which was not made: whether that says nothing of it.
pub fn no_answer(began: std::time::Instant) -> Option<NoAnswer> {
    // SAFETY: a plain query on the host device.
    let gone = crate::host::host().is_none_or(|host| unsafe { host.device.GetDeviceRemovedReason() }.is_err());
    NoAnswer::of(gone, super::refused::take_short() && super::unanswered::was_short(began))
}

/// The shaders and graphics states of the pipelines known in `dir` whose keys
/// `wanted` holds (as the early list writes them), in the file's order.
///
/// Leonida (this base): each with the quad mask variant's flag ([`parse`]).
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/known.rs), GPL-3.0-or-later.
#[allow(clippy::type_complexity)]
pub(super) fn recipes(dir: &Path, wanted: &HashSet<String>) -> Vec<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>, bool)> {
    let mut places = HashMap::new();
    walk_shaders(dir, |stage, hash, at, len| {
        let _ = places.insert(hash, (stage, at, len));
    });
    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return Vec::new() };
    let mut entries = Vec::new();
    // (A failed read leaves the entries read before it.)
    walk_listed(dir, |_, bytes| {
        let key: String = bytes.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect();
        if wanted.contains(&key) {
            entries.push(bytes.to_vec());
        }
    });
    let mut read = |hash: &[u8; 32]| {
        let &(_, at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    entries.iter().filter_map(|entry| parse(entry, &mut read)).collect()
}

/// [`recipes`] for all of `wanted` in batches of `size`, the book read once: each batch is handed to `each`, which
/// says whether to go on. (The shaders' places and the wanted entries' bytes are read once; a batch's shaders are
/// read as it is parsed.)
///
/// Leonida (this base): each with the quad mask variant's flag ([`parse`]).
#[allow(clippy::type_complexity)]
pub(super) fn recipe_batches(
    dir: &Path,
    wanted: &HashSet<String>,
    size: usize,
    mut each: impl FnMut(Vec<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>, bool)>) -> bool,
) {
    let mut places = HashMap::new();
    walk_shaders(dir, |stage, hash, at, len| {
        let _ = places.insert(hash, (stage, at, len));
    });
    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return };
    let mut entries = Vec::new();
    walk_listed(dir, |_, bytes| {
        let key: String = bytes.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect();
        if wanted.contains(&key) {
            entries.push(bytes.to_vec());
        }
    });
    let mut read = |hash: &[u8; 32]| {
        let &(_, at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    for chunk in entries.chunks(size.max(1)) {
        let batch = chunk.iter().filter_map(|entry| parse(entry, &mut read)).collect();
        if !each(batch) {
            return;
        }
    }
}

/// Leonida (this base): the shaders, the graphics state, and whether the record is a quad mask variant (a stage
/// with [`MASKED`]: Mandy's masked twin, beta's `Pending::quad_of` of the pipeline of these shaders and state). A
/// shader has no mask here (`Shader::masked`): the twin's form, its row, is read and left.
///
/// The colour targets are in the formats this host has for them ([`GraphicsState::stand_in_targets`]).
///
/// A pipeline the precompile gave up with its replacements is given its programs' translations (`super::fallback`):
/// whatever is done with it here, it is named, made and kept as such. None where a program has none.
#[allow(clippy::type_complexity)]
fn parse(
    entry: &[u8],
    read: &mut impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
) -> Option<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>, bool)> {
    let mut rest = entry.get(16..)?;
    let (&count, after) = rest.split_first()?;
    rest = after;
    let mut shaders = Vec::new();
    // Leonida (this base): whether a stage has [`MASKED`].
    let mut quad = false;
    for _ in 0..count {
        let (head, after) = rest.split_first_chunk::<33>()?;
        rest = after;
        let mut hash = [0; 32];
        hash.copy_from_slice(&head[1..]);
        let shader = super::shader(STAGES.get(usize::from(head[0] & !MASKED))?, &read(&hash)?);
        if head[0] & MASKED == 0 {
            shaders.push(shader);
            continue;
        }
        let (_row, after) = rest.split_first_chunk::<4>()?;
        rest = after;
        // Leonida (this base): the shader as it is, the pipeline a quad mask variant; the row is not kept.
        quad = true;
        shaders.push(shader);
    }
    let (&graphics, rest) = rest.split_first()?;
    let g = match graphics {
        0 => None,
        _ => {
            let mut g = GraphicsState::get(rest)?;
            g.stand_in_targets(crate::resource::target_format);
            // (The card says whether 16-bit depth is made in 32 bits, and is asked once for the run: with the host made.)
            if g.depth_format == DXGI_FORMAT_D16_UNORM {
                let _ = crate::host::host();
            }
            g.stand_in_depth(crate::depth16::depth, crate::depth16::bias);
            Some(Box::new(g))
        }
    };
    if gives_up(&key_said(entry), &shaders) {
        shaders = super::refused::as_translated(&shaders)?.0;
    }
    Some((shaders, g, quad))
}

/// The key of a pipeline's entry ([`encode`]), as the lists have it.
fn key_said(entry: &[u8]) -> String {
    entry.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether the pipeline `key` of `shaders` runs their translations in place of replacements the precompile gave up.
fn gives_up(key: &str, shaders: &[Arc<Shader>]) -> bool {
    use super::fallback::Standing;
    matches!(super::guard::standing(key, shaders), Some((Standing::Translated { .. }, _)))
}

/// Calls `$f` with each number of a graphics state but its input elements',
/// as a place of 32 bits, in one order.
macro_rules! numbers {
    ($g:expr, $f:ident) => {{
        $f!($g.blend.AlphaToCoverageEnable.0);
        $f!($g.blend.IndependentBlendEnable.0);
        for t in &mut $g.blend.RenderTarget {
            $f!(t.BlendEnable.0);
            $f!(t.LogicOpEnable.0);
            $f!(t.SrcBlend.0);
            $f!(t.DestBlend.0);
            $f!(t.BlendOp.0);
            $f!(t.SrcBlendAlpha.0);
            $f!(t.DestBlendAlpha.0);
            $f!(t.BlendOpAlpha.0);
            $f!(t.LogicOp.0);
            $f!(t.RenderTargetWriteMask);
        }
        $f!($g.sample_mask);
        $f!($g.rasterizer.FillMode.0);
        $f!($g.rasterizer.CullMode.0);
        $f!($g.rasterizer.FrontCounterClockwise.0);
        $f!($g.rasterizer.DepthBias);
        $f!($g.rasterizer.DepthClipEnable.0);
        $f!($g.rasterizer.MultisampleEnable.0);
        $f!($g.rasterizer.AntialiasedLineEnable.0);
        $f!($g.rasterizer.ForcedSampleCount);
        $f!($g.rasterizer.ConservativeRaster.0);
        $f!($g.depth.DepthEnable.0);
        $f!($g.depth.DepthWriteMask.0);
        $f!($g.depth.DepthFunc.0);
        $f!($g.depth.StencilEnable.0);
        $f!($g.depth.StencilReadMask);
        $f!($g.depth.StencilWriteMask);
        for face in [&mut $g.depth.FrontFace, &mut $g.depth.BackFace] {
            $f!(face.StencilFailOp.0);
            $f!(face.StencilDepthFailOp.0);
            $f!(face.StencilPassOp.0);
            $f!(face.StencilFunc.0);
        }
        $f!($g.strip_cut.0);
        $f!($g.topology.0);
        $f!($g.targets.NumRenderTargets);
        for format in &mut $g.targets.RTFormats {
            $f!(format.0);
        }
        $f!($g.depth_format.0);
        $f!($g.samples.Count);
        $f!($g.samples.Quality);
    }};
}

impl GraphicsState {
    /// The colour targets' formats as `format` gives them (`crate::resource::target_format`, as the game's own creations
    /// have them, [`GraphicsState::read`]). A record made on a card that renders to R9G9B9E5 names it, and a card that
    /// does not (NVIDIA) refused the 8 such pipelines of the shipped list (issue 4010); the game asks there for the ones
    /// with the stand-in, which these then are.
    fn stand_in_targets(&mut self, format: impl Fn(u32) -> u32) {
        for f in &mut self.targets.RTFormats {
            f.0 = format(f.0 as u32) as i32;
        }
    }

    /// The depth format and its bias as `format` and `bias` give them (`crate::depth16`, as the game's own creations have
    /// them, [`GraphicsState::read`]). A record made on a card with 16-bit depth names it. Where that depth is made in 32
    /// bits (an Arc of the B series) the game asks for a pipeline of the 32-bit one, which these then are: of the shipped
    /// list's 100,321 entries 22,593, nearly every shadow's, were made ahead there for nobody, and made again in play. An
    /// entry of such a card's own book names the 32-bit format already, and stays.
    fn stand_in_depth(&mut self, format: impl Fn(u32) -> u32, bias: impl Fn(u32, i32) -> i32) {
        let named = self.depth_format.0 as u32;
        self.rasterizer.DepthBias = bias(named, self.rasterizer.DepthBias);
        self.depth_format.0 = format(named) as i32;
    }

    /// The state as bytes.
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(self.depth_bounds));
        for f in [self.rasterizer.DepthBiasClamp, self.rasterizer.SlopeScaledDepthBias] {
            out.extend(f.to_le_bytes());
        }
        let mut plain = GraphicsState {
            blend: self.blend,
            sample_mask: self.sample_mask,
            rasterizer: self.rasterizer,
            depth: self.depth,
            strip_cut: self.strip_cut,
            topology: self.topology,
            targets: self.targets,
            depth_format: self.depth_format,
            samples: self.samples,
            ..Default::default()
        };
        macro_rules! write {
            ($x:expr) => {
                out.extend(($x as u32).to_le_bytes())
            };
        }
        numbers!(plain, write);
        out.push(self.inputs.len() as u8);
        for (e, name) in self.inputs.iter().zip(&self.names) {
            let name = name.as_bytes();
            out.push(name.len() as u8);
            out.extend(name);
            for v in [
                e.SemanticIndex,
                e.Format.0 as u32,
                e.InputSlot,
                e.AlignedByteOffset,
                e.InputSlotClass.0 as u32,
                e.InstanceDataStepRate,
            ] {
                out.extend(v.to_le_bytes());
            }
        }
    }

    fn get(bytes: &[u8]) -> Option<GraphicsState> {
        let mut g = GraphicsState::default();
        let (&bounds, mut rest) = bytes.split_first()?;
        g.depth_bounds = bounds != 0;
        let mut next = || {
            let (head, after) = rest.split_first_chunk::<4>()?;
            rest = after;
            Some(u32::from_le_bytes(*head))
        };
        g.rasterizer.DepthBiasClamp = f32::from_bits(next()?);
        g.rasterizer.SlopeScaledDepthBias = f32::from_bits(next()?);
        macro_rules! read {
            ($x:expr) => {
                $x = next()? as _
            };
        }
        numbers!(g, read);
        let (&count, mut rest) = rest.split_first()?;
        let mut elements = Vec::new();
        for _ in 0..count {
            let (&len, after) = rest.split_first()?;
            let (name, after) = after.split_at_checked(usize::from(len))?;
            let (numbers, after) = after.split_first_chunk::<24>()?;
            rest = after;
            let mut v = [0u32; 6];
            for (v, b) in v.iter_mut().zip(numbers.chunks_exact(4)) {
                *v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            elements.push((CString::new(name).ok()?, v));
        }
        g.names = elements.iter().map(|e| e.0.clone()).collect();
        g.inputs = g
            .names
            .iter()
            .zip(&elements)
            .map(|(name, (_, v))| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: v[0],
                Format: DXGI_FORMAT(v[1] as i32),
                InputSlot: v[2],
                AlignedByteOffset: v[3],
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(v[4] as i32),
                InstanceDataStepRate: v[5],
            })
            .collect();
        Some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the precompile notes it made is for one Direct3D 12 runtime, in both notes: another runtime than Mandy's
    /// refuses the pipelines, so they are to be made again for it. Without a host nothing is kept for a driver.
    #[test]
    fn both_notes_of_the_precompile_are_of_one_runtime() {
        use crate::d3d12_runtime::with_other;
        // A folder that is not there: the notes are of the driver and the runtime alone.
        let made = |driver| made_on(Path::new("no-such-folder"), driver);
        let next = Some([1, 621, 0, 0]);
        let windows = Some([10, 0, 26100, 10068]);
        for note in [&fingerprint_on as &dyn Fn(Option<i64>) -> String, &made] {
            let mandy = with_other(None, || note(Some(7)));
            assert_eq!(mandy, with_other(None, || note(Some(7))));
            assert_ne!(mandy, with_other(next, || note(Some(7))));
            assert_ne!(with_other(windows, || note(Some(7))), with_other(next, || note(Some(7))));
            assert_eq!(with_other(None, || note(None)), with_other(next, || note(None)));
        }
    }

    /// Leonida (this base): beta's `GraphicsState` is not `Clone` (Mandy's was, through `with_formats`, which this
    /// base lacks); the tests' copy, its input elements naming its own copies of the names.
    impl Clone for GraphicsState {
        fn clone(&self) -> Self {
            let names = self.names.clone();
            let inputs = self
                .inputs
                .iter()
                .zip(&names)
                .map(|(e, name)| D3D12_INPUT_ELEMENT_DESC { SemanticName: PCSTR(name.as_ptr().cast()), ..*e })
                .collect();
            GraphicsState {
                blend: self.blend,
                sample_mask: self.sample_mask,
                rasterizer: self.rasterizer,
                depth: self.depth,
                depth_bounds: self.depth_bounds,
                inputs,
                names,
                strip_cut: self.strip_cut,
                topology: self.topology,
                targets: self.targets,
                depth_format: self.depth_format,
                samples: self.samples,
                ..Default::default()
            }
        }
    }

    /// A record that names a target format this host does not render to is the pipeline with its stand-in, byte for byte
    /// (the one the game asks for there); nothing else of the state changes.
    #[test]
    fn a_records_targets_are_in_the_hosts_formats() {
        let state = |first: i32| {
            let mut g = GraphicsState::default();
            g.targets.NumRenderTargets = 2;
            g.targets.RTFormats[0] = DXGI_FORMAT(first);
            g.targets.RTFormats[1] = DXGI_FORMAT(28);
            g
        };
        let bytes = |g: &GraphicsState| {
            let mut out = Vec::new();
            g.put(&mut out);
            out
        };
        let mut g = state(67);
        g.stand_in_targets(|f| f);
        assert_eq!(bytes(&g), bytes(&state(67)), "a host that renders to it");
        g.stand_in_targets(|f| if f == 67 { 10 } else { f });
        assert_eq!(bytes(&g), bytes(&state(10)));
    }

    /// What the game asks for when the title creates a pipeline, and what the shipped list, made on another card, gives for
    /// it, have one description, and so one name on disk: also where the title's 16-bit depth is made in 32 bits. And the
    /// first start's note tells the two forms apart, so that a card with the second goes over its list again. (Each in a
    /// process of its own, for a host decides that once; on the software card, so that nobody's own is touched.)
    #[test]
    fn a_shadow_pipeline_of_the_list_is_the_one_the_game_asks_for() {
        const CHILD: &str = "LEONIDA_TEST_LIST_DEPTH";
        const NAME: &str = "pipeline::known::tests::a_shadow_pipeline_of_the_list_is_the_one_the_game_asks_for";
        if crate::cardwrite::tests::software_adapter().is_none() {
            return;
        }
        const NOTE: &str = "one description each, noted as ";
        let Some(wide) = std::env::var_os(CHILD) else {
            let [plain, wide] = ["0", "1"].map(|wide| {
                let out = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", NAME, "--nocapture"])
                    .envs([(CHILD, wide), ("LEONIDA_DEPTH16_AS_32", wide)])
                    .output()
                    .unwrap();
                let said = String::from_utf8_lossy(&out.stderr);
                let note = said.lines().find_map(|line| line.strip_prefix(NOTE)).map(str::to_owned);
                assert!(out.status.success() && note.is_some(), "32 bits: {wide}: {said}");
                note
            });
            assert_ne!(plain, wide, "the first start does not go over the list again");
            return;
        };
        crate::host::ON_SOFTWARE.store(true, std::sync::atomic::Ordering::Relaxed);
        let wide = wide == "1";
        /// A subobject of a stream: its type, then its data.
        #[repr(C)]
        struct Sub<T>(u32, T);
        let entry = |g: &GraphicsState| {
            // A key, one vertex program, and the state.
            let mut entry = vec![0u8; 16];
            entry.extend([1, 0]);
            entry.extend([7; 32]);
            entry.push(1);
            g.put(&mut entry);
            entry
        };
        let back = |g: &GraphicsState| parse(&entry(g), &mut |_| Some(vec![1, 2, 3, 4])).expect("an entry").1.expect("a state").describe();
        // The title's depth format and bias, and what another card's list has for them.
        for (title, bias, listed) in [(55, 0, (55, 0)), (55, 6, (55, 6)), (118, 6, (45, 6 << 8)), (20, 6, (20, 6)), (40, -3, (40, -3))] {
            let mut asked = GraphicsState::default();
            let bias = Sub(10, D3D12_RASTERIZER_DESC { DepthBias: bias, ..Default::default() });
            let depth = Sub(16, title as u32);
            // SAFETY: whole subobjects of these types.
            assert!(unsafe { asked.read(10, (&raw const bias).cast()) && asked.read(16, (&raw const depth).cast()) });
            assert_eq!(asked.depth_format.0, if title == 55 && wide { 40 } else { listed.0 }, "what the game asks for");
            let rasterizer = D3D12_RASTERIZER_DESC { DepthBias: listed.1, ..Default::default() };
            let other = GraphicsState { depth_format: DXGI_FORMAT(listed.0), rasterizer, ..Default::default() };
            assert_eq!(back(&other), asked.describe(), "the list's, depth format {title}, 32 bits: {wide}");
            assert_eq!(back(&asked), asked.describe(), "this card's own, depth format {title}, 32 bits: {wide}");
        }
        eprintln!("{NOTE}{}", super::super::precompile::naming());
    }

    /// A process that was interrupted (Ctrl+C, its console closed) ends with
    /// STATUS_CONTROL_C_EXIT, which `std` writes `exit code: 0xc000013a`; it is read in any case
    /// and spacing. A crash, or any other end, is not it.
    #[test]
    fn the_interrupted_exit_is_told_from_a_crash() {
        use std::os::windows::process::ExitStatusExt;
        let said = |code: u32| std::process::ExitStatus::from_raw(code).to_string();
        assert!(interrupted(&said(0xC000_013A)), "{}", said(0xC000_013A));
        assert!(interrupted("EXIT CODE: 0XC000013A"));
        assert!(interrupted("  exit code:   0xC000013a "));
        assert!(!interrupted(&said(0xC000_0005)));
        assert!(!interrupted(&said(0xC000_0142)));
        assert!(!interrupted(&said(1)));
        assert!(!interrupted("hung for 180 s"));
        assert!(!interrupted("compiler process stack overflow"));
        assert!(!interrupted("exit code: 0xc000013a0"));
        assert!(!interrupted("exit code: 0xc000013"));
        assert!(!interrupted("ended the compiler in a run: exit code: 0xc000013a"));
        // Only std's own words before the code: another reason that ends with the same value is no interrupt.
        assert!(!interrupted("hung for: 0xc000013a"));
        assert!(!interrupted(": 0xc000013a"));
        assert!(!interrupted(""));
    }

    /// A `warm-bad.txt` line of a process that was interrupted keeps no pipeline out, with a
    /// fingerprint or without; a crash's line does, as before.
    #[test]
    fn an_interrupted_process_keeps_no_pipeline_out() {
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let (c, d) = ("00112233445566778899aabbccddeeff", "ffeeddccbbaa99887766554433221100");
        let fp = "00000000000000aa";
        let text = format!(
            "{a} exit code: 0xc000013a\n{b} exit code: 0xc0000005\n{c} fp={fp} exit code: 0xC000013A\n{d} fp={fp} exit code: 0xc0000005\n"
        );
        assert_eq!(bad_keys(&text, fp), HashSet::from([b, d]));
        // The older form `<fingerprint> <key>` gives no reason: out as before.
        assert_eq!(bad_keys(&format!("{fp} {a}\n"), fp), HashSet::from([a]));
    }

    /// A `warm-bad.txt` line is of a second end of a process when its reason ends with the mark, spaces after it
    /// allowed; a line of a first end (every line an earlier build wrote) is not, nor one where the mark is part of a
    /// word. A marked line still keeps its pipeline out, and an interrupt's never does.
    #[test]
    fn a_second_end_of_a_process_is_told_by_its_mark() {
        let (a, fp) = ("0123456789abcdef0123456789abcdef", "00000000000000aa");
        assert!(twice(&format!("exit code: 0xc0000005 {TWICE}")));
        assert!(twice(&format!("hung for 180 s {TWICE}  ")));
        assert!(twice(TWICE));
        assert!(!twice("exit code: 0xc0000005"));
        assert!(!twice(""));
        assert!(!twice("x(twice)"));
        let line = format!("{a} fp={fp} exit code: 0xc0000005 {TWICE}");
        assert!(twice(bad_why(&line)));
        assert_eq!(bad_keys(&line, fp), HashSet::from([a]));
    }

    /// The book is cut only at the end of what was read: a file that cannot
    /// be read gives no end (it cut the whole book to 0), a cut last entry
    /// gives the end of the last whole one.
    #[test]
    fn the_walks_tell_a_file_not_read_from_an_end() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(walk_shaders_read(dir.path(), |_, _, _, _| {}), None);
        assert_eq!(walk_pipelines_read(dir.path(), |_, _| {}), None);
        let mut shaders = vec![1u8];
        shaders.extend([9u8; 32]);
        shaders.extend(3u32.to_le_bytes());
        shaders.extend([5u8; 3]);
        shaders.extend([2u8; 20]);
        std::fs::write(dir.path().join(SHADERS), &shaders).unwrap();
        let mut pipelines = 2u32.to_le_bytes().to_vec();
        pipelines.extend([7u8; 2]);
        pipelines.extend(9u32.to_le_bytes());
        std::fs::write(dir.path().join(PIPELINES), &pipelines).unwrap();
        let mut seen = 0;
        assert_eq!(walk_shaders_read(dir.path(), |_, _, _, _| seen += 1), Some(40));
        assert_eq!(seen, 1);
        assert_eq!(walk_pipelines_read(dir.path(), |_, _| {}), Some(6));
        assert_eq!(walk_shaders(dir.path(), |_, _, _, _| {}), 40);
    }

    #[test]
    fn a_state_comes_back_as_it_was() {
        let mut g = GraphicsState { sample_mask: 7, depth_bounds: true, ..Default::default() };
        g.rasterizer.DepthBias = -3;
        g.rasterizer.SlopeScaledDepthBias = 1.25;
        g.blend.RenderTarget[3].RenderTargetWriteMask = 5;
        g.depth.StencilReadMask = 9;
        g.targets.NumRenderTargets = 2;
        g.targets.RTFormats[1] = DXGI_FORMAT_R8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;
        g.names = vec![CString::new("POSITION").unwrap(), CString::new("T").unwrap()];
        g.inputs = g
            .names
            .iter()
            .enumerate()
            .map(|(n, name)| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: n as u32,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 2,
                AlignedByteOffset: D3D12_APPEND_ALIGNED_ELEMENT,
                InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
                InstanceDataStepRate: 4,
            })
            .collect();
        let mut bytes = Vec::new();
        g.put(&mut bytes);
        let back = GraphicsState::get(&bytes).expect("whole");
        assert_eq!(back.describe(), g.describe());
        assert!(GraphicsState::get(&bytes[..bytes.len() - 1]).is_none());
        assert!(GraphicsState::get(&bytes[..9]).is_none());
    }

    #[test]
    fn a_torn_end_is_not_read() {
        let dir = std::env::temp_dir().join(format!("leonida-known-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = Vec::new();
        for n in 0..3u8 {
            bytes.extend(20u32.to_le_bytes());
            bytes.extend([n; 20]);
        }
        std::fs::write(dir.join(PIPELINES), &bytes[..bytes.len() - 5]).unwrap();
        assert_eq!(count(&dir), 2);
        assert_eq!(keys(&dir)[1], "01".repeat(16));
        assert_eq!(walk_pipelines(&dir, |_, _| ()), 48);
        let mut shader = vec![5u8];
        shader.extend([9; 32]);
        shader.extend(4u32.to_le_bytes());
        shader.extend([1, 2, 3, 4]);
        let one = shader.len() as u64;
        shader.extend_from_slice(&shader.clone()[..20]);
        std::fs::write(dir.join(SHADERS), &shader).unwrap();
        let mut seen = Vec::new();
        assert_eq!(walk_shaders(&dir, |stage, hash, at, len| seen.push((stage, hash[0], at, len))), one);
        assert_eq!(seen, [(5, 9, 37, 4)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_book_describes_the_pipelines_wanted() {
        let dir = std::env::temp_dir().join(format!("leonida-known-recipes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (code_a, code_b) = ([1u8, 2, 3, 4], [5u8, 6, 7]);
        let (hash_a, hash_b) = (*blake3::hash(&code_a).as_bytes(), *blake3::hash(&code_b).as_bytes());
        let mut shaders = Vec::new();
        for (hash, code) in [(hash_a, &code_a[..]), (hash_b, &code_b[..])] {
            shaders.push(0u8);
            shaders.extend(hash);
            shaders.extend((code.len() as u32).to_le_bytes());
            shaders.extend(code);
        }
        std::fs::write(dir.join(SHADERS), &shaders).unwrap();
        // Three pipelines: [vertex a], [vertex a, pixel b] and one naming a shader the file lacks.
        let entry = |id: u8, parts: &[(u8, [u8; 32])]| {
            let mut e = vec![id; 16];
            e.push(parts.len() as u8);
            for (stage, hash) in parts {
                e.push(*stage);
                e.extend(hash);
            }
            e.push(0);
            e
        };
        let entries = [
            entry(1, &[(0, hash_a)]),
            entry(2, &[(0, hash_a), (1, hash_b)]),
            entry(3, &[(0, [9; 32])]),
        ];
        let mut book = Vec::new();
        for e in &entries {
            book.extend((e.len() as u32).to_le_bytes());
            book.extend(e);
        }
        std::fs::write(dir.join(PIPELINES), &book).unwrap();
        let key = |n: u8| format!("{n:02x}").repeat(16);
        let wanted: HashSet<String> = [key(2), key(3), key(4)].into_iter().collect();
        let made = recipes(&dir, &wanted);
        // The second is described; the third has a shader that is not in the file; the fourth is not known.
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].0.len(), 2);
        assert_eq!((made[0].0[0].stage, made[0].0[1].stage), ("vertex", "pixel"));
        assert!(made[0].1.is_none());
        assert!(recipes(&dir, &HashSet::new()).is_empty());
        assert!(recipes(&dir.join("nowhere"), &wanted).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pipeline the game made that the title never created (here: the title's pipeline made again for
    /// other formats, with a masked twin of its pixel shader) is learned once, after the book's in the list,
    /// and described again to the key the game gave it; one the book holds is not learned.
    ///
    /// Leonida (this base): the game makes no pipeline for other formats, and its masked twins are quad mask
    /// variants (`Pending::quad_of`, keyed `make::quad_key` of their pipeline's key): both learned ones here are
    /// quad mask variants, of the title's state and of another.
    #[test]
    fn a_learned_pipeline_comes_back_after_the_book_with_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let vertex = super::super::shader("vertex", &[11, 12, 13]);
        let pixel = super::super::shader("pixel", &[14, 15, 16, 17]);
        let mut g = GraphicsState { sample_mask: 1, ..Default::default() };
        g.targets.NumRenderTargets = 1;
        g.targets.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let title = super::super::make::Pending::new(vec![vertex.clone(), pixel.clone()], Some(Arc::new(g.clone())));
        let mut other = g.clone();
        other.targets.RTFormats[0] = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let made = [
            (vec![vertex.clone(), pixel.clone()], other.clone()),
            (vec![vertex.clone(), pixel.clone()], g.clone()),
        ];
        let mut book = Book {
            dir: dir.path().to_owned(),
            keys: HashSet::new(),
            shaders: HashSet::new(),
            new: Default::default(),
            added: 0,
            learned: HashSet::new(),
            new_learned: Vec::new(),
            learned_added: 0,
            learned_run: 0,
        };
        // The title's own goes into the book, as `note` puts it.
        let title_id = id_of(title.key());
        book.keys.insert(title_id);
        encode(title_id, &[vertex.clone(), pixel.clone()], Some(&g), &mut book.shaders, &mut book.new, false);
        assert!(!learn_into(&mut book, title_id, &[vertex.clone(), pixel.clone()], Some(&g), false), "the book has it");
        let mut keys = Vec::new();
        for (shaders, state) in &made {
            let p = super::super::make::Pending::new(shaders.clone(), Some(Arc::new(state.clone())));
            let key = super::super::make::quad_key(p.key());
            assert!(learn_into(&mut book, id_of(&key), shaders, Some(state), true));
            assert!(!learn_into(&mut book, id_of(&key), shaders, Some(state), true), "learned once");
            keys.push(key);
        }
        assert_eq!((book.learned_added, book.learned_run), (2, 2));
        std::fs::write(dir.path().join(SHADERS), &book.new[0]).unwrap();
        std::fs::write(dir.path().join(PIPELINES), &book.new[1]).unwrap();
        std::fs::write(dir.path().join(LEARNED), &book.new_learned).unwrap();
        let mut entries = Vec::new();
        walk_listed_with(dir.path(), true, |n, e| entries.push((n, e.to_vec())));
        assert_eq!(entries.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [0, 1, 2]);
        let mut without = 0;
        walk_listed_with(dir.path(), false, |_, _| without += 1);
        assert_eq!(without, 1, "without the switch, the book alone");
        assert_eq!(learned_from(dir.path()), 1);
        let mut file = std::fs::File::open(dir.path().join(SHADERS)).unwrap();
        let mut places = HashMap::new();
        walk_shaders(dir.path(), |_, hash, at, len| {
            places.insert(hash, (at, len));
        });
        let mut read = |hash: &[u8; 32]| {
            let &(at, len) = places.get(hash)?;
            let mut bytes = vec![0; len as usize];
            file.seek(SeekFrom::Start(at)).ok()?;
            file.read_exact(&mut bytes).ok()?;
            Some(bytes)
        };
        let back: Vec<String> = entries[1..]
            .iter()
            .map(|(_, e)| {
                let (shaders, g, quad) = parse(e, &mut read).expect("described");
                assert!(quad, "a quad mask variant");
                super::super::make::quad_key(super::super::make::Pending::new(shaders, g.map(Arc::from)).key())
            })
            .collect();
        assert_eq!(back, keys);
        let (_, _, title_quad) = parse(&entries[0].1, &mut read).expect("the book's own");
        assert!(!title_quad);
    }

    /// What the title creates is noted, read back and described again to the same key: the one
    /// the early list holds, so that the prefetch's pipeline is the title's.
    #[test]
    fn a_noted_pipeline_comes_back_with_the_key_the_title_made() {
        let dir = std::env::temp_dir().join(format!("leonida-known-roundtrip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shaders = vec![super::super::shader("vertex", &[1, 2, 3, 4, 5]), super::super::shader("pixel", &[6, 7, 8])];
        let mut g = GraphicsState { sample_mask: 3, ..Default::default() };
        g.rasterizer.DepthBias = 4;
        g.blend.RenderTarget[1].RenderTargetWriteMask = 7;
        g.targets.NumRenderTargets = 2;
        g.targets.RTFormats[0] = DXGI_FORMAT_R8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;
        g.names = vec![CString::new("POSITION").unwrap()];
        g.inputs = vec![D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(g.names[0].as_ptr().cast()),
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            ..Default::default()
        }];
        let made = super::super::make::Pending::new(shaders.clone(), Some(Arc::new(g.clone())));
        let compute_shaders = vec![super::super::shader("compute", &[9, 9])];
        let compute = super::super::make::Pending::new(compute_shaders.clone(), None);
        let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
        for (p, shaders, graphics) in [(&made, &shaders, Some(&g)), (&compute, &compute_shaders, None)] {
            let mut id = [0u8; 16];
            for (at, b) in id.iter_mut().enumerate() {
                *b = u8::from_str_radix(&p.key()[2 * at..2 * at + 2], 16).unwrap();
            }
            encode(id, shaders, graphics, &mut known, &mut new, false);
        }
        std::fs::write(dir.join(SHADERS), &new[0]).unwrap();
        std::fs::write(dir.join(PIPELINES), &new[1]).unwrap();
        let wanted: HashSet<String> = [made.key().to_owned(), compute.key().to_owned()].into_iter().collect();
        let back = recipes(&dir, &wanted);
        assert_eq!(back.len(), 2);
        let keys: Vec<String> = back
            .into_iter()
            .map(|(s, g, _)| super::super::make::Pending::new(s, g.map(Arc::from)).key().to_owned())
            .collect();
        assert_eq!(keys, [made.key().to_owned(), compute.key().to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
