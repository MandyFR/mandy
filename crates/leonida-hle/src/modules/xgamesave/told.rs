//! What the title was told of its saves in this run, and so whose each version on the disk is.
//!
//! The title has a new game where it is told that there is no save, and saves in the same place. Where that answer was
//! ours and not the disk's (another program held the save for one moment, or it came after the answer), the save there is
//! nobody's to replace. What is replaced and what is kept is decided from here (the module's head has the whole rule).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::Version;

/// How long the title's own thread waits for a save that cannot be read just now, in one call and once a run for each save
/// (again once it could be read since). It asks for its saves as it starts and in its menus, and what it is not shown it
/// takes for not there.
pub(super) const READ_PATIENCE: Duration = Duration::from_millis(500);

/// What the title knows of one container.
#[derive(Clone, Default)]
pub(super) struct Known {
    /// Its own version, the one its game goes on from: the one it wrote or read last, else the first it was shown.
    pub own: Option<Version>,
    /// Its own came after it was told something else of the container (that there is nothing, another version): it may not
    /// be aware of what it saves over.
    pub is_late: bool,
    /// When it asked last, it was told that there is nothing, or nothing that can be read.
    pub is_hidden: bool,
    /// The folders that may go: of its own versions that a later one took the place of, and of what is set aside already;
    /// another program held them.
    pub replaced: BTreeSet<PathBuf>,
    /// Those that are not its own and could not be set aside, whatever their name.
    pub others: BTreeSet<PathBuf>,
}

impl Known {
    /// Whether `version` is the title's own (the one before the newest is, whatever became of that one), and it has it in
    /// mind: what it saves takes its place.
    pub fn goes_on_from(&self, version: &Version) -> bool {
        let is_own = version.is_kept || self.own.as_ref().is_some_and(|own| own.is(version));
        is_own && !self.is_hidden && !self.is_late
    }

    /// Whether what is in the version folder `dir` is not needed any more once there is another save: `is_kept`, by its name
    /// it is the one before the newest.
    pub fn was_own(&self, dir: &Path, is_kept: bool) -> bool {
        self.replaced.contains(dir) || (is_kept && !self.others.contains(dir))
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
        let is_first = self.of(dir).is_none();
        let known = self.containers.entry(dir.to_owned()).or_default();
        known.is_hidden = false;
        // One that is shown beside its own is not what its game goes on from; one that it reads is.
        if known.own.as_ref().is_none_or(|own| has_read && !own.is(version)) {
            // (The one before the newest is its own game's.)
            (known.own, known.is_late) = (Some(version.clone()), !is_first && !version.is_kept);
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
    let version = |number| Version { number, ..Version::default() };
    let mut told = Told { containers: BTreeMap::new(), listed: BTreeSet::new(), waited: BTreeSet::new() };
    let root = PathBuf::from("root");
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join(name));
    let own = |told: &Told, dir: &Path| told.of(dir).map(|k| (k.own.as_ref().map(|v| v.number), k.is_late, k.is_hidden));
    assert_eq!(own(&told, &a), None, "it never asked");
    told.all(&root, &[(a.clone(), version(5))]);
    assert_eq!((own(&told, &a), own(&told, &b)), (Some((Some(5), false, false)), Some((None, false, true))));
    // Another version beside its own, which it is shown and does not read, is not what it goes on from.
    told.shown(&a, &version(9), false);
    assert_eq!(own(&told, &a), Some((Some(5), false, false)));
    told.shown(&a, &version(9), true);
    assert_eq!(own(&told, &a), Some((Some(9), true, false)), "read: it is, and came late");
    told.shown(&a, &version(9), true);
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
    told.shown(&b, &Version { is_kept: true, ..version(3) }, true);
    assert_eq!(own(&told, &b), Some((Some(3), false, false)), "the newest was damaged: the one before it is its own too");
    // Asked for by its name and not there, then made.
    let alone = PathBuf::from("other").join("a");
    told.nothing(&alone);
    assert!(told.takes_for_empty(&alone));
    told.shown(&alone, &version(7), false);
    assert_eq!(own(&told, &alone), Some((Some(7), true, false)));
}
