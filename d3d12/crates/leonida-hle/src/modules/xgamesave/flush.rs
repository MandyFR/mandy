//! Making a committed save version durable without making the title wait.
//!
//! `commit` renames the new version into place without flushing a file, so
//! the title's call returns as soon as the version is visible. Flushing
//! first (`File::sync_all` per file) held the title for 1.5 s once, when the
//! virtual disk of the dual-die VM was busy: the title's other threads wait for
//! its save, and the whole process stalled with it. The flush is done here,
//! on one background thread, after the call. The version it replaces is
//! removed only after it, so a crash of the whole host (the cache survives
//! a crash of the process) before the flush leaves the old version, and the
//! new one fails its `check` file and is not taken.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

struct State {
    /// The newest version asked for in each container, however the work
    /// went: asked once per version and process.
    asked: BTreeMap<PathBuf, u64>,
    /// Containers waiting, with the version to flush.
    queue: VecDeque<(PathBuf, u64)>,
    /// The container being worked on.
    busy: Option<PathBuf>,
    started: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    asked: BTreeMap::new(),
    queue: VecDeque::new(),
    busy: None,
    started: false,
});

/// Signals every change of the state: work to do, work done.
static CHANGED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn wait(guard: MutexGuard<'static, State>) -> MutexGuard<'static, State> {
    CHANGED.wait(guard).unwrap_or_else(|e| e.into_inner())
}

/// Asks for version `number` of the container in `dir` to be flushed and
/// the versions below it removed after that. Cheap, and made again for
/// every read of a container with an older version still in it: a version
/// asked for already, or a newer one, is not asked for again.
pub(super) fn finish(dir: &Path, number: u64) {
    let mut s = state();
    if s.asked.get(dir).is_some_and(|&asked| asked >= number) {
        return;
    }
    s.asked.insert(dir.to_path_buf(), number);
    match s.queue.iter().position(|(queued, _)| queued == dir) {
        Some(at) => s.queue[at].1 = number,
        None => s.queue.push_back((dir.to_path_buf(), number)),
    }
    if !s.started {
        s.started = std::thread::Builder::new()
            .name("save flush".into())
            .spawn(work)
            .is_ok();
    }
    CHANGED.notify_all();
}

/// Drops what is asked for the container in `dir` and waits for the flush
/// under way in it, for a deletion: Windows does not rename a folder with a
/// file open in it. Call it without the saves lock, which the flush needs
/// to finish.
pub(super) fn cancel(dir: &Path) {
    let mut s = state();
    s.queue.retain(|(queued, _)| queued != dir);
    s.asked.remove(dir);
    while s.busy.as_deref() == Some(dir) {
        s = wait(s);
    }
}

/// Waits until nothing is asked and nothing is under way (tests).
#[cfg(test)]
pub(super) fn settle() {
    let mut s = state();
    while !s.queue.is_empty() || s.busy.is_some() {
        s = wait(s);
    }
}

fn work() {
    loop {
        let (dir, number) = {
            let mut s = state();
            loop {
                if let Some((dir, number)) = s.queue.pop_front() {
                    s.busy = Some(dir.clone());
                    break (dir, number);
                }
                s = wait(s);
            }
        };
        run(&dir, number);
        state().busy = None;
        CHANGED.notify_all();
    }
}

fn run(dir: &Path, number: u64) {
    #[cfg(test)]
    hooks::passed();
    let version = dir.join(format!("v{number}"));
    let began = Instant::now();
    match make_durable(&version) {
        Ok(files) => {
            let ms = began.elapsed().as_millis();
            tracing::info!(
                version = number,
                files,
                ms,
                "game save flushed in the background"
            );
        }
        // Deleted or replaced meanwhile; nothing to protect.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            // The old version stays: this one may not be whole on the disk.
            tracing::warn!(dir = %dir.display(), %e, "game save not flushed");
            return;
        }
    }
    let _saves = super::saves_lock();
    super::remove_below(dir, number);
}

/// Flushes every file of the version folder `dir`; how many.
pub(super) fn make_durable(dir: &Path) -> std::io::Result<usize> {
    let mut files = 0;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let file = std::fs::OpenOptions::new().write(true).open(&path)?;
        #[cfg(test)]
        hooks::opened(&path);
        file.sync_all()?;
        #[cfg(test)]
        hooks::flushed(&path);
        files += 1;
    }
    Ok(files)
}

/// What the tests see of the thread, and how they stop it.
#[cfg(test)]
pub(super) mod hooks {
    use super::*;

    static GATE: Mutex<()> = Mutex::new(());
    static FLUSHED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// While held, the thread starts no job.
    pub fn hold() -> MutexGuard<'static, ()> {
        GATE.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn passed() {
        drop(hold());
    }

    pub(super) fn flushed(path: &Path) {
        FLUSHED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(path.to_path_buf());
    }

    /// How many files under `dir` were flushed so far.
    pub fn flushed_under(dir: &Path) -> usize {
        let flushed = FLUSHED.lock().unwrap_or_else(|e| e.into_inner());
        flushed.iter().filter(|path| path.starts_with(dir)).count()
    }

    static ARMED: Mutex<Option<PathBuf>> = Mutex::new(None);
    static OPEN: Mutex<()> = Mutex::new(());
    static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Stops the thread, the file it is flushing still open, at the first
    /// file under `dir` it comes to, for as long as the guard returned is
    /// held.
    pub fn hold_open(dir: &Path) -> MutexGuard<'static, ()> {
        let open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        *ARMED.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
        open
    }

    /// Whether the thread is stopped by [`hold_open`].
    pub fn stopped() -> bool {
        STOPPED.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(super) fn opened(path: &Path) {
        // Only the flush thread is stopped: a caller flushing under the saves
        // lock would wait for its own guard.
        if std::thread::current().name() != Some("save flush") {
            return;
        }
        let armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
        if !armed.as_ref().is_some_and(|dir| path.starts_with(dir)) {
            return;
        }
        drop(armed);
        STOPPED.store(true, std::sync::atomic::Ordering::SeqCst);
        // One file: the lock is the guard's until the test lets go.
        drop(OPEN.lock().unwrap_or_else(|e| e.into_inner()));
        ARMED.lock().unwrap_or_else(|e| e.into_inner()).take();
        STOPPED.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}
