//! The room on the disk for what is made before the game: the translated shaders and one compiled pipeline a file.
//!
//! A disk that fills up in the middle cost half an hour and left the list unmade, or counted as made. The room is
//! looked at before anything is made ([`check`]), the making stops before the disk is full ([`gone`]), and either way
//! the player is told how much is missing on which drive ([`NoRoom`]). It is no failure of the PC's: nothing counts it,
//! and the first start with the room goes on from where it was.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use leonida_gpu::disk::{drive_of, free, gone, is_full};

/// A compiled pipeline on the disk: a whole list's 78,646 took 2.6 GB on an RTX 4070 (2026-12-13), and a file takes 2 KB
/// more than its bytes.
pub(crate) const PIPELINE: u64 = 38 << 10;
/// That of this PC (after the device): of the size of those there are for its card, and nothing where none is kept.
pub(crate) fn pipeline_bytes() -> u64 {
    use leonida_gpu::pipeline::precompile::{blob_bytes, blobs_folder};
    if blobs_folder() { blob_bytes().unwrap_or(PIPELINE) } else { 0 }
}
/// Of the list's 94,378: the others have no pipeline on a PC, and leave no file.
pub(crate) fn compiled_of(listed: usize) -> u64 {
    listed as u64 * 5 / 6
}
/// A translated shader: 0.81 GB for the game's 26,100.
pub(crate) const SHADER: u64 = 34 << 10;
pub(crate) const SHADERS: u64 = 26_000;
/// The book of the pipelines and of their shaders, and the notes beside it.
pub(crate) const BOOK: u64 = 300 << 20;

/// Left free past what is made, for Windows, the game's saves and the driver's own cache; less for a few pipelines.
const SPARE: u64 = 1 << 30;
const SPARE_LEAST: u64 = 64 << 20;

/// A drive without the room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoRoom {
    pub(crate) drive: String,
    /// Bytes to free on it.
    pub(crate) missing: u64,
}

impl NoRoom {
    /// The gigabytes to free, as Windows counts them, a tenth more rather than less.
    pub(crate) fn gigabytes(&self) -> String {
        format!("{:.1}", (self.missing as f64 / (1u64 << 30) as f64 * 10.0).ceil() / 10.0)
    }
}

impl fmt::Display for NoRoom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "drive {} lacks {} GB for the shaders", self.drive, self.gigabytes())
    }
}

impl std::error::Error for NoRoom {}

/// Whether there is room for `needs`: bytes to write, and the folder they go to.
pub(crate) fn check(needs: &[(&Path, u64)]) -> Result<(), NoRoom> {
    check_with(needs, free)
}

fn check_with(needs: &[(&Path, u64)], free: impl Fn(&Path) -> Option<u64>) -> Result<(), NoRoom> {
    let mut drives = BTreeMap::new();
    for &(dir, bytes) in needs {
        drives.entry(drive_of(dir)).or_insert((dir, 0)).1 += bytes;
    }
    for (drive, (dir, bytes)) in drives {
        let wanted = bytes + bytes.clamp(SPARE_LEAST, SPARE);
        // (A drive that does not say is not taken for a full one.)
        if bytes > 0
            && let Some(free) = free(dir)
            && free < wanted
        {
            return Err(NoRoom { drive, missing: wanted - free });
        }
    }
    Ok(())
}

/// [`check`], looked at again while the room grows: a new version's first start removes the translations of the one
/// before on a thread of its own.
pub(crate) fn check_settled(needs: &[(&Path, u64)]) -> Result<(), NoRoom> {
    again_while_it_grows(|| check(needs), || std::thread::sleep(std::time::Duration::from_secs(2)))
}

fn again_while_it_grows(mut look: impl FnMut() -> Result<(), NoRoom>, wait: impl Fn()) -> Result<(), NoRoom> {
    let mut least = u64::MAX;
    loop {
        match look() {
            Err(lacks) if lacks.missing < least => least = lacks.missing,
            last => return last,
        }
        wait();
    }
}

/// What to free on `dir`'s drive, where making stopped with `bytes` still to write.
pub(crate) fn stopped(dir: &Path, bytes: u64) -> NoRoom {
    check(&[(dir, bytes)]).err().unwrap_or_else(|| NoRoom { drive: drive_of(dir), missing: SPARE_LEAST })
}

/// Whether `error`, which ended the making in `dir`, comes from the want of room.
pub(crate) fn of(error: &anyhow::Error, dir: &Path) -> Option<NoRoom> {
    if let Some(no_room) = error.downcast_ref::<NoRoom>() {
        return Some(no_room.clone());
    }
    let full = error.chain().any(|cause| cause.downcast_ref::<std::io::Error>().is_some_and(is_full));
    (full || gone(dir)).then(|| stopped(dir, SPARE))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn what_is_missing_is_said_by_drive() {
        let (shaders, pipelines) = (Path::new(r"C:\cache\shaders"), Path::new(r"C:\cache\pipelines"));
        let needs = [(shaders, GB), (pipelines, 3 * GB)];
        let free = |c, d| move |dir: &Path| Some(if dir.starts_with(r"D:\") { d } else { c });
        assert_eq!(check_with(&needs, free(5 * GB, 0)), Ok(()));
        // The two on one drive count together, and a gigabyte is left to it.
        let lacks = check_with(&needs, free(5 * GB - 1, 0)).unwrap_err();
        assert_eq!(lacks, NoRoom { drive: "C:".into(), missing: 1 });
        assert_eq!(lacks.gigabytes(), "0.1");
        let lacks = check_with(&needs, free(GB, 0)).unwrap_err();
        assert_eq!(lacks.to_string(), "drive C: lacks 4.0 GB for the shaders");
        // Each on its own.
        let apart = [(shaders, GB), (Path::new(r"D:\pipelines"), 3 * GB)];
        assert_eq!(check_with(&apart, free(2 * GB, 4 * GB)), Ok(()));
        assert_eq!(check_with(&apart, free(2 * GB, 3 * GB)).unwrap_err().drive, "D:");
        // Nothing to write needs nothing, a few pipelines need little, and a drive that does not say has room.
        assert_eq!(check_with(&[(shaders, 0)], free(0, 0)), Ok(()));
        assert_eq!(check_with(&[(pipelines, 5 * PIPELINE)], free(100 << 20, 0)), Ok(()));
        assert_eq!(check_with(&needs, |_| None), Ok(()));
    }

    #[test]
    fn a_drive_that_is_being_freed_is_looked_at_again() {
        let looks = |missing: &[u64]| {
            let mut left = missing.iter();
            let look = || match left.next().expect("no more looks") {
                0 => Ok(()),
                &missing => Err(NoRoom { drive: "C:".into(), missing }),
            };
            again_while_it_grows(look, || {}).map_err(|lacks| lacks.missing)
        };
        assert_eq!(looks(&[0]), Ok(()));
        assert_eq!(looks(&[9, 9]), Err(9));
        assert_eq!(looks(&[9, 5, 0]), Ok(()));
        assert_eq!(looks(&[9, 5, 6]), Err(6));
    }

    #[test]
    fn a_full_disk_is_known_whatever_said_it() {
        let dir = std::env::temp_dir();
        let lacks = NoRoom { drive: "C:".into(), missing: 7 };
        assert_eq!(of(&anyhow::Error::new(lacks.clone()).context("before"), &dir), Some(lacks));
        let full = std::io::Error::from_raw_os_error(112);
        assert!(of(&anyhow::Error::new(full).context("writing the list"), &dir).is_some_and(|lacks| lacks.missing > 0));
        // (This PC's own drive has room: the tests are not run without.)
        assert_eq!(of(&anyhow::anyhow!("3 planned pipelines were not made"), &dir), None);
        assert_eq!(of(&anyhow::Error::new(std::io::Error::from_raw_os_error(5)), &dir), None);
    }
}
