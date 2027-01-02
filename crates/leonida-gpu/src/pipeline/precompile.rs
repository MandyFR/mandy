//! Leonida (this base): what the first start and the precompile before the title (`apps/leonida/src/first_start.rs`,
//! `warm.rs`) ask of this base beside Mandy's book (`super::known`). None of it is Mandy's: it serves the first
//! start's additions kept on this base (its processes capped by the PC's memory, its marks trusted only while this
//! device's blobs are on disk, its note per build and driver).

use std::path::{Path, PathBuf};

/// This device's blobs folder (after the device): the pipelines' folder and the card and driver Mandy's blobs file
/// them under (`super::blobs::BlobScope::folder`); `None` without a pipelines folder or when the card or its driver's
/// version is not known (the blobs are then kept in the process only).
fn blobs_dir() -> Option<PathBuf> {
    let host = crate::host::host()?;
    Some(super::library::folder()?.join(host.pipeline_identity()?.folder()))
}

/// Leonida: the card and driver this device's blobs are filed under (after the device), as the name of their folder
/// (`super::blobs::BlobScope::folder`: the card's ids and description, the driver's version); `None` when the card or
/// its driver's version is not known. The precompile's driver-blobs step is done once per executable and this.
pub fn driver_scope() -> Option<String> {
    Some(crate::host::host()?.pipeline_identity()?.folder())
}

/// Whether this device keeps pipeline blobs in a folder (after the device): without one nothing the precompile makes
/// is kept for a later start.
pub fn blobs_folder() -> bool {
    blobs_dir().is_some()
}

/// Whether this device's blobs folder holds blobs (after the device); `None` with no blobs folder at all
/// ([`blobs_folder`]). The precompile's marks are trusted only then: a precompile interrupted before its store keeps
/// them, the folder deleted does not.
pub fn blobs_kept() -> Option<bool> {
    blobs_dir().map(|dir| holds_blobs(&dir))
}

/// Leonida: what one of this device's blobs takes on the disk (after the device), by those of one folder of them; `None`
/// with fewer than a hundred there.
pub fn blob_bytes() -> Option<u64> {
    mean_bytes(&blobs_dir()?)
}

fn mean_bytes(dir: &Path) -> Option<u64> {
    /// The disk gives whole clusters.
    const CLUSTER: u64 = 4096;
    let folder = std::fs::read_dir(dir).ok()?.flatten().find(|e| e.path().is_dir())?;
    let sizes = std::fs::read_dir(folder.path()).ok()?.flatten().filter_map(|e| Some(e.metadata().ok()?.len()));
    let (files, bytes) = sizes.fold((0, 0), |(files, bytes), len| (files + 1, bytes + len.next_multiple_of(CLUSTER)));
    (files >= 100).then(|| bytes / files)
}

/// Leonida: how many translations this translator has in the cache (after the device).
pub fn translations_kept() -> usize {
    crate::shader_cache::kept()
}

/// Before the precompile of a new version, begun at `since` (seconds since 1970): this process and its processes date
/// the blobs they look at, for [`remove_unnamed_blobs`]. Nothing with `LEONIDA_CACHE_CLEANUP=0`.
pub fn date_blobs_looked_at(since: u64) -> bool {
    let on = crate::cache_generations::cleanup_on();
    if on {
        // SAFETY: called before the precompile starts its threads and processes.
        unsafe { std::env::set_var(super::blobs::SINCE, since.to_string()) };
    }
    on
}

/// After that precompile went over every pipeline and ended well: this device's blobs that no precompile looked at since
/// `since` are removed. With the time this version's began, those of every earlier version; with the time the version
/// before's began, those neither of the two names. Their count and bytes.
pub fn remove_unnamed_blobs(since: u64) -> (usize, u64) {
    // SAFETY: the precompile is over.
    unsafe { std::env::remove_var(super::blobs::SINCE) };
    blobs_dir().map_or((0, 0), |dir| super::blobs::remove_unnamed(&dir, since))
}

/// What is to run right before an older version's translations are removed, with whether the version just before this one
/// keeps its own; `false` keeps them all. Before the device ([`crate::cache_generations::before_removal`]).
pub fn before_translations_go(run: fn(bool) -> bool) {
    crate::cache_generations::before_removal(run);
}

/// Removes the older versions' translations now, and waits for it: what a drive short of room lacks may be theirs.
pub fn older_translations_go() {
    crate::shader_cache::tidied();
}

/// Whether the version before stays on the drive of `dir` beside this one, for the player who goes back to it.
pub fn keeps_the_version_before(dir: &Path) -> bool {
    crate::cache_generations::keeps_the_one_before(dir)
}

/// When this program's source was made, seconds since 1970 (0 if not known): which of two versions is the newer.
pub fn source_time() -> u64 {
    crate::cache_generations::made_at()
}

/// Whether `dir` holds a blob: Mandy's blobs are kept in folders of the name's first two hex digits
/// (`super::blobs`); `names.txt` beside them is no blob.
fn holds_blobs(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.path().is_dir())))
}

/// Leonida: about how many of this device's blobs are on the drive (after the device); `None` with no blobs folder at all.
pub fn blobs_about() -> Option<usize> {
    blobs_dir().map(|dir| about(&dir))
}

/// By every sixteenth of the 256 folders they are kept in: a blob's name is a hash, so each folder holds as many.
fn about(dir: &Path) -> usize {
    const EACH: usize = 16;
    let files = |folder: usize| std::fs::read_dir(dir.join(format!("{folder:02x}"))).map_or(0, |files| files.flatten().count());
    (0..256).step_by(EACH).map(files).sum::<usize>() * EACH
}

/// The source files that name a pipeline's blob besides the translation (`library::name`'s parts): the root signature
/// and the state's description (`host.rs`), the static samplers' places (`samplers.rs`), the name itself
/// (`library.rs`).
const NAMING_SOURCES: [&[u8]; 3] = [include_bytes!("host.rs"), include_bytes!("samplers.rs"), include_bytes!("library.rs")];

/// Leonida (this base, not Mandy's; review A M2): a hash of the source that names the blobs besides the translation
/// ([`NAMING_SOURCES`]), 12 hex digits. The first start's note follows it with the book's fingerprint: a build that
/// names the blobs otherwise, its translation unchanged, makes the first start go over the list again before the
/// title (Mandy's marks followed the translation and the driver alone).
///
/// Another where the static samplers have their places under Wine (NVIDIA), where the mesh pipelines are drawn without
/// conservative rasterization (`super::plain_raster`), where the shaders' anisotropic samplers filter at 16 to 1
/// (`crate::sampler::aniso_16_in_shaders`), and where the title's 16-bit depth is made in 32 bits (`crate::depth16`, an
/// Arc of the B series): the names hold these there. To be asked with the device made.
pub fn naming() -> String {
    let aniso_16 = crate::sampler::aniso_16_in_shaders().then(super::samplers::mark);
    naming_with(sources(), super::samplers::claimed(), super::plain_raster::on(), aniso_16, crate::depth16::wide())
}

fn naming_with(sources: &str, places_under_wine: bool, plain_raster: bool, aniso_16: Option<Vec<u8>>, wide_depth: bool) -> String {
    let places: Option<&[u8]> = places_under_wine.then_some(b"static samplers' places under Wine");
    let raster: Option<&[u8]> = plain_raster.then_some(b"mesh pipelines without conservative rasterization");
    let aniso = aniso_16.map(|mark| [b"static samplers at 16 to 1 but in compute", &mark[..]].concat());
    // (The list's entries were named with the 16-bit format until 2.2.6: they are gone over once more there.)
    let depth: Option<&[u8]> = wide_depth.then_some(b"16-bit depth in 32 bits, the shipped list's too");
    if places.is_none() && raster.is_none() && aniso.is_none() && depth.is_none() {
        return sources.to_owned();
    }
    naming_of([Some(sources.as_bytes()), places, raster, aniso.as_deref(), depth].into_iter().flatten())
}

/// The hash of [`NAMING_SOURCES`], or the one it is taken for ([`AS_BEFORE`]).
fn sources() -> &'static str {
    static SOURCES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SOURCES.get_or_init(|| as_before(naming_of(NAMING_SOURCES.iter().copied())))
}

/// The hash of [`NAMING_SOURCES`] with the static samplers' places under Wine and the shaders' anisotropic ones at 16 to
/// 1, and the one of 2.2.1 it is taken for: but for what [`naming`] says of these two, both name every blob alike, and
/// nobody's list is to be gone over again. A later change of one of the files gives a hash that is not here, and
/// `the_naming_files_hash_is_settled` fails until somebody says whether the names changed with it.
const AS_BEFORE: (&str, &str) = ("61b952409a16", "1a95a0b46c99");

fn as_before(hash: String) -> String {
    if hash == AS_BEFORE.0 { AS_BEFORE.1.to_owned() } else { hash }
}

/// The hash [`naming`] gives the sources `parts`, line ends aside (a checkout with CRLF names the blobs as one with
/// LF).
fn naming_of<'a>(parts: impl Iterator<Item = &'a [u8]>) -> String {
    let mut h = blake3::Hasher::new();
    for part in parts {
        let text: Vec<u8> = part.iter().copied().filter(|&b| b != b'\r').collect();
        h.update(&(text.len() as u64).to_le_bytes());
        h.update(&text);
    }
    h.finalize().to_hex()[..12].to_owned()
}

/// Leonida (this base, not Mandy's): the replacement shaders this process opened (`crate::shader_replace::identity`:
/// whether they are off, every file's name in the folder and bytes, its variant folders' too; not where the folder
/// is), 12 hex digits. The first start's note follows it after [`naming`]: a package update that changes only them
/// names the replaced programs' blobs otherwise and makes the first start go over the list again before the title.
/// Asked after the replacements are opened (`super::known::use_translations`).
///
/// And the translation's forms that take some programs only (`leonida_shader::emit::amd::forms_by_program`), a Radeon's
/// or an Intel card's: a version that has another of them changes no program's key but those, and the first start looks at the list
/// again for these.
pub fn replacements() -> String {
    id_of(&crate::shader_replace::identity(), &leonida_shader::emit::amd::forms_by_program())
}

/// [`replacements`] of the replacements `in_use` and the forms `by_program`, of which those that are on count: with none,
/// the replacements' own id.
fn id_of(in_use: &[u8; 32], by_program: &[(&str, bool)]) -> String {
    let mut id = blake3::Hasher::new();
    id.update(in_use);
    for (name, _) in by_program.iter().filter(|form| form.1) {
        id.update(name.as_bytes());
    }
    id.finalize().to_hex()[..12].to_owned()
}

/// The most compiles this PC's memory lets run at once, as the game caps its own workers: the precompile caps its
/// processes by it.
pub fn compile_memory_cap() -> usize {
    super::make::compile_memory_cap()
}

/// The memory's say over a precompile's processes, or the store's threads (`super::admission`): how many begin other
/// pipelines while the PC is short of it. With `LEONIDA_PIPELINE_RECOVERY=0` all do, as before.
pub struct Memory {
    gate: Option<std::sync::Mutex<super::admission::Gate>>,
    /// The workers there, in the order they came ([`Memory::worker`]): the first of them is never held.
    there: std::sync::Mutex<Vec<u64>>,
    /// What the PC has free: bytes of commit, of RAM, and the age of the answer (`super::headroom`).
    free: fn() -> Option<(u64, u64, u64)>,
}

/// One of a [`Memory`]'s workers, until it is dropped: the others then move up, so that one is always first.
pub struct Worker<'a> {
    memory: &'a Memory,
    number: u64,
}

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        self.memory.there.lock().unwrap_or_else(|e| e.into_inner()).retain(|&n| n != self.number);
    }
}

impl Memory {
    /// For `workers` at once; `asked`: that number was asked for (only a real shortage holds some back then).
    /// Returns how many may begin now too.
    pub fn new(workers: usize, asked: bool) -> (Memory, usize) {
        use super::admission::{Fit, Gate, on};
        let (gate, first) = if on() {
            let mut gate = Gate::new();
            let first = gate.opened((!asked).then(Fit::now), workers);
            (Some(std::sync::Mutex::new(gate)), first)
        } else {
            (None, workers)
        };
        let free = || super::headroom::sample(super::headroom::MAX_AGE);
        (Memory { gate, there: std::sync::Mutex::default(), free }, first)
    }

    /// The same, but this says what the PC has free (for a test of a whole precompile).
    pub fn by(self, free: fn() -> Option<(u64, u64, u64)>) -> Memory {
        Memory { free, ..self }
    }

    /// A worker comes.
    pub fn worker(&self) -> Worker<'_> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.there.lock().unwrap_or_else(|e| e.into_inner()).push(number);
        Worker { memory: self, number }
    }
}

impl Worker<'_> {
    /// How many of the workers there came before it.
    fn place(&self) -> usize {
        let there = self.memory.there.lock().unwrap_or_else(|e| e.into_inner());
        there.iter().position(|&n| n == self.number).unwrap_or(0)
    }

    /// Returns once this worker may begin more: at once where there is memory for it, or where nothing is left to do
    /// (`left`). `said` is told each change of how many may.
    pub fn wait(&self, left: impl Fn() -> bool, said: impl Fn(&str)) {
        let Some(gate) = &self.memory.gate else { return };
        while left() {
            let (holds, change) = gate.lock().unwrap_or_else(|e| e.into_inner()).holds(
                self.place(),
                self.memory.free,
                std::time::Instant::now(),
            );
            if let Some(c) = change {
                let gb = |mb: Option<u64>| mb.map_or("?".to_owned(), |mb| format!("{:.1}", mb as f64 / 1024.0));
                said(&format!(
                    "{} of {} make pipelines now: {} ({} GB of RAM and {} GB of commit free; LEONIDA_PIPELINE_RECOVERY)",
                    c.workers,
                    c.of,
                    c.cause.name(),
                    gb(c.phys_mb),
                    gb(c.commit_mb)
                ));
            }
            if !holds {
                return;
            }
            std::thread::sleep(super::admission::LOOK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The id says something of the forms by program only where one is on, which is on a Radeon alone: every other card's
    /// is that of the replacements, as before there were such forms.
    #[test]
    fn the_forms_by_program_are_in_the_id_only_where_one_is_on() {
        let in_use = [7; 32];
        let plain = blake3::hash(&in_use).to_hex()[..12].to_owned();
        assert_eq!(id_of(&in_use, &[]), plain);
        assert_eq!(id_of(&in_use, &[("A", false), ("B", false)]), plain);
        let ids = [(true, false), (false, true), (true, true)].map(|(a, b)| id_of(&in_use, &[("A", a), ("B", b)]));
        assert!(ids.iter().all(|id| *id != plain) && ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2], "{ids:?}");
    }

    /// The first worker goes on whatever the memory; one held back stops waiting once nothing is left to do.
    #[test]
    fn the_first_of_a_precompile_never_waits_and_the_others_never_past_the_end() {
        let (memory, first) = Memory::new(4, true);
        assert_eq!(first, 4, "a number asked for is kept");
        let [one, two, three] = [memory.worker(), memory.worker(), memory.worker()];
        assert_eq!([one.place(), two.place(), three.place()], [0, 1, 2]);
        one.wait(|| true, |said| panic!("{said}"));
        for worker in [&one, &two, &three] {
            worker.wait(|| false, |said| panic!("{said}"));
        }
        let looks = std::cell::Cell::new(0);
        three.wait(|| looks.replace(looks.get() + 1) < 3, |_| ());
        assert!((1..=4).contains(&looks.get()));
        // The first goes (its processes did not start): the next is first, and never waits either.
        drop(one);
        assert_eq!([two.place(), three.place(), memory.worker().place()], [0, 1, 2]);
        two.wait(|| true, |said| panic!("{said}"));
        let (_, first) = Memory::new(4, false);
        assert!((2..=4).contains(&first));
    }

    /// A blobs folder holds blobs once one is written in its folder of two hex digits; the list of names alone, or
    /// an empty or missing folder, is none.
    #[test]
    fn a_blobs_folder_holds_blobs_once_one_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = dir.path().join("blobs-10de-2204-0020001000163b52-0123456789ab");
        assert!(!holds_blobs(&blobs), "no folder");
        std::fs::create_dir_all(&blobs).unwrap();
        assert!(!holds_blobs(&blobs), "an empty folder");
        std::fs::write(blobs.join("names.txt"), b"0f1e 00 1\n").unwrap();
        assert!(!holds_blobs(&blobs), "the list of names alone");
        std::fs::create_dir_all(blobs.join("0f")).unwrap();
        std::fs::write(blobs.join("0f").join("0f1e2d3c4b5a69788796a5b4c3d2e1f0.pso"), b"LEONPSO1").unwrap();
        assert!(holds_blobs(&blobs));
    }

    #[test]
    fn a_blobs_size_is_that_of_those_there() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(mean_bytes(dir.path()), None);
        let fan = dir.path().join("0f");
        std::fs::create_dir_all(&fan).unwrap();
        (0..99).for_each(|n| std::fs::write(fan.join(format!("{n}.pso")), [0; 5000]).unwrap());
        assert_eq!(mean_bytes(dir.path()), None, "too few to say");
        std::fs::write(fan.join("99.pso"), [0; 5000]).unwrap();
        assert_eq!(mean_bytes(dir.path()), Some(8192));
    }

    /// Two in each of the 256 folders, by sixteen of them; what lies beside the folders does not count.
    #[test]
    fn the_blobs_are_counted_by_a_few_of_their_folders() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(about(dir.path()), 0);
        for n in 0..512 {
            let folder = dir.path().join(format!("{:02x}", n % 256));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{n}.pso")), "").unwrap();
        }
        std::fs::write(dir.path().join("names.txt"), "").unwrap();
        assert_eq!(about(dir.path()), 512);
    }

    /// The naming hash is the hash of the source files that name the blobs besides the translation, as they are on
    /// disk: one byte more in one of them gives another, and so another first start's id; line ends do not count.
    #[test]
    fn the_naming_hash_follows_the_files_that_name_the_blobs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("pipeline");
        let files: Vec<Vec<u8>> =
            ["host.rs", "samplers.rs", "library.rs"].iter().map(|f| std::fs::read(dir.join(f)).unwrap()).collect();
        let now = naming_of(files.iter().map(Vec::as_slice));
        assert_eq!(sources(), as_before(now.clone()));
        assert_eq!(sources().len(), 12);
        let mut changed = files.clone();
        changed[0].push(b' ');
        assert_ne!(now, naming_of(changed.iter().map(Vec::as_slice)), "a file changed");
        let crlf: Vec<Vec<u8>> = files
            .iter()
            .map(|f| f.iter().filter(|&&b| b != b'\r').flat_map(|&b| if b == b'\n' { vec![b'\r', b'\n'] } else { vec![b] }).collect())
            .collect();
        assert_eq!(now, naming_of(crlf.iter().map(Vec::as_slice)), "CRLF line ends");
    }

    /// Somebody has said what the naming files' hash means for the players: the last version's own, or taken for it
    /// ([`AS_BEFORE`]). One of the files changed and nobody looked, and every first start goes over its whole list,
    /// be it for a comment.
    #[test]
    fn the_naming_files_hash_is_settled() {
        let now = naming_of(NAMING_SOURCES.iter().copied());
        let (taken, published) = AS_BEFORE;
        assert!(
            now == taken || now == published,
            "host.rs, samplers.rs or library.rs changed: their hash is {now}, and AS_BEFORE takes {taken} for the last \
             version's, {published}. If they still name every blob alike: AS_BEFORE = (\"{now}\", \"{published}\"). If \
             not: (\"{now}\", \"{now}\"), and every first start goes over its list again."
        );
    }

    /// With none of what [`naming`] adds, what 2.2.1 made stays made. Each of the three is another naming, whose list is
    /// gone over again once (the samplers at 16 to 1 by default); sources changed since have a hash of their own.
    #[test]
    fn each_thing_the_names_hold_is_another_naming_than_2_2_1s() {
        let now = as_before(AS_BEFORE.0.to_owned());
        assert_eq!(naming_with(&now, false, false, None, false), "1a95a0b46c99");
        let places = naming_with(&now, true, false, None, false);
        assert_ne!(places, "1a95a0b46c99");
        assert_eq!((places.len(), &places), (12, &naming_with(&now, true, false, None, false)));
        let later = as_before("0123456789ab".to_owned());
        assert_eq!(naming_with(&later, false, false, None, false), "0123456789ab");
        assert_ne!(naming_with(&later, true, false, None, false), places);
        // The mesh pipelines of an RX 7000 have names of their own too.
        let raster = naming_with(&now, false, true, None, false);
        assert!(raster.len() == 12 && raster != places && raster != "1a95a0b46c99" && raster != naming_with(&now, true, true, None, false));
        // So have those that read through the shaders' anisotropic samplers at 16 to 1.
        let aniso = [(false, false), (true, false), (false, true), (true, true)].map(|(places, raster)| naming_with(&now, places, raster, Some(b"a mark".to_vec()), false));
        for (i, name) in aniso.iter().enumerate() {
            assert!(name.len() == 12 && ![&*now, &places, &raster].contains(&&**name) && !aniso[..i].contains(name), "{i}: {name}");
        }
        // And those of an Arc of the B series, whose shadows' depth has 32 bits.
        let depth = naming_with(&now, false, false, None, true);
        assert!(depth.len() == 12 && ![&*now, "1a95a0b46c99", &places, &raster].contains(&&*depth) && !aniso.contains(&depth), "{depth}");
        assert_ne!(depth, naming_with(&now, false, false, Some(b"a mark".to_vec()), true));
        // With other samplers or one program more it is another again (`super::samplers::mark`).
        assert_ne!(aniso[0], naming_with(&now, false, false, Some(b"another".to_vec()), false));
    }
}
