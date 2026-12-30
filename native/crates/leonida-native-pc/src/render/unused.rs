//! Kept pipelines no version of this program asks for any more go (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! A new version has other programs and compiles those pipelines anew, under other names, and what the version before had made stayed in the file for
//! good: 111,000 where 99,000 were asked for, after some versions. A preparation that ends whole has asked for everything there is ([`Compiled::asked`]). So
//! behind it all else goes, but for what the version before asked for, where the drive has room: whoever goes back to that one finds it ready, as with
//! the usual engine.
use std::collections::HashSet;
use std::path::Path;

use super::ahead::replace;
use super::compiled::{Compiled, HEAD, NAMELESS, Name, name};
use crate::system::free_on_disk;

/// Whose pipelines are asked for, beside the pipelines: the last preparation's and those of the one before, that was of another version.
const FILE: &str = "asked.bin";
const TAG: &[u8; 8] = b"HPCASKD1";
/// The version before keeps its own on a drive with so much free. (The usual engine's number.)
const ROOM: u64 = 30 << 30;
/// Less than this to gain is not worth moving gigabytes for.
const LEAST: u64 = 64 << 20;

/// `LEONIDA_CACHE_CLEANUP=0`: everything stays, as with the usual engine.
pub(super) fn go() -> bool {
    std::env::var("LEONIDA_CACHE_CLEANUP").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// What a preparation was of, and the names it asked for.
#[derive(Clone, Debug, Default, PartialEq)]
struct Of {
    of: Name,
    names: Vec<Name>,
}

fn write(path: &Path, both: &[Of; 2]) -> std::io::Result<()> {
    let mut bytes = TAG.to_vec();
    for one in both {
        bytes.extend(one.of.to_le_bytes());
        bytes.extend((one.names.len() as u64).to_le_bytes());
        bytes.extend(one.names.iter().flat_map(|n| n.to_le_bytes()));
    }
    let sum = name(NAMELESS, &bytes);
    bytes.extend(sum.to_le_bytes());
    replace(path, &bytes)
}

/// None where there is no such file, or not a whole one.
fn read(path: &Path) -> Option<[Of; 2]> {
    let bytes = std::fs::read(path).ok()?;
    let (all, sum) = bytes.split_last_chunk::<16>()?;
    if name(NAMELESS, all).to_le_bytes() != *sum {
        return None;
    }
    let mut rest = all.strip_prefix(TAG)?;
    let mut one = || {
        let (of, behind) = rest.split_first_chunk::<16>()?;
        let (n, behind) = behind.split_first_chunk::<8>()?;
        let (names, behind) = behind.split_at_checked(usize::try_from(u64::from_le_bytes(*n)).ok()?.checked_mul(16)?)?;
        rest = behind;
        Some(Of { of: Name::from_le_bytes(*of), names: names.as_chunks::<16>().0.iter().map(|n| Name::from_le_bytes(*n)).collect() })
    };
    Some([one()?, one()?])
}

/// The last preparation and the one before it, once one of `of` has asked for `names`. The same version once more takes only its own place.
fn follows(was: Option<[Of; 2]>, of: Name, names: Vec<Name>) -> [Of; 2] {
    let [last, before] = was.unwrap_or_default();
    [Of { of, names }, if last.of == of { before } else { last }]
}

/// Behind a whole preparation of `of` that asked for `asked`, with the files closed: what went, in words. `head`: as [`Compiled::open`] has it.
pub(super) fn gone(folder: &Path, head: [u8; HEAD], of: Name, asked: HashSet<Name>) -> Result<Option<String>, String> {
    gone_with(folder, head, of, asked, free_on_disk(folder) >= ROOM, LEAST)
}

fn gone_with(folder: &Path, head: [u8; HEAD], of: Name, asked: HashSet<Name>, spares: bool, least: u64) -> Result<Option<String>, String> {
    let file = folder.join(FILE);
    let mut both = follows(read(&file), of, asked.into_iter().collect());
    if !spares {
        both[1] = Of::default();
    }
    write(&file, &both).map_err(|e| format!("{}: {e}", file.display()))?;
    let stays: HashSet<Name> = both.iter().flat_map(|one| one.names.iter().copied()).collect();
    let began = std::time::Instant::now();
    let (went, less) = Compiled::open(folder, head)?.keep_only(folder, &|name| stays.contains(&name), least)?;
    let said = || format!("{went} kept pipelines that no version asks for any more are deleted, {} MiB, in {:.1} s", less >> 20, began.elapsed().as_secs_f64());
    Ok((less > 0).then(said))
}

#[cfg(test)]
mod tests {
    use super::super::compiled::tests::folder;
    use super::*;

    #[test]
    fn the_version_before_keeps_its_own_where_there_is_room() {
        let at = folder("unused");
        let open = || Compiled::open(&at, [7; HEAD]).unwrap();
        let version = |of: Name, names: std::ops::Range<u128>, spares: bool| {
            let mut kept = open();
            let asked = kept.asked();
            for n in names {
                if !kept.has(n) {
                    kept.put(n, vec![n as u8; 100]);
                }
            }
            drop(kept);
            let asked = std::mem::take(&mut *asked.lock().unwrap());
            let said = gone_with(&at, [7; HEAD], of, asked, spares, 1).unwrap();
            let kept = open();
            (said.is_some(), (0..100).filter(|n| kept.has(*n)).collect::<Vec<u128>>())
        };
        let are = |names: std::ops::Range<u128>| names.collect::<Vec<_>>();
        assert_eq!(version(1, 0..10, true), (false, are(0..10)));
        assert_eq!(version(2, 5..15, true), (false, are(0..15)), "the version before stays");
        assert_eq!(version(2, 5..16, true), (false, are(0..16)), "the same one again");
        assert_eq!(version(3, 12..20, true), (true, are(5..20)), "the one before that goes");
        assert_eq!(version(2, 5..16, true), (false, are(5..20)), "and back");
        assert_eq!(version(4, 30..40, false), (true, are(30..40)), "a drive without room");
        // What is no whole file says nothing of a version before.
        std::fs::write(at.join(FILE), b"HPCASKD1 and no more of it").unwrap();
        assert_eq!(read(&at.join(FILE)), None);
        assert_eq!(version(5, 35..45, true), (true, are(35..45)));
        let _ = std::fs::remove_dir_all(&at);
    }

    #[test]
    fn what_was_asked_for_is_read_as_it_was_written() {
        let at = folder("unused-file");
        std::fs::create_dir_all(&at).unwrap();
        let both = [Of { of: 3, names: vec![1, Name::MAX, 7] }, Of { of: 9, names: Vec::new() }];
        write(&at.join(FILE), &both).unwrap();
        assert_eq!(read(&at.join(FILE)), Some(both));
        let mut bytes = std::fs::read(at.join(FILE)).unwrap();
        bytes[40] ^= 1;
        std::fs::write(at.join(FILE), &bytes).unwrap();
        assert_eq!(read(&at.join(FILE)), None);
        let _ = std::fs::remove_dir_all(&at);
    }
}
