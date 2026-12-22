use std::path::{Path, PathBuf};

/// Lists replacement sources, returning an error instead of silently treating
/// a missing or unreadable source directory as an empty replacement set.
pub(crate) fn source_files(sources: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(sources).map_err(|e| {
        format!(
            "{}: cannot read replacement shader sources: {e}",
            sources.display()
        )
    })?;
    collect_paths(sources, entries.map(|entry| entry.map(|e| e.path())))
}

/// Collects the listed paths, failing on the first entry the directory
/// could not be read past, so a listing cut short is not taken for a
/// smaller replacement set.
pub(crate) fn collect_paths(
    sources: &Path,
    entries: impl Iterator<Item = std::io::Result<PathBuf>>,
) -> Result<Vec<PathBuf>, String> {
    entries.collect::<std::io::Result<Vec<_>>>().map_err(|e| {
        format!(
            "{}: cannot enumerate replacement shader sources: {e}",
            sources.display()
        )
    })
}

/// Takes out of `out`, and of the folders in it, the files named as a replacement's
/// (`is_ours`, by the file's name) that this build does not make (`made`): what an older source
/// left, or a source or a variant that is no more. The loader would read them all the same.
/// The files taken out.
pub(crate) fn prune(out: &Path, made: &[PathBuf], is_ours: &impl Fn(&str) -> bool) -> Result<Vec<PathBuf>, String> {
    let mut gone = Vec::new();
    for path in source_files(out)? {
        if path.is_dir() {
            gone.extend(prune(&path, made, is_ours)?);
        } else if path.file_name().and_then(|n| n.to_str()).is_some_and(is_ours) && !made.contains(&path) {
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            gone.push(path);
        }
    }
    Ok(gone)
}
