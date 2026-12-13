// Mandy's `apps/leonida/src/recipes.rs`, as it was before the fork (tag avant-fork-0912).
//! `leonida pipeline-recipes`: the descriptions of the pipelines our tours made (`known::recipes`), exported from
//! pipeline cache folders, checked against a player's copy, and put into a new player's book before the warm-up
//! (`LEONIDA_PIPELINE_RECIPES`, off by default): the containers they name are found by hash in the player's own
//! `shaders.rpf`, so the warm-up makes them on the player's card from the player's files.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};
use leonida_hle::known_pipelines::recipes;

use crate::out::say;
use crate::shader::{MAX_FILE, Source, sources};

/// `LEONIDA_PIPELINE_RECIPES` (off by default): `1` the file beside the executable ([`recipes::FILE`]), another
/// value the file it names; unset, empty or `0` off.
pub fn file_from(value: Option<&str>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    match value.map(str::trim) {
        None | Some("" | "0") => None,
        Some("1") => exe_dir.map(|d| d.join(recipes::FILE)),
        Some(path) => Some(PathBuf::from(path)),
    }
}

/// `leonida pipeline-recipes export`: each input a pipeline cache folder, or a recipes file an earlier export wrote
/// (the shipped `pipeline-recipes.bin`); a path that is neither is an error, not passed over.
pub fn export(out: &Path, inputs: &[PathBuf]) -> Result<()> {
    let mut files = Vec::new();
    for path in inputs {
        if path.is_file() {
            files.push(Some(std::fs::read(path).with_context(|| format!("reading {}", path.display()))?));
        } else {
            anyhow::ensure!(path.is_dir(), "{}: neither a pipeline cache folder nor a recipes file", path.display());
            files.push(None);
        }
    }
    let inputs: Vec<recipes::Input> = inputs
        .iter()
        .zip(&files)
        .map(|(path, file)| match file {
            Some(bytes) => recipes::Input::Recipes(bytes),
            None => recipes::Input::Folder(path),
        })
        .collect();
    let n = recipes::export_inputs(&inputs, out).with_context(|| format!("writing {}", out.display()))?;
    say!(
        "{} pipeline recipes written to {} ({} duplicates merged, {} records refused): keys, stages, container hashes, masked rows and graphics states only",
        n.written,
        out.display(),
        n.duplicates,
        n.refused
    );
    Ok(())
}

/// The container bytes of a source: a packed record whole, a container found as is cut at the size its header
/// gives (bytes 24..28 of a `DXBC` header), as the title passes it.
fn container<'a>(source: &'a Source<'a>) -> Option<std::borrow::Cow<'a, [u8]>> {
    let bytes = source.bytes()?;
    if let (Source::Raw { .. }, std::borrow::Cow::Borrowed(data)) = (source, &bytes) {
        let size = u32::from_le_bytes(data.get(24..28)?.try_into().ok()?) as usize;
        return Some(std::borrow::Cow::Borrowed(data.get(..size)?));
    }
    Some(bytes)
}

/// Hands each container of the files under `paths` to `offer` on `threads` threads until it answers that none is
/// wanted any more.
fn each_container(paths: &[PathBuf], threads: usize, offer: &(dyn Fn(&[u8]) -> bool + Sync)) {
    let stop = std::sync::atomic::AtomicBool::new(false);
    for root in paths {
        for entry in walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if !entry.file_type().is_file() || entry.metadata().map_or(0, |m| m.len()) > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else { continue };
            let jobs = sources(&data);
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..threads.min(jobs.len()) {
                    s.spawn(|| {
                        while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                            if let Some(bytes) = container(job)
                                && !offer(&bytes)
                            {
                                stop.store(true, Ordering::Relaxed);
                            }
                        }
                    });
                }
            });
        }
    }
}

/// Before the warm-up: the recipes of `LEONIDA_PIPELINE_RECIPES` the book in `dir` lacks are put into it, with
/// the containers found in `shaders` (the player's `shaders.rpf` or game folder). Logs once what was done; an
/// error leaves the book as it was and the warm-up goes on.
pub fn before_warm(dir: &Path, shaders: &[PathBuf], learn: bool, current: u16) {
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let Some(file) = file_from(std::env::var("LEONIDA_PIPELINE_RECIPES").ok().as_deref(), exe_dir.as_deref()) else {
        return;
    };
    if let Err(e) = seed(dir, &file, shaders, learn, current) {
        say!("LEONIDA_PIPELINE_RECIPES: {} not used: {e:#}", file.display());
    }
}

fn seed(dir: &Path, file: &Path, shaders: &[PathBuf], learn: bool, current: u16) -> Result<()> {
    let began = std::time::Instant::now();
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let all = recipes::read(&bytes).map_err(anyhow::Error::msg)?;
    let total = all.len();
    let plan = recipes::plan(dir, all, current, learn);
    let (known, other, learned_off, to_take) = (plan.known, plan.other_settings, plan.learned_off, plan.recipes.len());
    let missing_before = plan.missing_before;
    if to_take == 0 {
        say!(
            "LEONIDA_PIPELINE_RECIPES: {total} recipes, {known} in the book already, {other} of other settings, {learned_off} learned ones left out, {missing_before} whose shader an earlier start did not find (recipes-missing.txt): nothing to add"
        );
        return Ok(());
    }
    anyhow::ensure!(
        plan.need.is_empty() || !shaders.is_empty(),
        "no shader archive given (warm --shaders <shaders.rpf>) for {} containers",
        plan.need.len()
    );
    let seeder = Mutex::new(recipes::Seeder::new(dir, plan)?);
    let failed = Mutex::new(None);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    if lock(&seeder).wanted() > 0 {
        each_container(shaders, threads, &|bytes| {
            let mut s = lock(&seeder);
            if let Err(e) = s.offer(bytes) {
                *lock(&failed) = Some(e);
                return false;
            }
            s.wanted() > 0
        });
    }
    if let Some(e) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e).context("writing known-shaders.bin");
    }
    let seeded = seeder.into_inner().unwrap_or_else(|e| e.into_inner()).finish()?;
    say!(
        "LEONIDA_PIPELINE_RECIPES: {total} recipes: {} put into the book ({} containers found in the player's files), {} left out (a container not found), {known} known already, {other} of other settings, {learned_off} learned ones left out; {:.1} s",
        seeded.imported,
        seeded.containers,
        seeded.missing,
        began.elapsed().as_secs_f64()
    );
    Ok(())
}

/// `leonida pipeline-recipes check`: how many of the file's recipes the player's files can describe, against an
/// empty book (a new player's), without writing anything.
pub fn check(file: &Path, shaders: &[PathBuf]) -> Result<()> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let all = recipes::read(&bytes).map_err(anyhow::Error::msg)?;
    let empty = std::env::temp_dir().join(format!("leonida-recipes-check-{}", std::process::id()));
    let plan = recipes::plan(&empty, all, 0, true);
    let need: std::collections::HashSet<[u8; 32]> = plan.need.keys().copied().collect();
    let found = Mutex::new(std::collections::HashSet::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    each_container(shaders, threads, &|bytes| {
        let hash = *blake3::hash(bytes).as_bytes();
        let mut found = lock(&found);
        if need.contains(&hash) {
            found.insert(hash);
        }
        found.len() < need.len()
    });
    let found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    let whole = plan.recipes.iter().filter(|r| r.shaders().iter().all(|(_, h)| found.contains(h))).count();
    say!(
        "{} recipes; {} containers named, {} found in the given files; {whole} recipes could be made, {} could not",
        plan.recipes.len(),
        need.len(),
        found.len(),
        plan.recipes.len() - whole
    );
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_set() {
        let exe = Path::new("C:/game");
        assert_eq!(file_from(None, Some(exe)), None);
        assert_eq!(file_from(Some("0"), Some(exe)), None);
        assert_eq!(file_from(Some(" "), Some(exe)), None);
        assert_eq!(file_from(Some("1"), Some(exe)), Some(exe.join(recipes::FILE)));
        assert_eq!(file_from(Some("D:/r.bin"), Some(exe)), Some(PathBuf::from("D:/r.bin")));
    }

    /// A container found as is in a file is cut at the size its header gives (hand-made header, no shader).
    #[test]
    fn a_raw_container_is_cut_at_its_size() {
        let mut data = b"DXBC".to_vec();
        data.extend([0u8; 20]);
        data.extend(32u32.to_le_bytes());
        data.extend([7u8; 4]);
        data.extend([9u8; 10]);
        let source = Source::Raw { offset: 0, data: &data };
        assert_eq!(container(&source).unwrap().len(), 32);
        let short = Source::Raw { offset: 0, data: &data[..20] };
        assert!(container(&short).is_none());
    }
}
