//! What a release ships pressed with Brotli, which makes half as much of it as a zip's own Deflate: one file ([`plain`]), or a
//! folder of small files as one ([`folder`]). `launcher/scripts/pack.mjs` writes both. The usual engine (`apps/leonida`) and the
//! native one (`native/`) read them.

use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// The first bytes of a pressed file. Nothing that is shipped as it is starts so.
pub const MAGIC: &[u8; 8] = b"MANDYBR1";
/// The most one may hold: more is no file of ours.
const MOST: u64 = 512 << 20;
/// How many folders are kept of those unpacked: this release's, and the one before for who goes back to it.
const KEPT: usize = 2;

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_owned())
}

/// The bytes that were pressed, or `bytes` when they are not pressed.
pub fn plain(bytes: &[u8]) -> io::Result<Cow<'_, [u8]>> {
    let Some(pressed) = bytes.strip_prefix(MAGIC) else { return Ok(Cow::Borrowed(bytes)) };
    let mut out = Vec::new();
    brotli_decompressor::Decompressor::new(pressed, 1 << 16).take(MOST + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MOST {
        return Err(bad("more than a pressed file of ours holds"));
    }
    Ok(Cow::Owned(out))
}

/// The files of a folder in one: for each the length of its name and of its bytes (`u32`), its name with `/`, its bytes.
fn files(mut rest: &[u8]) -> io::Result<Vec<(&str, &[u8])>> {
    fn take<'a>(rest: &mut &'a [u8], of: usize) -> io::Result<&'a [u8]> {
        let (taken, after) = rest.split_at_checked(of).ok_or_else(|| bad("a file cut short"))?;
        *rest = after;
        Ok(taken)
    }
    let mut all = Vec::new();
    while !rest.is_empty() {
        let mut length = || Ok::<_, io::Error>(u32::from_le_bytes(take(&mut rest, 4)?.try_into().expect("four")) as usize);
        let (name, bytes) = (length()?, length()?);
        let name = std::str::from_utf8(take(&mut rest, name)?).map_err(|_| bad("a name that is not text"))?;
        let inside = !name.is_empty() && !name.contains(['\\', ':']) && Path::new(name).components().all(|part| matches!(part, Component::Normal(_)));
        if !inside {
            return Err(bad("a name that leads out of the folder"));
        }
        all.push((name, take(&mut rest, bytes)?));
    }
    Ok(all)
}

/// The folder that `pack` holds, unpacked under `into` at the first call and again when a file of it is not there any more.
/// Two processes may do it at once.
pub fn folder(pack: &Path, into: &Path) -> io::Result<PathBuf> {
    let packed = std::fs::read(pack)?;
    let id = blake3::hash(&packed).to_hex()[..16].to_owned();
    let (dir, list) = (into.join(&id), into.join(format!("{id}.list")));
    if whole(&dir, &list) {
        return Ok(dir);
    }
    if !packed.starts_with(MAGIC) {
        return Err(bad("not a pressed folder"));
    }
    let bytes = plain(&packed)?;
    let mut said = String::new();
    for (name, bytes) in files(&bytes)? {
        let to = dir.join(name);
        if !std::fs::metadata(&to).is_ok_and(|have| have.is_file() && have.len() == bytes.len() as u64) {
            std::fs::create_dir_all(to.parent().expect("under the folder"))?;
            put(&to, bytes)?;
        }
        said += &format!("{} {name}\n", bytes.len());
    }
    // Last, so that a folder left half done is done again.
    put(&list, said.as_bytes())?;
    forget(into, &id);
    Ok(dir)
}

/// Written beside, then renamed: nobody reads half a file.
fn put(to: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut beside = OsString::from(to);
    beside.push(format!(".{}.part", std::process::id()));
    let done = std::fs::write(&beside, bytes).and_then(|()| std::fs::rename(&beside, to));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
        // Another process may have been first, and hold it.
        if std::fs::read(to).is_ok_and(|have| have == bytes) {
            return Ok(());
        }
    }
    done
}

fn whole(dir: &Path, list: &Path) -> bool {
    let Ok(list) = std::fs::read_to_string(list) else { return false };
    let there = |line: &str| {
        let (length, name) = line.split_once(' ')?;
        Some(std::fs::metadata(dir.join(name)).ok()?.len() == length.parse::<u64>().ok()?)
    };
    !list.is_empty() && list.lines().all(|line| there(line) == Some(true))
}

/// Takes away the folders of earlier releases but the last one. What cannot be removed stays.
fn forget(into: &Path, id: &str) {
    let mut others: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(into)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "list") && e.path().file_stem().is_some_and(|name| name != id))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    others.sort();
    others.truncate(others.len().saturating_sub(KEPT - 1));
    for (_, list) in others {
        // Its list first: a folder without one is unpacked anew.
        if std::fs::remove_file(&list).is_ok() {
            let _ = std::fs::remove_dir_all(list.with_extension(""));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bytes` as Brotli has them unpressed: no compressor is needed for that.
    fn pressed(bytes: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        // A window of 64 KiB (one bit, 0), then blocks of at most 64 KiB, each: not the last (0), four digits of its length (00), length - 1 in 16 bits,
        // unpressed (1), padding to the byte.
        let (mut first, mut rest) = (true, bytes);
        while !rest.is_empty() {
            let (block, after) = rest.split_at(rest.len().min(1 << 16));
            let length = (block.len() - 1) as u32;
            let bits = (length << 3) | (1 << 19);
            let bits = if first { bits << 1 } else { bits };
            out.extend(&bits.to_le_bytes()[..3]);
            out.extend(block);
            (first, rest) = (false, after);
        }
        out.push(if first { 0b110 } else { 0b11 });
        out
    }

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, bytes) in files {
            out.extend((name.len() as u32).to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(*bytes);
        }
        out
    }

    #[test]
    fn a_file_is_read_pressed_or_not() {
        let long: Vec<u8> = (0..200_000u32).map(|n| (n * 7 % 251) as u8).collect();
        for bytes in [&b""[..], b"LNPRCP01 and more", &long] {
            assert_eq!(plain(bytes).unwrap(), bytes);
            assert_eq!(plain(&pressed(bytes)).unwrap(), bytes, "{}", bytes.len());
        }
        let cut = pressed(&long);
        assert!(plain(&cut[..cut.len() / 2]).is_err());
    }

    /// What `pack.mjs` writes of a folder of three files (its own test makes the same bytes).
    #[test]
    fn a_folder_of_the_script_is_unpacked_once_and_mended() {
        let at = tempfile::tempdir().unwrap();
        let (pack, into) = (at.path().join("all"), at.path().join("cache"));
        std::fs::write(&pack, include_bytes!("../../../launcher/scripts/pack.example.bin")).unwrap();
        let dir = folder(&pack, &into).unwrap();
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        assert_eq!((read("a.dxil"), read("raw/a.dxil"), read("raw/empty")), (b"one".to_vec(), b"one more".to_vec(), vec![]));
        // Nothing of ours among them: the folder is read whole by who asked for it.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        // The second time nothing is written; a file taken away or cut short comes back.
        let written = || std::fs::metadata(dir.join("a.dxil")).unwrap().modified().unwrap();
        let before = written();
        assert_eq!((folder(&pack, &into).unwrap(), written()), (dir.clone(), before));
        std::fs::remove_file(dir.join("raw/a.dxil")).unwrap();
        std::fs::write(dir.join("a.dxil"), b"o").unwrap();
        folder(&pack, &into).unwrap();
        assert_eq!((read("a.dxil"), read("raw/a.dxil")), (b"one".to_vec(), b"one more".to_vec()));
    }

    #[test]
    fn the_last_two_releases_are_kept() {
        let at = tempfile::tempdir().unwrap();
        let (pack, into) = (at.path().join("all"), at.path().join("cache"));
        let mut dirs = Vec::new();
        for n in [&b"1"[..], b"2", b"3"] {
            std::fs::write(&pack, pressed(&archive(&[("a", n)]))).unwrap();
            dirs.push(folder(&pack, &into).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert_eq!(dirs.iter().map(|dir| dir.is_dir()).collect::<Vec<_>>(), [false, true, true]);
    }

    #[test]
    fn a_name_that_leads_out_of_the_folder_is_refused() {
        let at = tempfile::tempdir().unwrap();
        let pack = at.path().join("all");
        for name in ["../a", "/a", "C:/a", "a\\..\\..\\b", "", "a/../../b"] {
            std::fs::write(&pack, pressed(&archive(&[(name, b"x")]))).unwrap();
            assert!(folder(&pack, &at.path().join("cache")).is_err(), "{name}");
        }
        std::fs::write(&pack, b"not pressed").unwrap();
        assert!(folder(&pack, &at.path().join("cache")).is_err());
    }
}
