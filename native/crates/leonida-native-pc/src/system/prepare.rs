//! The textures of the game's files unpacked before anybody plays (docs/PC_SYSTEM.md, "Files"), into the store play has them from ([`super::store`]).
//!
//! They lie in files of their own beside the archives (`.ttpf`), each with a table of its blocks at the beginning, which play reads as well
//! ([`GameFile`]). The engine reads a packed block whole or not at all, so a block of the table is a read of play's: the same place, the same lengths, the
//! same key. Only those packed the console's own way are done here, as only those are kept by play: they take the longest by far for their size. No
//! archive is opened, and nothing of the game's is written.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_native_formats::bcpack::{self, Tables};
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use super::files::{File, GameFile};
use super::reads::{Packing, stream};
use super::store::{Key, New, STREAM, Store};

/// So many bytes go to the store at once.
const TOGETHER: usize = 8 << 20;

/// How far it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prepared {
    pub done: u64,
    pub of: u64,
    /// Bytes, unpacked: those done, and all there are.
    pub bytes: u64,
    pub of_bytes: u64,
    pub failed: u64,
}

/// One to be unpacked.
struct One {
    file: &'static File,
    at: u64,
    stored: u32,
    bytes: u32,
    format: u8,
    key: Key,
}

/// The files with textures under the game's folder, and each as the engine spells it. Sorted, so that every run goes the same way.
fn files_of(game: &Path) -> Vec<(PathBuf, String)> {
    fn under(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue };
            if kind.is_dir() {
                under(&path, found);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttpf")) {
                found.push(path);
            }
        }
    }
    let mut all = Vec::new();
    // (The game's own folder has a dot more in its name than the packs'.)
    for (folder, spelt) in [("data", r"g:\.\data"), ("pack", r"g:\pack")] {
        let (mut found, top) = (Vec::new(), game.join(folder));
        under(&top, &mut found);
        all.extend(found.into_iter().filter_map(|path| {
            let name = format!(r"{spelt}\{}", path.strip_prefix(&top).ok()?.to_str()?.replace('/', r"\").to_lowercase());
            Some((path, name))
        }));
    }
    all.sort();
    all
}

/// The blocks of a file that are kept unpacked, where they lie one behind the other: those that take long to unpack, or `all`.
fn ones(file: &GameFile, all: bool) -> impl Iterator<Item = One> {
    file.packed().filter_map(move |(file, at, stored, bytes, packing)| {
        let format = match packing {
            Packing::Blocks(format) => format,
            Packing::Stream if all => STREAM,
            _ => return None,
        };
        (stored > 0 && bytes > 0).then(|| One { file, at, stored, bytes, format, key: Key::new(file, at, stored, bytes, format) })
    })
}

/// Unpacks what `store` in the folder `kept` does not have yet, until it has `most` bytes or `stop` says so. `only`: of the files with this in their
/// names. `every`: those that zlib packed, too, which are many times as much. `says` hears how far it is about twice a second. What is there stays, so whoever ends it goes on there the next time.
pub fn prepare_textures(game: &Path, kept: &Path, most: u64, only: Option<&str>, every: bool, stop: &AtomicBool, says: &(dyn Fn(Prepared) + Sync)) -> Result<Prepared, String> {
    let store = Store::open(kept, most).map_err(|why| format!("{} cannot be used: {why}", kept.display()))?;
    let tables = Tables::builtin().map_err(|why| format!("no packed texture can be read: {why:?}"))?;
    let only = only.map(str::to_lowercase);
    let mut all = Vec::new();
    for (path, name) in files_of(game).into_iter().filter(|(_, name)| only.as_ref().is_none_or(|only| name.contains(only))) {
        let file = open(&path, &name).map_err(|why| format!("{}: {why}", path.display()))?;
        all.extend(ones(&file, every));
    }
    if all.is_empty() {
        return Err(format!("no textures are found under {}", game.display()));
    }
    let of_bytes = all.iter().map(|one| u64::from(one.bytes)).sum();
    let (next, done, bytes, failed, full) = (AtomicUsize::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicBool::new(false));
    let wrong: Mutex<Option<String>> = Mutex::new(None);
    let far = || Prepared { done: done.load(Relaxed), of: all.len() as u64, bytes: bytes.load(Relaxed), of_bytes, failed: failed.load(Relaxed) };
    let ended = || stop.load(Relaxed) || full.load(Relaxed);
    let work = || {
        // SAFETY: this thread's own. (The PC is somebody's meanwhile.)
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        let (mut packed, mut new, mut together, mut unpacker) = (Vec::new(), Vec::new(), 0, None);
        let put = |new: &mut Vec<New>, together: &mut usize| {
            match store.put(new) {
                Ok(true) => {}
                Ok(false) => full.store(true, Relaxed),
                Err(why) => {
                    full.store(true, Relaxed);
                    wrong.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(why.to_string());
                }
            }
            new.clear();
            *together = 0;
        };
        while !ended() {
            let Some(one) = all.get(next.fetch_add(1, Relaxed)) else { break };
            if !store.has(&one.key) {
                let mut out = vec![0; one.bytes as usize];
                packed.resize(one.stored as usize, 0);
                let read = one.file.read(one.at, &mut packed).is_ok();
                let there = match one.format {
                    _ if !read => None,
                    STREAM => stream(&mut unpacker, &packed, &mut out).ok(),
                    format => bcpack::decode(format, &packed, &mut out, &tables).ok().map(|()| out.len()),
                };
                if let Some(there) = there {
                    out.truncate(there);
                    together += out.len();
                    new.push(New { key: one.key, name: one.file.name.clone(), bytes: out });
                } else {
                    // (Play reads it as ever, and says why if that is no better.)
                    failed.fetch_add(1, Relaxed);
                }
                if together >= TOGETHER {
                    put(&mut new, &mut together);
                }
            }
            done.fetch_add(1, Relaxed);
            bytes.fetch_add(u64::from(one.bytes), Relaxed);
        }
        if !new.is_empty() && !full.load(Relaxed) {
            put(&mut new, &mut together);
        }
    };
    let threads = std::thread::available_parallelism().map_or(2, usize::from).saturating_sub(2).max(1);
    std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let mut said = Instant::now();
        while !all.iter().all(|one| one.is_finished()) {
            std::thread::sleep(Duration::from_millis(50));
            if said.elapsed() >= Duration::from_millis(500) {
                said = Instant::now();
                says(far());
            }
        }
    });
    says(far());
    match wrong.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(why) => Err(why),
        None => Ok(far()),
    }
}

fn open(path: &Path, name: &str) -> std::io::Result<GameFile> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    GameFile::new(File::open(&path, name)?)
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
