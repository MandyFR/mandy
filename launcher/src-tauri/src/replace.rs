//! Replaces the files of an install all together: whatever stops it, the folder holds all the new files or all the old
//! ones, and the player's own are not touched.
//!
//! 1. A note ([`NOTE`]) lists the files. Each new one is written beside its place (`<name>.new`) and is on the disk: a full
//!    disk or a protected folder stops here, with nothing changed.
//! 2. Each old file gets a second name (`<name>.old`) and the new one takes its place, in one step: the name is there at
//!    every moment. Not everywhere: on a disk without second names (exFAT), for a read-only file and for one refused for
//!    longer than a second ([`ONE_STEP_TRIES`]), the old one is moved away first, and the name is missing between the two
//!    steps. A cut right there leaves the launcher as its `.old`, for the player to give it its name back. A file that
//!    stays held open by another program puts back those before it.
//! 3. The note goes: the new files are in. The `.old` go after it, one still in use at the next start.
//!
//! A power cut or a process ended in between leaves the note: [`recover`], at the launcher's next start, ends the work when
//! every file had its new one, and puts the old ones back otherwise. The note has what each file held before and was to
//! hold: a launcher that knows no note (2.1.4) may have updated the folder since, and its work is not undone.

use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const NOTE: &str = "mandy-update.json";

/// An antivirus opens a file just written, for a moment.
const TRIES: u32 = 15;
const PAUSE: Duration = Duration::from_millis(200);
/// How many of these a refusal is given before the launcher's name goes missing for a moment.
const ONE_STEP_TRIES: u32 = 5;

#[derive(Debug, Deserialize, Serialize)]
struct Entry {
    /// Relative to the folder.
    file: PathBuf,
    /// The SHA-256 of the one before, if there was one.
    old: Option<String>,
    /// The SHA-256 of the new one.
    new: String,
}

/// What a file of the note holds now.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
    New,
    Old,
    Nothing,
    /// Neither: another program wrote it since.
    Other,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct Swap<'a> {
    root: &'a Path,
    entries: Vec<Entry>,
}

pub fn aside(file: &Path) -> PathBuf {
    with_suffix(file, ".old")
}

pub fn staged(file: &Path) -> PathBuf {
    with_suffix(file, ".new")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// What stops a write, for the player: the interface words it (`releaseError.ts`); none for anything else.
pub fn code(error: &io::Error) -> &'static str {
    match error.raw_os_error() {
        // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL; ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
        Some(39 | 112) if cfg!(windows) => "[disk-full] ",
        Some(32 | 33) if cfg!(windows) => "[in-use] ",
        _ if error.kind() == io::ErrorKind::StorageFull => "[disk-full] ",
        _ if error.kind() == io::ErrorKind::PermissionDenied => "[no-access] ",
        _ => "",
    }
}

/// `error`, met at `file`, whose name the interface shows.
pub fn said(error: &io::Error, file: &Path) -> anyhow::Error {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    anyhow!("{}{name}: {error} ({})", code(error), file.display())
}

/// Puts `files` (their names relative to `root`) in place, in their order: the launcher's own last. `told` is called with
/// each one once it is written, before any is replaced.
pub fn replace_all(root: &Path, files: &[(PathBuf, Vec<u8>)], mut told: impl FnMut(&Path, u64)) -> Result<()> {
    recover(root);
    let note = root.join(NOTE);
    // Its files are still held: what this one would write over is needed to undo it.
    ensure!(!note.exists(), "[in-use] {NOTE}: an update cut short could not be undone yet ({})", note.display());
    let swap = Swap::begin(root, files)?;
    let done = swap.stage(files, &mut told).and_then(|()| {
        (0..swap.entries.len()).try_for_each(|n| swap.place(n).map_err(|error| said(&error, &swap.at(n))))
    });
    match done {
        Ok(()) => swap.finish(),
        Err(_) => swap.undo(),
    }
    done
}

/// What a replacement cut short left in `root`: see the module.
pub fn recover(root: &Path) {
    let Ok(bytes) = fs::read(root.join(NOTE)) else { return };
    // A note cut short was written before anything else.
    let entries: Vec<Entry> = serde_json::from_slice(&bytes).unwrap_or_default();
    let plain = |file: &Path| file.components().all(|part| matches!(part, Component::Normal(_)));
    let swap = Swap { root, entries: entries.into_iter().filter(|entry| plain(&entry.file)).collect() };
    let holds: Vec<Holds> = (0..swap.entries.len()).map(|n| swap.holds(n)).collect();
    if holds.contains(&Holds::Other) || holds.iter().all(|holds| *holds == Holds::New) {
        swap.finish();
    } else {
        swap.undo();
    }
}

impl<'a> Swap<'a> {
    fn begin(root: &'a Path, files: &[(PathBuf, Vec<u8>)]) -> Result<Self> {
        fs::create_dir_all(root).map_err(|error| said(&error, root))?;
        let entries = files.iter().map(|(file, bytes)| {
            let at = root.join(file);
            let old = at.exists().then(|| patiently(|| fs::read(&at)).map(|bytes| digest(&bytes))).transpose();
            Ok(Entry { file: file.clone(), old: old.map_err(|error| said(&error, &at))?, new: digest(bytes) })
        });
        let swap = Self { root, entries: entries.collect::<Result<_>>()? };
        for n in 0..swap.entries.len() {
            // Of a time before the note: it must not be taken for this one's.
            for left in [aside(&swap.at(n)), staged(&swap.at(n))] {
                if left.is_file() {
                    fs::remove_file(&left).or_else(|_| move_away(&left)).map_err(|error| said(&error, &left))?;
                }
            }
        }
        let note = root.join(NOTE);
        write(&note, &serde_json::to_vec(&swap.entries)?).map_err(|error| {
            let _ = fs::remove_file(&note);
            said(&error, &note)
        })?;
        Ok(swap)
    }

    fn at(&self, n: usize) -> PathBuf {
        self.root.join(&self.entries[n].file)
    }

    fn stage(&self, files: &[(PathBuf, Vec<u8>)], told: &mut impl FnMut(&Path, u64)) -> Result<()> {
        for (n, (file, bytes)) in files.iter().enumerate() {
            let new = staged(&self.at(n));
            let written = fs::create_dir_all(new.parent().context("A file has no folder")?).and_then(|()| write(&new, bytes));
            written.map_err(|error| said(&error, &self.at(n)))?;
            let back = fs::read(&new).map(|back| digest(&back)).unwrap_or_default();
            ensure!(back == self.entries[n].new, "{} was not written whole", file.display());
            told(file, bytes.len() as u64);
        }
        Ok(())
    }

    fn place(&self, n: usize) -> io::Result<()> {
        let at = self.at(n);
        let (new, old) = (staged(&at), aside(&at));
        if self.entries[n].old.is_none() {
            return rename(&new, &at);
        }
        let refused = Cell::new(0);
        patiently(|| {
            // Windows replaces a program that runs (the launcher itself) only where its file has another name too.
            // `ReplaceFileW` takes two steps: between them the name is missing.
            if fs::hard_link(&at, &old).is_ok() {
                let Err(error) = fs::rename(&new, &at) else { return Ok(()) };
                fs::remove_file(&old)?;
                // One of the two is being read, by an antivirus for instance: once more. A refusal alone (5) is that too, or a
                // file that stays held or is read-only: it is not waited for to the end, nor at all when it is read-only.
                let again = match error.raw_os_error() {
                    Some(32) => true,
                    Some(5) => refused.replace(refused.get() + 1) < ONE_STEP_TRIES && !read_only(&at),
                    _ => false,
                };
                if again {
                    return Err(error);
                }
            }
            // A disk without second names (exFAT), a read-only file, or one held open, which this tells.
            fs::rename(&at, &old)?;
            fs::rename(&new, &at).inspect_err(|_| {
                let _ = rename(&old, &at);
            })
        })
    }

    fn holds(&self, n: usize) -> Holds {
        let Ok(bytes) = fs::read(self.at(n)) else { return Holds::Nothing };
        let now = digest(&bytes);
        let entry = &self.entries[n];
        if now == entry.new {
            Holds::New
        } else if Some(&now) == entry.old.as_ref() {
            Holds::Old
        } else {
            Holds::Other
        }
    }

    /// The files are as they are to be: only what was put beside them goes.
    fn finish(&self) {
        let _ = fs::remove_file(self.root.join(NOTE));
        for n in 0..self.entries.len() {
            let at = self.at(n);
            // (None of these is ever missing here, but for another program's doing.)
            if !at.exists() {
                let _ = fs::rename(aside(&at), &at);
            }
            let _ = fs::remove_file(aside(&at));
            let _ = fs::remove_file(staged(&at));
        }
    }

    /// Puts the old files back. The note stays when one could not be: the next start tries again.
    fn undo(&self) {
        let mut undone = true;
        for (n, entry) in self.entries.iter().enumerate().rev() {
            let at = self.at(n);
            let (new, old) = (staged(&at), aside(&at));
            let placed = !new.exists();
            undone &= if entry.old.is_some() {
                // Linux leaves both names when they are the same file, cut between the two steps of `place`.
                !old.is_file() || rename(&old, &at).map(|()| fs::remove_file(&old)).is_ok()
            } else {
                !placed || !at.is_file() || fs::remove_file(&at).is_ok()
            };
            let _ = fs::remove_file(&new);
            // The folders made for them, while empty.
            let mut dir = at.parent();
            while let Some(made) = dir.filter(|dir| entry.old.is_none() && *dir != self.root) {
                if fs::remove_dir(made).is_err() {
                    break;
                }
                dir = made.parent();
            }
        }
        if undone {
            let _ = fs::remove_file(self.root.join(NOTE));
            // The folder itself, when it was made for them.
            let _ = fs::remove_dir(self.root);
        }
    }
}

/// A file that cannot be deleted because it runs, out of the way under a name of its own.
fn move_away(file: &Path) -> io::Result<()> {
    (0..100).map(|n| with_suffix(file, &n.to_string())).find(|to| !to.exists()).map_or_else(
        || Err(io::ErrorKind::AlreadyExists.into()),
        |to| fs::rename(file, to),
    )
}

/// Whole and on the disk, or an error.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn read_only(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|meta| meta.permissions().readonly())
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// `step`, again for a moment while another program holds the file.
fn patiently<T>(step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match step() {
            Err(error) if tries < TRIES && matches!(error.raw_os_error(), Some(5 | 32 | 33)) => tries += 1,
            done => return done,
        }
        std::thread::sleep(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: [&str; 4] = ["leonida.exe", "licenses/notices.txt", "shader-replace/heap/a.dxil", "mandy-launcher.exe"];

    /// A folder with the old files (the third is new in the update) and the player's own.
    fn install() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in ["leonida.exe", "licenses/notices.txt", "mandy-launcher.exe", "controls.ini", "shader-replace/mine.txt"] {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("old {name}")).unwrap();
        }
        dir
    }

    fn update() -> Vec<(PathBuf, Vec<u8>)> {
        FILES.iter().map(|name| (PathBuf::from(name), format!("new {name}").into_bytes())).collect()
    }

    /// Everything in `dir`, by name.
    fn all(dir: &Path) -> std::collections::BTreeMap<String, String> {
        fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, String>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    out.insert(name, fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn updated() -> std::collections::BTreeMap<String, String> {
        let dir = install();
        replace_all(dir.path(), &update(), |_, _| {}).unwrap();
        all(dir.path())
    }

    #[test]
    fn the_new_files_are_all_in_and_nothing_else_is_left() {
        let after = updated();
        for name in FILES {
            assert_eq!(after[name], format!("new {name}"));
        }
        assert_eq!(after["controls.ini"], "old controls.ini");
        assert_eq!(after.len(), 6, "{after:?}");
    }

    /// Cut at any moment, between any two of its steps, the next start finds one version, whole.
    #[test]
    fn a_cut_anywhere_leaves_one_version_whole() {
        let files = update();
        // The steps: the note, each file written, then for each one the old file's other name and the replacement; or two
        // renames, where a file cannot have two names.
        let cuts = 0..=1 + files.len() + 2 * files.len();
        for (steps, two_names) in cuts.flat_map(|steps| [(steps, true), (steps, false)]) {
            let dir = install();
            let before = all(dir.path());
            let swap = Swap::begin(dir.path(), &files).unwrap();
            let mut done = 0;
            let mut go = || {
                done += 1;
                done <= steps
            };
            if go() {
                for (n, (_, bytes)) in files.iter().enumerate() {
                    if go() {
                        let new = staged(&swap.at(n));
                        fs::create_dir_all(new.parent().unwrap()).unwrap();
                        write(&new, bytes).unwrap();
                    }
                }
                for n in 0..files.len() {
                    let at = swap.at(n);
                    if go() && swap.entries[n].old.is_some() {
                        if two_names { fs::hard_link(&at, aside(&at)) } else { fs::rename(&at, aside(&at)) }.unwrap();
                    }
                    if go() {
                        fs::rename(staged(&at), &at).unwrap();
                    }
                }
            }
            assert!(!two_names || dir.path().join("mandy-launcher.exe").exists(), "after {steps} steps");
            recover(dir.path());
            let after = all(dir.path());
            let expected = if steps > 3 * files.len() { updated() } else { before };
            assert_eq!(after, expected, "after {steps} steps");
            assert!(!dir.path().join(NOTE).exists());
        }
    }

    /// A launcher that runs is replaced in one step, on a disk with second names, and its name is there at every moment: a
    /// player without it has nothing left to repair Mandy with.
    #[cfg(windows)]
    #[test]
    fn the_launcher_is_never_missing_while_it_is_replaced() {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
            sync::atomic::{AtomicBool, Ordering},
        };
        let dir = install();
        let launcher = dir.path().join("mandy-launcher.exe");
        let program = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
        fs::copy(&program, &launcher).unwrap();
        let mut runs = Command::new(&launcher);
        // CREATE_NO_WINDOW.
        let mut runs = runs.stdin(Stdio::piped()).stdout(Stdio::null()).creation_flags(0x0800_0000).spawn().unwrap();
        let over = AtomicBool::new(false);
        let missing = std::thread::scope(|scope| {
            let looks = scope.spawn(|| {
                let mut missing = Vec::new();
                while !over.load(Ordering::Relaxed) {
                    missing.extend(fs::metadata(&launcher).err().map(|error| error.to_string()));
                }
                missing
            });
            for version in 0..20 {
                let files = [(PathBuf::from("mandy-launcher.exe"), format!("version {version}").into_bytes())];
                let done = replace_all(dir.path(), &files, |_, _| {});
                if done.is_err() {
                    over.store(true, Ordering::Relaxed);
                }
                done.unwrap();
            }
            over.store(true, Ordering::Relaxed);
            looks.join().unwrap()
        });
        runs.kill().unwrap();
        runs.wait().unwrap();
        assert!(missing.is_empty(), "{} times: {missing:?}", missing.len());
        assert_eq!(fs::read(&launcher).unwrap(), b"version 19");
    }

    /// Cut after two files, then updated by a launcher that knows no note: to the same version, or to the one after. What it
    /// wrote stays, all of it, and nothing of the cut is left.
    #[test]
    fn an_update_made_since_by_an_older_launcher_is_not_undone() {
        for version in ["new", "newer"] {
            let dir = install();
            let files = update();
            let swap = Swap::begin(dir.path(), &files).unwrap();
            swap.stage(&files, &mut |_, _| {}).unwrap();
            (0..2).for_each(|n| swap.place(n).unwrap());
            for (n, name) in FILES.iter().enumerate() {
                // One of them is the same in both versions.
                let said = if n == 1 { format!("new {name}") } else { format!("{version} {name}") };
                fs::write(dir.path().join(name), said).unwrap();
            }
            recover(dir.path());
            let after = all(dir.path());
            assert_eq!(after.len(), 6, "{after:?}");
            for (n, name) in FILES.iter().enumerate() {
                assert_eq!(after[*name], if n == 1 { format!("new {name}") } else { format!("{version} {name}") });
            }
        }
    }

    /// A note cut short, or one that names files elsewhere, changes nothing outside.
    #[test]
    fn a_note_that_cannot_be_read_or_goes_elsewhere_changes_nothing() {
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("mine.txt");
        fs::write(&file, "mine").unwrap();
        let up = format!("../{}/mine.txt", outside.path().file_name().unwrap().to_string_lossy());
        let new = digest(b"mine");
        let elsewhere = serde_json::json!([{"file": up, "old": null, "new": new}, {"file": file, "old": null, "new": new}]).to_string();
        for note in [r#"[{"file":"leonida.exe","ol"#, &elsewhere, "[]"] {
            let dir = install();
            let before = all(dir.path());
            fs::write(dir.path().join(NOTE), note).unwrap();
            recover(dir.path());
            assert_eq!(all(dir.path()), before, "{note}");
            assert!(file.is_file());
        }
    }

    /// Refused for good in one step, so not waited for: a copy of a CD or a zip can have every file like that.
    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_replaced_without_a_wait() {
        let dir = install();
        let file = dir.path().join("leonida.exe");
        let mut rights = fs::metadata(&file).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&file, rights).unwrap();
        let start = std::time::Instant::now();
        let swap = Swap::begin(dir.path(), &update()).unwrap();
        swap.stage(&update(), &mut |_, _| {}).unwrap();
        swap.place(0).unwrap();
        assert!(start.elapsed() < PAUSE * ONE_STEP_TRIES, "{:?}", start.elapsed());
        assert_eq!(fs::read(&file).unwrap(), b"new leonida.exe");
    }

    /// A file held open by another program: those before it are put back, and it is named.
    #[cfg(windows)]
    #[test]
    fn a_file_held_open_puts_the_others_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = install();
        let before = all(dir.path());
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.path().join("mandy-launcher.exe")).unwrap();
        let refused = replace_all(dir.path(), &update(), |_, _| {}).unwrap_err().to_string();
        assert!(refused.starts_with("[in-use] mandy-launcher.exe: "), "{refused}");
        drop(held);
        assert_eq!(all(dir.path()), before);
        // One cut short whose old file is held cannot be undone: it waits, and nothing is written over it.
        let swap = Swap::begin(dir.path(), &update()).unwrap();
        swap.stage(&update(), &mut |_, _| {}).unwrap();
        swap.place(0).unwrap();
        let old = aside(&dir.path().join("leonida.exe"));
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&old).unwrap();
        let refused = replace_all(dir.path(), &update(), |_, _| {}).unwrap_err().to_string();
        assert!(refused.starts_with("[in-use] mandy-update.json: ") && old.exists(), "{refused}");
        drop(held);
        recover(dir.path());
        assert_eq!(all(dir.path()), before);
        // Held for a moment only, as an antivirus does: it waits.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.path().join("leonida.exe")).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                drop(held);
            });
            replace_all(dir.path(), &update(), |_, _| {}).unwrap();
        });
        assert_eq!(all(dir.path()), updated());
    }

    /// What cannot be written leaves nothing behind, and the codes are those of the interface.
    #[test]
    fn what_stopped_it_has_a_code() {
        let dir = install();
        let before = all(dir.path());
        // A folder in the place of a file.
        fs::create_dir_all(dir.path().join("leonida.exe.new/x")).unwrap();
        assert!(replace_all(dir.path(), &update(), |_, _| {}).is_err());
        fs::remove_dir_all(dir.path().join("leonida.exe.new")).unwrap();
        assert_eq!(all(dir.path()), before);
        let code = |error: io::Error| said(&error, Path::new("a/b.dll")).to_string().split(' ').next().unwrap().to_owned();
        assert_eq!(code(io::ErrorKind::StorageFull.into()), "[disk-full]");
        assert_eq!(code(io::ErrorKind::PermissionDenied.into()), "[no-access]");
        assert_eq!(code(io::Error::other("else")), "b.dll:");
        #[cfg(windows)]
        assert_eq!([112, 32, 5].map(|n| code(io::Error::from_raw_os_error(n))), ["[disk-full]", "[in-use]", "[no-access]"]);
    }
}
