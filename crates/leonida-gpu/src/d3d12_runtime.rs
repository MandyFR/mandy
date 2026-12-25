//! Which Direct3D 12 runtime (`D3D12Core.dll`) this process runs on, for what
//! is kept on the disk of its pipelines.
//!
//! A pipeline's blob holds the runtime it was made by beside the driver's
//! version: another runtime refuses it (`0x887E0002`,
//! `D3D12_ERROR_DRIVER_VERSION_MISMATCH`), and the game makes the pipeline
//! again while it is played. So the blobs of each runtime have a folder of
//! their own ([`crate::pipeline::BlobScope`]), and the precompile notes what
//! it made for each apart (`pipeline::known::fingerprint`).

use std::sync::OnceLock;

/// The runtime Mandy has shipped in `D3D12\` since before 2.2.0 (the Agility
/// SDK's 1.620.2). What it made keeps the names it had before the runtime was
/// part of them, so nobody's precompile is made again. Not to be changed when
/// another is shipped: that one's names then differ by themselves, which they
/// must.
const UNNAMED: [u16; 4] = [1, 620, 2, 0];

/// The file version of the runtime loaded, where what it makes is to be kept
/// apart from what [`UNNAMED`] made; `None` with that one, where the version
/// cannot be read, and under Wine, whose Direct3D 12 is vkd3d-proton: its
/// pipelines are not this library's. To be asked with a device made.
pub(crate) fn other() -> Option<[u16; 4]> {
    #[cfg(test)]
    if let Some(runtime) = TESTED.get() {
        return runtime;
    }
    static OTHER: OnceLock<Option<[u16; 4]>> = OnceLock::new();
    *OTHER.get_or_init(|| {
        let loaded = crate::overlay::dll_version("D3D12Core.dll");
        apart(loaded, crate::host::on_wine())
    })
}

fn apart(loaded: Option<[u16; 4]>, wine: bool) -> Option<[u16; 4]> {
    loaded.filter(|version| !wine && *version != UNNAMED)
}

/// `version` as the bytes a name's hash takes.
pub(crate) fn bytes(version: [u16; 4]) -> [u8; 8] {
    let mut out = [0; 8];
    for (to, part) in out.chunks_exact_mut(2).zip(version) {
        to.copy_from_slice(&part.to_le_bytes());
    }
    out
}

#[cfg(test)]
thread_local! {
    static TESTED: std::cell::Cell<Option<Option<[u16; 4]>>> = const { std::cell::Cell::new(None) };
}

/// `f` with `runtime` as what [`other`] says on this thread.
#[cfg(test)]
pub(crate) fn with_other<T>(runtime: Option<[u16; 4]>, f: impl FnOnce() -> T) -> T {
    TESTED.set(Some(runtime));
    let out = f();
    TESTED.set(None);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The launcher downloads the runtime [`UNNAMED`] is of. This fails when it moves to another: [`UNNAMED`] stays
    /// (everyone's pipelines are then prepared again once, as they must be), the version here changes, and the texts
    /// that speak of the bundled runtime are read again (`docs/environment-variables.md`, `LEONIDA_AGILITY`; the
    /// warning in `pipeline::blobs::store`).
    #[test]
    fn the_launcher_downloads_the_unnamed_runtime() {
        let shipped = UNNAMED;
        let runtimes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../launcher/src-tauri/src/runtimes.rs");
        let text = std::fs::read_to_string(runtimes).unwrap();
        let [major, minor, patch, _] = shipped;
        let title = format!("Direct3D 12 Agility SDK {major}.{minor}.{patch}\"");
        let package = format!("microsoft.direct3d.d3d12.{major}.{minor}.{patch}.nupkg\"");
        assert!(text.contains(&title) && text.contains(&package), "the launcher ships another Direct3D 12 runtime");
        assert_eq!(text.matches("Direct3D 12 Agility SDK ").count(), 1);
    }

    #[test]
    fn only_another_runtime_on_windows_is_kept_apart() {
        let windows = [10, 0, 26100, 10068];
        assert_eq!(apart(Some(windows), false), Some(windows));
        assert_eq!(apart(Some([1, 621, 0, 0]), false), Some([1, 621, 0, 0]));
        assert_eq!(apart(Some([1, 620, 2, 0]), false), None);
        assert_eq!(apart(Some(windows), true), None);
        assert_eq!(apart(None, false), None);
    }

    #[test]
    fn every_part_of_the_version_is_in_the_bytes() {
        assert_eq!(bytes([1, 0x0203, 4, 5]), [1, 0, 3, 2, 4, 0, 5, 0]);
    }
}
