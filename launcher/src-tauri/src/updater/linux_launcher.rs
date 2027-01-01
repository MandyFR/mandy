//! Linux: the launcher's own update, with the game's.
//!
//! The voices of the address book, and the places of releases, agree on one thing: the SHA-256 of mandy-win64.zip. So that
//! zip says what the Linux launcher's file must be ([`SUM_ENTRY`]), and the file is as sure as the zip is, wherever it
//! comes from. A launcher that does not know that entry, on Windows too, passes over it.
//!
//! The new launcher is run once before it takes the place of this one ([`STARTS`]): one made for a newer system than this
//! would not start, and a player without a launcher cannot update either. Whatever fails here, the game's files are
//! updated all the same and this launcher goes on.

#[cfg(any(unix, test))]
use std::io::Write;
use std::{
    fs::File,
    io::Read,
    path::Path,
    process::Stdio,
};

use anyhow::{Context, Result, ensure};
#[cfg(unix)]
use tempfile::NamedTempFile;
use zip::ZipArchive;

use super::{ASSET_NAME, CHECKSUMS_NAME, Fetch, LINUX_NAME, MAX_RELEASE_MEMBER, Offer, Progress, Source, download_verified_zip_with, parse_checksum};

/// In mandy-win64.zip, a line of [`CHECKSUMS_NAME`]'s kind for [`LINUX_NAME`] (scripts/make-release.ps1, -LinuxFile).
pub(super) const SUM_ENTRY: &str = "linux/SHA256SUMS.txt";
/// The launcher in [`LINUX_NAME`] (scripts/make-release-linux.sh).
const MEMBER: &str = "mandy-linux64/Mandy";
/// What a launcher is asked with to say that it starts: it ends at once, and well.
#[cfg(unix)]
pub(crate) const STARTS: &str = "--starts";

/// What the release in `zip`, whose SHA-256 was checked, says of its Linux launcher's file. None: nothing.
pub(super) fn sum_in(zip: File) -> Result<Option<String>> {
    let mut archive = ZipArchive::new(zip).context("Opening the release")?;
    let Ok(member) = archive.by_name(SUM_ENTRY) else { return Ok(None) };
    let mut text = String::new();
    member.take(4096).read_to_string(&mut text).with_context(|| format!("Reading {CHECKSUMS_NAME} of the Linux launcher"))?;
    Ok(parse_checksum(&text, LINUX_NAME))
}

/// The Linux launcher's file of the release in `offer`: beside its zip at each of its sources.
pub(super) fn offer_of(offer: &Offer, sha256: String) -> Offer {
    beside(offer, LINUX_NAME, sha256)
}

/// Another `file` of the release in `offer`, beside its zip at each of its sources.
pub(super) fn beside(offer: &Offer, file: &'static str, sha256: String) -> Offer {
    let beside = |source: &Source| match source {
        Source::Host(host) => Some(Source::Host(*host)),
        Source::Address(address) => address.strip_suffix(ASSET_NAME).map(|folder| Source::Address(format!("{folder}{file}"))),
    };
    Offer { file, sha256, sources: offer.sources.iter().filter_map(beside).collect(), size: None, ..offer.clone() }
}

/// The new launcher's bytes, out of its file, downloaded and checked.
pub(super) fn fetch(fetch: &dyn Fetch, offer: &Offer, dir: &Path, progress: Progress<'_>) -> Result<Vec<u8>> {
    let file = download_verified_zip_with(fetch, offer, Some(dir), progress)?;
    launcher_in(file.path())
}

/// By the system's own tar: nothing else in the launcher reads one.
fn launcher_in(file: &Path) -> Result<Vec<u8>> {
    let mut tar = crate::process::command("tar")
        .arg("-xzOf")
        .arg(file)
        .arg(MEMBER)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Starting tar")?;
    let mut bytes = Vec::new();
    let read = tar.stdout.take().context("tar's output")?.take(MAX_RELEASE_MEMBER + 1).read_to_end(&mut bytes);
    let whole = bytes.len() as u64 <= MAX_RELEASE_MEMBER;
    if !whole {
        let _ = tar.kill();
    }
    let ended = tar.wait().context("Waiting for tar")?;
    read.context("Reading the new launcher")?;
    ensure!(whole && ended.success(), "{LINUX_NAME} could not be opened");
    // (An ELF program of 64 bits for x86-64.)
    ensure!(bytes.len() > 64 && bytes.starts_with(b"\x7fELF\x02") && bytes[18..20] == [0x3e, 0], "{MEMBER} is no Linux program");
    Ok(bytes)
}

/// Puts the new launcher in the place of `exe`, all of it or nothing, once it has started here.
#[cfg(unix)]
pub(super) fn put(bytes: &[u8], exe: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = exe.parent().context("The launcher's folder")?;
    let mut new = NamedTempFile::new_in(folder).with_context(|| format!("Writing in {}", folder.display()))?;
    new.write_all(bytes).context("Writing the new launcher")?;
    new.as_file().set_permissions(std::fs::Permissions::from_mode(0o755)).context("Making the new launcher a program")?;
    new.as_file().sync_all().context("Writing the new launcher")?;
    // Closed: a file still open for writing is not run.
    let new = new.into_temp_path();
    let start = || {
        crate::process::command(new.as_os_str())
            .arg(STARTS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
    let mut starts = start();
    // A program another thread was starting meanwhile holds the file as it was, open for writing, until it runs.
    for _ in 0..50 {
        if !starts.as_ref().is_err_and(|error| error.kind() == std::io::ErrorKind::ExecutableFileBusy) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        starts = start();
    }
    let starts = starts.context("Starting the new launcher")?;
    ensure!(starts.success(), "the new launcher does not start on this system ({starts})");
    new.persist(exe).with_context(|| format!("Replacing {}", exe.display()))
}

#[cfg(test)]
mod tests {
    use std::io::Seek;

    use super::*;
    use crate::updater::{Host, tests::Table};

    fn zip_with(entries: &[(&str, &str)]) -> File {
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        let mut file = zip.finish().unwrap();
        file.rewind().unwrap();
        file
    }

    /// [`LINUX_NAME`] with `program` as its launcher.
    fn tarball(dir: &Path, program: &[u8]) -> Vec<u8> {
        std::fs::create_dir_all(dir.join("mandy-linux64")).unwrap();
        std::fs::write(dir.join("mandy-linux64").join("Mandy"), program).unwrap();
        let made = crate::process::command("tar").current_dir(dir).args(["-czf", "it.tar.gz", "mandy-linux64"]).status().unwrap();
        assert!(made.success());
        std::fs::read(dir.join("it.tar.gz")).unwrap()
    }

    fn program() -> Vec<u8> {
        let mut program = b"\x7fELF\x02\x01\x01".to_vec();
        program.resize(18, 0);
        program.extend([0x3e, 0]);
        program.resize(4096, 7);
        program
    }

    fn offer(sources: Vec<Source>) -> Offer {
        Offer { file: ASSET_NAME, version: "9.0.0".into(), sha256: "00".repeat(32), sources, size: Some(5), both: true }
    }

    #[test]
    fn the_release_the_voices_agree_on_says_which_launcher_it_is() {
        let sum = "ab".repeat(32);
        assert_eq!(sum_in(zip_with(&[("leonida.exe", "x"), (SUM_ENTRY, &format!("{sum}  {LINUX_NAME}\n"))])).unwrap(), Some(sum.clone()));
        assert_eq!(sum_in(zip_with(&[("leonida.exe", "x")])).unwrap(), None, "a release before");
        assert_eq!(sum_in(zip_with(&[(SUM_ENTRY, &format!("{sum}  {ASSET_NAME}\n"))])).unwrap(), None);
        // It is no file of the game's: nobody extracts it.
        assert_eq!(super::super::allowed_release_entry(SUM_ENTRY), None);
    }

    #[test]
    fn it_is_taken_beside_the_zip_and_only_with_that_sum() {
        let dir = tempfile::tempdir().unwrap();
        let file = tarball(dir.path(), &program());
        let sum = super::super::tests::sha256(&file);
        let zip = |place: &str| format!("https://{place}.example/files/{ASSET_NAME}");
        let own = offer_of(&offer(vec![Source::Address(zip("one")), Source::Host(Host::GitHub), Source::Address("https://two.example/other".into())]), sum.clone());
        let one = format!("https://one.example/files/{LINUX_NAME}");
        assert_eq!(own.sources, [Source::Address(one), Source::Host(Host::GitHub)]);
        // On both places of releases; the first has another file.
        let own = offer_of(&offer(Host::BOTH.map(Source::Host).to_vec()), sum);
        let at = |host: Host| host.file("9.0.0", LINUX_NAME);
        let hosts = Table::new().with(&at(Host::Forge), b"another").with(&at(Host::GitHub), &file);
        assert_eq!(fetch(&hosts, &own, dir.path(), &|_, _, _, _| {}).unwrap(), program());
        let hosts = Table::new().with(&at(Host::Forge), b"another").with(&at(Host::GitHub), b"another");
        let error = format!("{:#}", fetch(&hosts, &own, dir.path(), &|_, _, _, _| {}).unwrap_err());
        assert!(error.contains(LINUX_NAME) && error.contains("SHA-256 mismatch"), "{error}");
    }

    #[test]
    fn what_is_no_linux_program_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [b"MZ".repeat(400), b"\x7fELF".to_vec()] {
            let at = dir.path().join("bad.tar.gz");
            std::fs::write(&at, tarball(dir.path(), &bad)).unwrap();
            assert!(launcher_in(&at).is_err());
        }
        std::fs::write(dir.path().join("none"), b"not a tar").unwrap();
        assert!(launcher_in(&dir.path().join("none")).is_err());
    }

    /// One that does not start here leaves the one there is; one that does takes its place, as a program.
    #[cfg(unix)]
    #[test]
    fn it_takes_the_place_of_the_old_one_once_it_starts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Mandy");
        std::fs::write(&exe, "old").unwrap();
        assert!(put(b"#!/bin/sh\nexit 1\n", &exe).unwrap_err().to_string().contains("does not start"));
        assert!(put(b"\x7fELF no program", &exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        let new = format!("#!/bin/sh\n[ \"$1\" = {STARTS} ]\n");
        put(new.as_bytes(), &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), new.as_bytes());
        assert_eq!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing is left beside it");
    }
}
