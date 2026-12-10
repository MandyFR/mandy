//! What `leonida warm` and the first start (`apps/leonida/src/warm.rs`,
//! `first_start.rs`) ask of the book of pipelines the title ever created,
//! under Mandy's names (`leonida_hle::known_pipelines`).
//!
//! On this base the book is the list of the title's creations
//! (`created-pipelines.bin`, `created-shaders.bin`: `super::created`), and the
//! pipelines are made by the game's own path (`Pending::make`, the blobs'
//! writer, the warm manifest), so that what the precompile's processes keep
//! is what the game looks up: the same blob names, the same folder, the
//! same manifest identity. The pipelines the game made that the title never
//! created (Mandy's learned pipelines, `LEONIDA_PIPELINE_LEARN`) are here the
//! quad mask variants of the keys `quad-pipelines.txt` names: numbered after
//! the list's records ([`keys`], [`learned_from`]).
//!
//! The bad list's reading (`warm-bad.txt`: [`bad_keys`], [`interrupted`]) is
//! Mandy's, as it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::created::Keyed;
use super::make::Pending;

/// `LEONIDA_PIPELINE_LEARN` (on by default on this line; `0`: off): the host pipelines the game made that the title never
/// created (made again for the formats bound at a draw, the masked twins of its pixel shaders) are put down
/// in `learned-pipelines.bin` beside the book, on this PC alone (`learn`), and the next `leonida warm`
/// and precompilation (`LEONIDA_PRECOMPILE_ALL`) make them with the book's (`walk_listed`): the book holds
/// what the title creates, some 89,000 pipelines, and a session draws with these others too, each compiled
/// in the game the first time. Needs the book (`LEONIDA_PIPELINE_BOOK`, on by default) in the game: the learned
/// records name its shaders' file.
///
/// (On this base: the quad mask variants of `quad-pipelines.txt`'s keys, see the module; there is no
/// `learned-pipelines.bin`, no `LEONIDA_PIPELINE_BOOK` and no `LEONIDA_PRECOMPILE_ALL`.)
pub fn learn_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_LEARN").is_none_or(|v| v != "0"))
}

/// The list's records and the learned pipelines after them, keyed.
struct List {
    /// Each record's key, in file order: its number is its place.
    records: Vec<String>,
    /// The learned pipelines, numbered on from the records: the record each is the quad mask variant of, and its
    /// key.
    learned: Vec<(u64, String)>,
}

impl List {
    /// The pipeline numbered `n` ([`keys`]): its record's place, and whether it is that record's quad mask variant.
    fn item(&self, n: usize) -> Option<(u64, bool)> {
        if n < self.records.len() {
            return Some((n as u64, false));
        }
        self.learned
            .get(n - self.records.len())
            .map(|&(record, _)| (record, true))
    }

    fn keys(&self) -> Vec<String> {
        self.records
            .iter()
            .cloned()
            .chain(self.learned.iter().map(|(_, key)| key.clone()))
            .collect()
    }
}

/// The list made of the records (`keyed`) and, with `learn`, the quad mask variants of those of `quads` that can
/// be made and have a graphics state, in the records' order.
fn numbered(keyed: Vec<Keyed>, quads: &HashSet<String>, learn: bool) -> List {
    let learned = if learn {
        keyed
            .iter()
            .filter(|k| k.makeable && k.quad_able.is_some() && quads.contains(&k.key))
            .map(|k| (k.index, super::make::quad_key(&k.key)))
            .collect()
    } else {
        Vec::new()
    };
    List {
        records: keyed.into_iter().map(|k| k.key).collect(),
        learned,
    }
}

/// The list in `dir`; none if it does not read.
fn list(dir: &Path) -> Option<List> {
    match super::created::listed_keys(dir) {
        Ok(listed) => Some(numbered(
            listed.keyed,
            &super::created::quads_in(dir),
            learn_on(),
        )),
        Err(e) => {
            tracing::warn!(error = %e, "pipeline list: not read");
            None
        }
    }
}

/// The key of each pipeline known in `dir`, by its number: the list's records in file order, then the learned
/// ones ([`learn_on`]).
pub fn keys(dir: &Path) -> Vec<String> {
    list(dir).map_or_else(Vec::new, |list| list.keys())
}

/// The number of the first learned pipeline in [`keys`] (the list's records): those from it on were learned in
/// the game.
pub fn learned_from(dir: &Path) -> usize {
    super::created::count_listed(dir).map_or(0, |n| n as usize)
}

/// `LEONIDA_WARM_BAD_FP=1` (off by default): `warm-bad.txt` lines carry the fingerprint
/// ([`fingerprint`]) a pipeline ended a process on, and [`bad_keys`] keeps it out only under that
/// one; the game's guard reads it the same way. Off: every line is out for good, as before.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `bad_keys`; author of that file in
/// Darner's history: trustno1-coder; Darner at https://git.gtahub.st/TrustNo1/Darner), GPL-3.0.
pub fn bad_fp_on() -> bool {
    std::env::var_os("LEONIDA_WARM_BAD_FP").is_some_and(|v| v == "1")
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
    let hex = |word: &str, len| word.len() == len && word.bytes().all(|b| b.is_ascii_hexdigit());
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let second = words.next();
    let (key, recorded, why) = match second {
        Some(key) if hex(first, 16) && hex(key, 32) => (key, Some(first), ""),
        _ => {
            let recorded = second.and_then(|word| word.strip_prefix("fp=")).filter(|fp| hex(fp, 16));
            (first, recorded, bad_why(line))
        }
    };
    let ours = recorded.is_none_or(|fp| fp.eq_ignore_ascii_case(fingerprint));
    (hex(key, 32) && ours && !interrupted(why)).then_some((key, why))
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

/// What the blobs made depend on besides each pipeline's own: on this base, the warm manifest's identity (the
/// executable, the translation's settings, the driver, the D3D12 runtime, the few variables a pipeline follows from
/// and the blobs' folder: `super::manifest`), its first 16 hex digits. After the device.
pub fn fingerprint() -> String {
    crate::host::host();
    super::blobs::entries_dir()
        .and_then(super::manifest::identity_hex)
        .map_or_else(|| "0".repeat(16), |id| id[..16].to_owned())
}

/// Whether this build's warm manifest is on disk in this PC's blobs folder (after the device): without it, the
/// marks of pipelines made before are not to be trusted (the folder or the manifest was deleted).
pub fn kept_for_this_build() -> bool {
    crate::host::host();
    super::blobs::entries_dir().is_some_and(super::manifest::on_disk_for)
}

/// Leonida (this base): whether this PC's blobs folder for the device holds blobs (after the device): the marks of
/// pipelines made before are trusted only then (a precompile interrupted before its store wrote this build's
/// manifest keeps them; the folder deleted does not). `None` with no blobs folder at all ([`blobs_folder`]).
pub fn blobs_kept() -> Option<bool> {
    crate::host::host();
    blobs_kept_in(super::blobs::entries_dir())
}

/// [`blobs_kept`] for the blobs folder `dir` (none: no blobs folder). (Leonida, this base: in a function of its own
/// for its test.)
fn blobs_kept_in(dir: Option<&Path>) -> Option<bool> {
    dir.map(holds_blobs)
}

/// Leonida (this base): whether this device keeps pipeline blobs in a folder (after the device): not with
/// `LEONIDA_PIPELINE_BLOBS=0`, nor when the adapter or driver identity is unavailable. Without one nothing the
/// precompile makes is kept for a build: no blob, no warm manifest.
pub fn blobs_folder() -> bool {
    crate::host::host();
    super::blobs::entries_dir().is_some()
}

/// Leonida (this base): whether the warm manifest is switched on (`LEONIDA_WARM_MANIFEST`, not `0`): without it
/// the precompile's store names nothing and writes no manifest.
pub fn manifest_switched_on() -> bool {
    super::manifest::switched_on()
}

/// Whether `dir` holds a blob: blobs are kept in folders of two hex digits (`super::blobs`), the manifest beside
/// them is no blob.
fn holds_blobs(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.path().is_dir())))
}

/// Leonida: what a pipeline's name ([`names`]) is good for besides what is in it: on this base the blobs' folder
/// (adapter, driver, PIX mode) and the static samplers' places (`super::samplers`). After the device.
pub fn made_for(_dir: &Path) -> String {
    crate::host::host();
    let mut h = blake3::Hasher::new();
    h.update(b"by content\n");
    if let Some(entries) = super::blobs::entries_dir() {
        h.update(entries.as_os_str().as_encoded_bytes());
    }
    h.update(super::samplers::identity());
    h.finalize().to_hex()[..16].to_owned()
}

/// Leonida: the blob name of each pipeline of `which` (numbers in [`keys`]), in that order: on this base the name
/// the warm manifest has for it (nothing described, nothing compiled); `None` where it has none.
pub fn names(dir: &Path, which: &[usize], _threads: usize) -> Vec<Option<String>> {
    if which.is_empty() {
        return Vec::new();
    }
    load_manifest();
    let keys = keys(dir);
    which
        .iter()
        .map(|&n| keys.get(n).and_then(|key| super::manifest::expected(key)))
        .collect()
}

/// The translations of earlier runs are in `dir`, as the game has them: the replacement shaders opened and no
/// graphics pipeline kept once made (each is made for its blob). Before the device.
pub fn use_translations(dir: PathBuf) {
    crate::shader_cache::use_shader_cache(dir);
    if let Err(e) = crate::shader_replace::open() {
        tracing::warn!(error = %e, "replacement shaders: not opened");
    }
    super::make::configure_graphics_pipeline_residency(false);
}

/// Leonida: the pipelines' folder in `dir` is used as the game uses it: blobs kept there, the list read from
/// there. Before the device.
pub fn use_library(dir: PathBuf) {
    super::blobs::use_pipeline_cache(dir);
}

/// Whether the blobs' writer has written every blob it was given within `limit`.
fn written_within(limit: Duration) -> bool {
    let began = Instant::now();
    while super::blobs::queued_writes() > 0 {
        if began.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Leonida: waits for the blob writer to write every blob a precompile process kept (ten minutes at most), without
/// the lists beside them, which the precompile's one store process writes (several processes write blobs at once;
/// each blob is written whole under a temporary name, the lists are not).
pub fn flush_blobs() {
    if !written_within(Duration::from_secs(600)) {
        tracing::warn!(
            "pipeline blobs: the writer has not written all it was given in ten minutes"
        );
    }
}

/// Leonida: waits for the blob writer to write every blob [`store`] kept (ten minutes at most), then writes the
/// list of their names beside them (the warm manifest): the process ends next.
pub fn save_library() {
    flush_blobs();
    match super::manifest::flush() {
        Some(Ok(entries)) => tracing::info!(entries, "pipeline warm manifest: written"),
        Some(Err(e)) => tracing::warn!(error = %e, "pipeline warm manifest: not written"),
        None => {}
    }
}

/// The pipelines of `which` (numbers in [`keys`]) read from the list in `dir` as the game reads them: only their
/// containers are read. One that cannot be made (a container the store lacks, a number past the list) is not in
/// it.
fn wanted(dir: &Path, which: &[usize]) -> HashMap<usize, Arc<Pending>> {
    let records = learned_from(dir);
    // The learned ones' records are known from the whole list's keys only: read only when one is wanted.
    let known = which
        .iter()
        .any(|&n| n >= records)
        .then(|| list(dir))
        .flatten();
    let item = |n: usize| match &known {
        Some(known) => known.item(n),
        None => (n < records).then_some((n as u64, false)),
    };
    let chosen: HashSet<u64> = which
        .iter()
        .filter_map(|&n| item(n))
        .map(|(record, _)| record)
        .collect();
    let mut bases: HashMap<u64, Arc<Pending>> = HashMap::new();
    if let Err(e) = super::created::read_listed_these(dir, &chosen, |index, p| {
        bases.insert(index, Arc::new(p));
    }) {
        tracing::warn!(error = %e, "pipeline list: not read");
    }
    which
        .iter()
        .filter_map(|&n| {
            let (record, quad) = item(n)?;
            let base = bases.get(&record)?;
            Some((
                n,
                if quad {
                    Arc::new(Pending::quad_of(base))
                } else {
                    base.clone()
                },
            ))
        })
        .collect()
}

/// Leonida (this base): whether the store keeps a pipeline: it has a host pipeline (`made`), and the manifest names
/// a blob for it (`name`) that is on disk.
fn kept(made: bool, name: Option<String>, on_disk: impl Fn(&str) -> bool) -> bool {
    made && name.is_some_and(|name| on_disk(&name))
}

/// Leonida (this base): loads the warm manifest of this run's identity, the host device made first (the blobs'
/// folder and the identity follow it: before it, nothing is loaded, and the store would name nothing).
pub fn load_manifest() {
    crate::host::host();
    super::manifest::load();
}

/// Leonida (this base): the pipelines this build's warm manifest on disk names (after the device); `None` without
/// one: what the game will pass over undescribed.
pub fn manifest_entries() -> Option<usize> {
    crate::host::host();
    super::blobs::entries_dir().and_then(super::manifest::entries_on_disk_for)
}

/// Leonida (this base): the most compiles this PC's memory lets run at once, as the game caps its own workers: the
/// precompile caps its processes by it.
pub fn compile_memory_cap() -> usize {
    super::make::compile_memory_cap()
}

/// Leonida (this base): the identity of the warm manifest this process loaded, in hex; `None` while none is.
pub fn manifest_identity() -> Option<String> {
    super::manifest::loaded_identity_hex()
}

/// Leonida (this base): the digest of the settings this process's manifest identity takes in.
pub fn env_identity() -> String {
    super::manifest::env_hex()
}

/// Makes `p` as the game's workers make a pipeline nothing has asked for yet (for its blob, written by the
/// blobs' writer): whether it has a host pipeline.
fn make_one(p: &Pending) -> bool {
    if p.skipped() {
        return false;
    }
    p.make();
    !p.refused()
}

/// Leonida: as [`make`], on `threads` threads, with the warm manifest loaded, as the game makes pipelines: each
/// whose blob is kept under the name the game looks it up by is passed over, the others are made and their blob
/// kept, and each one's name goes into the manifest ([`save_library`] writes it). `each` is told the number before,
/// and after it the milliseconds and whether the pipeline's blob is kept now.
pub fn store(
    dir: &Path,
    which: &[usize],
    threads: usize,
    each: impl FnMut(usize, Option<(f64, bool)>) + Send,
) {
    load_manifest();
    let made = wanted(dir, which);
    let each = Mutex::new(each);
    let tell = |n: usize, came: Option<(f64, bool)>| {
        (each.lock().unwrap_or_else(|e| e.into_inner()))(n, came)
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                while let Some(&n) =
                    which.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let Some(p) = made.get(&n) else {
                        // A record that cannot be made: answered, its blob not kept.
                        tell(n, None);
                        tell(n, Some((0.0, false)));
                        continue;
                    };
                    tell(n, None);
                    let began = Instant::now();
                    let kept = kept(make_one(p), super::manifest::expected(p.key()), super::blobs::on_disk);
                    tell(n, Some((began.elapsed().as_secs_f64() * 1e3, kept)));
                }
            });
        }
    });
}

/// Makes the host pipelines of those of `which` (numbers in [`keys`]), each for its blob, as the game's workers
/// make a pipeline nothing has asked for: the blobs' writer keeps it. `each` is told the number before, and what
/// came of it after: milliseconds and whether there is one.
pub fn make(dir: &Path, which: &[usize], mut each: impl FnMut(usize, Option<(f64, bool)>)) {
    let made = wanted(dir, which);
    for &n in which {
        let Some(p) = made.get(&n) else {
            // A record that cannot be made (a container the store lacks): answered as having no host pipeline.
            each(n, None);
            each(n, Some((0.0, false)));
            continue;
        };
        each(n, None);
        let began = Instant::now();
        let there = make_one(p);
        each(n, Some((began.elapsed().as_secs_f64() * 1e3, there)));
    }
}

/// Translates `container` into the shader cache ahead of any run, after the device (the cache's key follows the
/// host): `Ok(true)` once it is there, or why it does not translate.
pub fn precompile_shader(container: &[u8]) -> Result<bool, String> {
    crate::host::host();
    crate::shader_cache::host_shader(container).map(|_| true)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Leonida (this base): a record naming a container the store lacks is answered as having no host pipeline,
    /// as a refused one: the precompile counts it (its progress reaches the end) instead of waiting for it.
    #[test]
    fn a_record_that_cannot_be_made_is_answered() {
        let dir = std::env::temp_dir().join(format!("leonida-book-unmakeable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // One compute creation naming a container (stage 5, its short hash) the store lacks: no store at all.
        let mut list = b"VICPSOS1".to_vec();
        let mut body = vec![1, 5];
        body.extend(0x0123_4567_89ab_cdefu64.to_le_bytes());
        body.push(0);
        list.extend((body.len() as u32).to_le_bytes());
        list.extend(body);
        std::fs::write(dir.join("created-pipelines.bin"), list).unwrap();
        assert_eq!(keys(&dir).len(), 1);
        let mut told = Vec::new();
        make(&dir, &[0], |n, came| told.push((n, came)));
        assert_eq!(told, [(0, None), (0, Some((0.0, false)))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): a precompile interrupted before its store keeps its marks (the blobs it made are on
    /// disk, its manifest not written yet); a blobs folder deleted does not.
    #[test]
    fn a_blobs_folder_holds_blobs_once_one_is_written() {
        let dir = std::env::temp_dir().join(format!("leonida-book-holds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!holds_blobs(&dir), "no folder");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!holds_blobs(&dir), "an empty folder");
        std::fs::write(dir.join("warm-manifest-v1.bin"), b"VICMAN01").unwrap();
        assert!(!holds_blobs(&dir), "a manifest alone");
        std::fs::create_dir_all(dir.join("ab")).unwrap();
        std::fs::write(
            dir.join("ab").join("cdef0123456789abcdef0123456789"),
            b"VICBLOB1",
        )
        .unwrap();
        assert!(holds_blobs(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): the marks are trusted ([`blobs_kept`]) by the blobs in this device's folder alone: a
    /// precompile interrupted before its store wrote this build's manifest keeps them; no folder at all says none.
    #[test]
    fn the_marks_follow_the_blobs_not_the_manifest() {
        let dir = std::env::temp_dir().join(format!("leonida-book-kept-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(blobs_kept_in(Some(&dir)), Some(false), "an empty folder");
        std::fs::create_dir_all(dir.join("ab")).unwrap();
        std::fs::write(
            dir.join("ab").join("cdef0123456789abcdef0123456789"),
            b"VICBLOB1",
        )
        .unwrap();
        assert_eq!(blobs_kept_in(Some(&dir)), Some(true), "blobs, no manifest");
        assert_eq!(blobs_kept_in(None), None, "no blobs folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): the store counts a pipeline kept only if it has a host pipeline and the manifest
    /// names a blob that is on disk.
    #[test]
    fn a_pipeline_is_kept_only_with_its_blob_on_disk() {
        let on = |name: &str| name == "there";
        assert!(kept(true, Some("there".to_owned()), on));
        assert!(!kept(true, Some("gone".to_owned()), on), "named, its blob not on disk");
        assert!(!kept(true, None, on), "not named in the manifest");
        assert!(!kept(false, Some("there".to_owned()), on), "no host pipeline");
    }

    fn keyed(index: u64, key: &str, makeable: bool, quad_able: Option<bool>) -> Keyed {
        Keyed {
            index,
            key: key.to_owned(),
            makeable,
            quad_able,
        }
    }

    /// The list's records keep their places as numbers; the quad mask variants of the keys
    /// `quad-pipelines.txt` names (the base's learned pipelines) follow them, in the records' order, only for
    /// records that can be made and have a graphics state, and only with `LEONIDA_PIPELINE_LEARN`.
    #[test]
    fn the_learned_pipelines_are_numbered_after_the_records() {
        let records = || {
            vec![
                keyed(0, "k0", true, Some(true)),
                keyed(1, "k1", false, Some(true)),
                keyed(2, "k2", true, None),
                keyed(3, "k3", true, Some(false)),
            ]
        };
        let quads = HashSet::from(["k0", "k1", "k2", "k3"].map(str::to_owned));
        let list = numbered(records(), &quads, true);
        let (q0, q3) = (
            super::super::make::quad_key("k0"),
            super::super::make::quad_key("k3"),
        );
        assert_eq!(
            list.keys(),
            ["k0", "k1", "k2", "k3", q0.as_str(), q3.as_str()]
        );
        assert_eq!(
            (list.item(0), list.item(1), list.item(3)),
            (Some((0, false)), Some((1, false)), Some((3, false)))
        );
        assert_eq!(
            (list.item(4), list.item(5), list.item(6)),
            (Some((0, true)), Some((3, true)), None)
        );
        // Without the switch, or without the key in the file: none learned.
        assert_eq!(
            numbered(records(), &quads, false).keys(),
            ["k0", "k1", "k2", "k3"]
        );
        assert_eq!(numbered(records(), &HashSet::new(), true).learned, []);
    }
}
