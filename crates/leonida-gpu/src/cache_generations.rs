//! The shader cache's folders per translator (`leonida_pipeline::generations`): the translations of
//! one translator and its settings (`shader_cache::build`) are kept in `translator-<16 hex>` under the
//! cache's `shaders` folder, so that those of a translator no build uses any more can be removed as a
//! whole when a run starts, on a thread of its own below the others (the run does not wait for it).
//!
//! What is removed, and when (`LEONIDA_CACHE_CLEANUP=0` keeps everything):
//! - a translator's folder made by an older source (the commit time `build.rs` puts in the program,
//!   [`set_source_time`]; without one, the program file's own time) and not used for [`GRACE`] (at once), but for those
//!   of the newest source among them ([`keeps_the_one_before`]): the version just before, which the player may go back
//!   to. Only by the process that keeps the notes of what is made ([`before_removal`]), and once they are put right;
//! - the entries of builds before these folders (two hex digit folders right under `shaders`
//!   holding entry files only), when none of those folders changed for [`GRACE`];
//! - nothing while another process uses the folder (each holds its lock shared once it has opened
//!   its translator's folder; an INFO line), nothing of a folder with a file open in it (a WARN
//!   line), and nothing at all when `shaders` is a link or a junction (a WARN line).
//!
//! The precompile's processes (`leonida warm --these`) are started with `LEONIDA_CACHE_CLEANUP=0`:
//! the process that starts them holds the folder, and has swept it.
//!
//! An older program sharing the folder never removes a newer one's translations, and the same
//! program run with another translator setting (`leonida_shader::SWITCHES`, another card) keeps the
//! folders of both. An A/B of two builds sharing one cache sets `LEONIDA_CACHE_CLEANUP=0` on both
//! sides, or the newer one removes the older one's translations. The replacement shaders (`LEONIDA_SHADER_REPLACE`) have no part in it: the cache never holds a
//! replacement (`shader_replace`), so changing them makes no new folder and removes none.

use std::path::Path;
use std::sync::OnceLock;

use leonida_pipeline::Cache;
use leonida_pipeline::generations::{self, Holder, Policy, Swept};

/// The start of a translator's folder name.
const PREFIX: &str = "translator-";
/// How long an older translator's folder goes unused before it is removed: not at all. A newer program never reads it
/// and translates every shader again, so it only takes room (it stayed three days until 2.1.0).
pub(crate) const GRACE: u64 = 0;
/// The room the drive keeps free for the version before to stay on it, in bytes.
const ROOM: u64 = 30 << 30;

/// Whether the version before stays in the cache beside this one: what it made is there again for the player who goes
/// back to it. Not on a drive with less than [`ROOM`] free.
pub(crate) fn keeps_the_one_before(dir: &Path) -> bool {
    crate::disk::free(dir).is_none_or(|free| free >= ROOM)
}

/// The switch: on unless set to an off word.
const SWITCH: &str = "LEONIDA_CACHE_CLEANUP";

static SOURCE_TIME: OnceLock<u64> = OnceLock::new();
static HOLDER: OnceLock<Holder> = OnceLock::new();
static BEFORE_REMOVAL: OnceLock<fn(bool) -> bool> = OnceLock::new();
/// The thread that removes the older translators' folders, until [`tidied`] waited for it.
static TIDYING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Waits for the end of the removal [`open`] started, if one runs.
pub(crate) fn tidied() {
    let thread = TIDYING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

/// What is to run right before an older translator's folder is removed, with whether the version just before this one
/// stays: a version whose translations go is no longer noted as made, or it would start without them and translate in
/// play. Nothing is removed when it answers no, nor in a process that gave none. Before the cache is first used.
pub fn before_removal(run: fn(bool) -> bool) {
    let _ = BEFORE_REMOVAL.set(run);
}

/// When the source of this program was made, seconds since 1970 (the program's `build.rs` reads the
/// commit's time): what tells an older translator's folder from a newer one. Before the cache is
/// first used.
pub fn set_source_time(secs: u64) {
    let _ = SOURCE_TIME.set(secs);
}

/// When this program's source was made ([`set_source_time`]), else when its file was written; 0
/// (older than any other: removes nothing but the layout before these folders) if neither is known.
pub(crate) fn made_at() -> u64 {
    SOURCE_TIME.get().copied().unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| std::fs::metadata(exe).ok())
            .and_then(|m| m.modified().ok())
            .map_or(0, secs)
    })
}

pub(crate) fn secs(at: std::time::SystemTime) -> u64 {
    at.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether the clean-up is on ([`SWITCH`]): unset or empty, on.
pub(crate) fn cleanup_on() -> bool {
    std::env::var_os(SWITCH).is_none_or(|v| v.to_string_lossy().trim().is_empty())
        || leonida_core::switch::on(SWITCH)
}

/// The folder of the translator `build` under the cache's `shaders` folder.
pub(crate) fn folder_name(build: &[u8; 32]) -> String {
    let hex: String = build[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("{PREFIX}{hex}")
}

/// The cache of the translator `build` under `root` (the cache's `shaders` folder), its mark written;
/// the older translators' folders are removed on a thread of their own, which then holds the
/// folder's lock for the rest of the run. `None` (with a WARN) when it cannot be opened: every shader
/// is then translated afresh.
pub(crate) fn open(root: &Path, build: &[u8; 32]) -> Option<Cache> {
    let name = folder_name(build);
    let made_at = made_at();
    let opened = Cache::open(root)
        .and_then(|_| {
            Ok(generations::enter(
                root,
                &name,
                made_at,
                secs(std::time::SystemTime::now()),
            )?)
        })
        .and_then(|dir| Cache::open(dir));
    let cache = match opened {
        Ok(cache) => cache,
        Err(e) => {
            tracing::warn!(error = %e, "shader cache: cannot be opened, every shader is translated afresh");
            let other = || std::io::Error::other(format!("{e:#}"));
            let io = e.root_cause().downcast_ref::<std::io::Error>().and_then(std::io::Error::raw_os_error);
            crate::disk::not_kept(root, &io.map_or_else(other, std::io::Error::from_raw_os_error));
            return None;
        }
    };
    tracing::info!(folder = %root.join(&name).display(), "shader cache: this translator's translations are kept in their own folder");
    let root = root.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("leonida-shader-cache-tidy".into())
        .spawn(move || {
            // Below the title's threads and the pipeline workers, its disk reads and writes too
            // (background mode lowers the thread's I/O and memory priorities).
            // SAFETY: plain calls on this thread.
            unsafe {
                use windows::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                    THREAD_PRIORITY_LOWEST,
                };
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
            if cleanup_on() {
                report(
                    &root,
                    tidy(&root, &name, made_at, secs(std::time::SystemTime::now()), keeps_the_one_before(&root), &|spares| {
                        BEFORE_REMOVAL.get().is_some_and(|run| run(spares))
                    }),
                );
            } else {
                tracing::debug!(
                    "shader cache: {SWITCH}=0, older translators' translations are kept"
                );
            }
            match generations::hold(&root) {
                Ok(holder) => {
                    let _ = HOLDER.set(holder);
                }
                Err(e) => {
                    tracing::debug!(error = %e, "shader cache: the folder's lock is not held")
                }
            }
        });
    match spawned {
        Ok(thread) => *TIDYING.lock().unwrap_or_else(|e| e.into_inner()) = Some(thread),
        Err(e) => tracing::warn!(error = %e, "shader cache: no thread to remove older translators' translations"),
    }
    Some(cache)
}

/// Removes under `root` what [`open`]'s thread removes, for the translator folder `current` of a
/// source made at `made_at`, at `now`; those of the version just before stay with `keeps_one`, and `may` is asked before
/// any goes.
pub(crate) fn tidy(
    root: &Path,
    current: &str,
    made_at: u64,
    now: u64,
    keeps_one: bool,
    may: &dyn Fn(bool) -> bool,
) -> std::io::Result<Swept> {
    generations::sweep_after(
        root,
        current,
        &Policy {
            prefix: PREFIX,
            id_hex: 16,
            made_at,
            now,
            grace: GRACE,
            spares_newest: keeps_one,
        },
        may,
    )
}

/// The log lines of a [`tidy`].
fn report(root: &Path, swept: std::io::Result<Swept>) {
    let swept = match swept {
        Ok(swept) => swept,
        Err(e) => {
            tracing::warn!(error = %e, folder = %root.display(), "shader cache: older translators' translations not removed");
            return;
        }
    };
    if swept.busy {
        tracing::info!(
            folder = %root.display(),
            "shader cache: another leonida uses this cache folder: older translators' translations are not removed this time"
        );
        return;
    }
    for (folder, error) in &swept.refused {
        tracing::warn!(folder, error = %error, "shader cache: an older translator's folder is in use or locked: nothing of it was removed");
    }
    for (folder, error) in &swept.unfinished {
        tracing::warn!(folder, error = %error, "shader cache: an older translator's folder was not deleted whole: the rest is removed at a later start");
    }
    if swept.freed > 0 || !swept.removed.is_empty() {
        tracing::info!(
            folders = swept.removed.len(),
            freed_bytes = swept.freed,
            freed_mb = swept.freed >> 20,
            kept = swept.kept,
            "shader cache: older translators' translations removed"
        );
    } else {
        tracing::debug!(
            kept = swept.kept,
            "shader cache: no older translator's translations to remove"
        );
    }
}

/// Two translators' entries in the shader cache's folder, the older one's used a minute
/// ago: a run of the newer one removes the older one's folder, counts the bytes freed, and
/// serves its own entries again without translating; a run of the older one (an older test build
/// sharing the folder) removes nothing of the newer one's.
#[cfg(test)]
#[test]
fn an_older_translators_entries_are_removed_and_the_current_ones_served() {
    use crate::shader_cache::{cached, stub_translation};
    let dir = tempfile::tempdir().expect("a temporary folder");
    let root = dir.path();
    let (old, new) = ([1u8; 32], [2u8; 32]);
    let (old_made, new_made, now) = (1_700_000_000, 1_700_100_000, 1_700_200_000);
    let fill =
        |build: &[u8; 32], made_at: u64, used: u64, translate: &(dyn Fn(u8) -> u8 + Sync)| {
            let cache =
                Cache::open(generations::enter(root, &folder_name(build), made_at, used).unwrap())
                    .unwrap();
            (0..4u8)
                .map(|n| {
                    let container = [b'c', n];
                    cached(
                        &cache,
                        "shader.dxil",
                        build,
                        true,
                        false,
                        &[0; 32],
                        &container,
                        |_| Ok(stub_translation(translate(n))),
                    )
                    .unwrap()
                    .dxil[4]
                })
                .collect::<Vec<_>>()
        };
    assert_eq!(fill(&old, old_made, now - 60, &|n| n), [0, 1, 2, 3]);
    assert_eq!(fill(&new, new_made, now, &|n| n + 10), [10, 11, 12, 13]);
    let old_bytes = generations::folder_bytes(&root.join(folder_name(&old)));
    assert!(old_bytes > 0);

    // The older build, run again: the newer folder is kept.
    let swept = tidy(root, &folder_name(&old), old_made, now, true, &|_| panic!("nothing is to go")).unwrap();
    assert!(
        swept.removed.is_empty() && root.join(folder_name(&new)).is_dir(),
        "{:?}",
        swept.removed
    );

    // The newer one keeps the version just before, in both its settings, and not an older one used since.
    let (oldest, setting) = ([3u8; 32], [4u8; 32]);
    fill(&oldest, old_made - 60, now, &|n| n);
    fill(&setting, old_made, now - 900, &|n| n);
    let swept = tidy(root, &folder_name(&new), new_made, now, true, &|_| false).unwrap();
    assert!(swept.removed.is_empty(), "its notes could not be put right: {:?}", swept.removed);
    let swept = tidy(root, &folder_name(&new), new_made, now, true, &|spares| spares).unwrap();
    assert_eq!((swept.removed, swept.kept), (vec![folder_name(&oldest)], 2));
    assert_eq!(fill(&old, old_made, now - 60, &|_| panic!("translated again")), [0, 1, 2, 3]);

    // With no room for it, it goes.
    std::fs::remove_dir_all(root.join(folder_name(&setting))).unwrap();
    let swept = tidy(root, &folder_name(&new), new_made, now, false, &|spares| !spares).unwrap();
    assert_eq!(swept.removed, [folder_name(&old)]);
    assert_eq!(swept.freed, old_bytes);
    assert!(!root.join(folder_name(&old)).exists());
    assert_eq!(
        fill(&new, new_made, now, &|_| panic!("translated again")),
        [10, 11, 12, 13]
    );
}
