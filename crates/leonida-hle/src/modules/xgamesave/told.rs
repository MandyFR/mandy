//! What the title was told of its saves in this run, and so whose each version on the disk is.
//!
//! The title has a new game where it is told that there is no save, and saves in the same place. Where that answer was
//! ours and not the disk's (another program held the save for one moment, or it came after the answer), the save there is
//! nobody's to replace. What is replaced and what is kept is decided from here (the module's head has the whole rule).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::{Files, Version, holds_no_more};

/// How long the title's own thread waits for a save that cannot be read just now, in one call and once a run for each save
/// (again once it could be read since). It asks for its saves as it starts and in its menus, and what it is not shown it
/// takes for not there.
pub(super) const READ_PATIENCE: Duration = Duration::from_millis(500);

/// What the title knows of one container.
#[derive(Clone, Default)]
pub(super) struct Known {
    /// Its own version, the one its game goes on from: the one it wrote or read last, else the one it was shown last.
    pub own: Option<Version>,
    /// Its own came after it was told something else of the container (that there is nothing, another version): it may not
    /// be aware of what it saves over.
    pub is_late: bool,
    /// When it asked last, it was told that there is nothing, or nothing that can be read.
    pub is_hidden: bool,
    /// The blobs that it read or wrote last in another version than its own, of which it read a part since: whether its game
    /// goes on from the one or the other is not to be told.
    pub apart: BTreeMap<String, Arc<Vec<u8>>>,
    /// The folder of the one before its own, with what it was seen to hold.
    pub kept: Option<(PathBuf, Files)>,
    /// Those of its own versions from before that, which another program held.
    pub replaced: BTreeMap<PathBuf, Files>,
    /// Those of which a copy is set aside already, and which another program holds.
    pub aside: BTreeMap<PathBuf, Files>,
}

impl Known {
    /// Whether the title may not have its own version in mind as it saves over it.
    pub fn is_misled(&self) -> bool {
        self.is_hidden || self.is_late
    }

    /// Whether the version folder `dir`, which holds `files`, is set aside already, and nothing came into it since.
    pub fn is_aside(&self, dir: &Path, files: &Files) -> bool {
        self.aside.get(dir).is_some_and(|then| holds_no_more(files, then))
    }

    /// Whether the version folder `dir`, which holds `files`, is one of its own from before the one before its own, and
    /// nothing came into it since. `is_marked`: its name says that it is the one before.
    pub fn is_done_with(&self, dir: &Path, files: &Files, is_marked: bool) -> bool {
        let kept = self.kept.as_ref().filter(|(kept, _)| kept == dir).map(|(_, then)| then);
        match self.replaced.get(dir).or(kept) {
            Some(then) => holds_no_more(files, then),
            // (From before the game started: its name is all that there is.)
            None => is_marked,
        }
    }

    /// Whether `version` is the title's own, or the one before it where its own is damaged.
    pub fn has(&self, version: &Version) -> bool {
        self.own.as_ref().is_some_and(|own| own.is(version) || version.next == Some(own.id))
    }
}

pub(super) struct Told {
    containers: BTreeMap<PathBuf, Known>,
    /// The folders all of which it asked for: what it was not shown of them is not there for it.
    listed: BTreeSet<PathBuf>,
    /// What was waited for in vain.
    waited: BTreeSet<PathBuf>,
}

static TOLD: Mutex<Told> =
    Mutex::new(Told { containers: BTreeMap::new(), listed: BTreeSet::new(), waited: BTreeSet::new() });

impl Told {
    pub fn now() -> MutexGuard<'static, Told> {
        TOLD.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_listed(&self, dir: &Path) -> bool {
        dir.parent().is_some_and(|root| self.listed.contains(root))
    }

    /// What the title knows of the container `dir`; none where it never asked.
    pub fn of(&self, dir: &Path) -> Option<Known> {
        let nothing = || self.is_listed(dir).then(|| Known { is_hidden: true, ..Known::default() });
        self.containers.get(dir).cloned().or_else(nothing)
    }

    /// Whether the title takes the container `dir` for empty.
    #[cfg(test)]
    pub fn takes_for_empty(&self, dir: &Path) -> bool {
        self.of(dir).is_some_and(|known| known.is_hidden)
    }

    /// The game is started again: the title knows nothing of what is in `root`.
    #[cfg(test)]
    pub fn forget(root: &Path) {
        let mut told = Told::now();
        told.containers.retain(|dir, _| !dir.starts_with(root));
        told.listed.remove(root);
        told.waited.retain(|at| !at.starts_with(root));
    }

    /// The title is shown that `dir` holds `version`, or has read it.
    pub fn shown(&mut self, dir: &Path, version: &Version, has_read: bool) {
        let is_expected = self.of(dir).is_none_or(|known| known.has(version));
        let known = self.containers.entry(dir.to_owned()).or_default();
        known.is_hidden = false;
        match &mut known.own {
            // As the disk has it now, with what it has read of it since.
            Some(own) if own.is(version) => {
                if has_read {
                    own.data.extend(version.data.clone());
                    known.apart.retain(|name, _| !version.data.contains_key(name));
                }
                (own.dir, own.next, own.files) = (version.dir.clone(), version.next, version.files.clone());
            }
            // One that is shown beside what it read or wrote is not what its game goes on from; one that it reads is.
            Some(own) if !has_read && !own.data.is_empty() => {}
            _ => {
                let data = if has_read { version.data.clone() } else { BTreeMap::new() };
                known.apart.extend(known.own.take().into_iter().flat_map(|own| own.data));
                known.apart.retain(|name, _| !data.contains_key(name));
                (known.own, known.is_late) = (Some(Version { data, ..version.clone() }), !is_expected);
            }
        }
    }

    /// The title is told that there is nothing in `dir`, or nothing that can be read.
    pub fn nothing(&mut self, dir: &Path) {
        self.containers.entry(dir.to_owned()).or_default().is_hidden = true;
    }

    /// The title is shown all there is under `root`, each container's folder with its version.
    pub fn all(&mut self, root: &Path, shown: &[(PathBuf, Version)]) {
        for (dir, version) in shown {
            self.shown(dir, version, false);
        }
        for (dir, known) in &mut self.containers {
            known.is_hidden |= dir.parent() == Some(root) && !shown.iter().any(|(there, _)| there == dir);
        }
        self.listed.insert(root.to_owned());
    }

    /// The title has made a version in `dir`: `known` has it, and what could not be put away for it.
    pub fn wrote(&mut self, dir: &Path, known: Known) {
        self.containers.insert(dir.to_owned(), known);
    }

    /// The title has taken away what it had in `dir`: what is there from now on is not its own.
    pub fn deleted(&mut self, dir: &Path) {
        self.containers.insert(dir.to_owned(), Known { is_hidden: true, ..Known::default() });
    }

    /// Whether `at` was waited for in vain, and could not be read since.
    pub fn has_waited(&self, at: &Path) -> bool {
        self.waited.contains(at)
    }

    pub fn wait_no_more(&mut self, at: &Path) {
        self.waited.insert(at.to_owned());
    }

    pub fn could_read(&mut self, at: &Path) {
        self.waited.remove(at);
    }

    /// [`again_until`], for the title's thread, of what is in `at`. Only one who has waited has used the patience up.
    pub fn look_again<T>(at: &Path, until: Instant, ask: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
        let is_waited_for = Instant::now() < until && !Told::now().has_waited(at);
        let answer = again_until(if is_waited_for { until } else { Instant::now() }, ask);
        match &answer {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                if is_waited_for {
                    Told::now().wait_no_more(at);
                }
            }
            _ => Told::now().could_read(at),
        }
        answer
    }
}

/// Between two looks at what cannot be read.
pub(super) const A_LITTLE: Duration = Duration::from_millis(20);

/// `ask` again until then where the host's answer is an error that may pass: another program holds a file for a moment, or is
/// just now filling the folder. That there is nothing is an answer.
pub(super) fn again_until<T>(until: Instant, mut ask: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    loop {
        match ask() {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && Instant::now() < until => {
                std::thread::sleep(A_LITTLE.min(until.saturating_duration_since(Instant::now())));
            }
            answer => return answer,
        }
    }
}

#[cfg(test)]
#[test]
fn what_its_game_goes_on_from_is_the_titles_own_and_what_came_since_is_late() {
    let version = |number| Version { number, id: number, ..Version::default() };
    // (With a blob, as it was read or written.)
    let read = |number: u64| {
        let data = [("a".to_owned(), std::sync::Arc::new(number.to_le_bytes().to_vec()))].into();
        Version { blobs: vec![("a".into(), 8)], data, ..version(number) }
    };
    let mut told = Told { containers: BTreeMap::new(), listed: BTreeSet::new(), waited: BTreeSet::new() };
    let root = PathBuf::from("root");
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join(name));
    let own = |told: &Told, dir: &Path| told.of(dir).map(|k| (k.own.as_ref().map(|v| v.number), k.is_late, k.is_hidden));
    assert_eq!(own(&told, &a), None, "it never asked");
    told.all(&root, &[(a.clone(), version(5))]);
    assert_eq!((own(&told, &a), own(&told, &b)), (Some((Some(5), false, false)), Some((None, false, true))));
    // Another version beside its own, which it is shown and does not read, is not what it goes on from, if it read its own.
    told.shown(&a, &version(7), false);
    assert_eq!(own(&told, &a), Some((Some(7), true, false)), "it knows no more of the one than of the other");
    told.containers.clear();
    told.listed.clear();
    told.shown(&a, &read(5), true);
    told.shown(&a, &version(9), false);
    assert_eq!(own(&told, &a), Some((Some(5), false, false)));
    // The same with other dates is the same.
    let restored = Version { files: [("0".into(), (8, 1))].into(), ..read(5) };
    told.shown(&a, &restored, true);
    assert_eq!((own(&told, &a), &told.of(&a).unwrap().own.unwrap().files), (Some((Some(5), false, false)), &restored.files));
    told.shown(&a, &read(9), true);
    assert_eq!(own(&told, &a), Some((Some(9), true, false)), "read: it is, and came late");
    // Of another one it reads a part: what it knows of the rest is of the one from before, until it has read that too.
    let part = |name: &str| {
        let data = [(name.to_owned(), Arc::new(vec![7]))].into();
        Version { blobs: vec![("a".into(), 1), ("b".into(), 1)], data, ..version(7) }
    };
    let apart = |told: &Told| told.of(&b).unwrap().apart.into_keys().collect::<Vec<_>>();
    told.wrote(&b, Known { own: Some(read(6)), ..Known::default() });
    told.shown(&b, &part("b"), true);
    assert_eq!((own(&told, &b), apart(&told)), (Some((Some(7), true, false)), vec!["a".to_owned()]));
    told.shown(&b, &part("a"), true);
    assert_eq!((own(&told, &b), apart(&told)), (Some((Some(7), true, false)), vec![]));
    told.containers.remove(&b);
    told.shown(&a, &read(9), true);
    assert_eq!(own(&told, &a), Some((Some(9), true, false)));
    // Not shown, and shown again; one that was not there at first; one it makes, and one it takes away.
    told.all(&root, &[]);
    assert_eq!(own(&told, &a), Some((Some(9), true, true)));
    told.all(&root, &[(a.clone(), version(9)), (b.clone(), version(3))]);
    assert_eq!((own(&told, &a), own(&told, &b)), (Some((Some(9), true, false)), Some((Some(3), true, false))));
    told.wrote(&c, Known { own: Some(version(1)), ..Known::default() });
    told.wrote(&b, Known { own: Some(version(4)), ..Known::default() });
    assert_eq!((own(&told, &b), own(&told, &c)), (Some((Some(4), false, false)), Some((Some(1), false, false))));
    told.deleted(&b);
    told.shown(&b, &version(4), true);
    assert_eq!(own(&told, &b), Some((Some(4), true, false)), "somebody put it back");
    let before = |number, of| Version { next: Some(of), ..version(number) };
    told.wrote(&b, Known { own: Some(version(4)), ..Known::default() });
    told.shown(&b, &before(3, 4), true);
    assert_eq!(own(&told, &b), Some((Some(3), false, false)), "the newest was damaged: the one before it is its own too");
    told.wrote(&b, Known { own: Some(version(4)), ..Known::default() });
    told.shown(&b, &before(3, 5), true);
    assert_eq!(own(&told, &b), Some((Some(3), true, false)), "another PC's one before");
    // Asked for by its name and not there, then made.
    let alone = PathBuf::from("other").join("a");
    told.nothing(&alone);
    assert!(told.takes_for_empty(&alone));
    told.shown(&alone, &version(7), false);
    assert_eq!(own(&told, &alone), Some((Some(7), true, false)));
}
