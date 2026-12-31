use super::super::files::tests::Folder;
use super::*;

/// A packed file: its table, and behind it the blocks, each of `(its packing's number, stored bytes, parts of 4096 bytes unpacked)`.
fn packed(blocks: &[(u64, u64, u64)]) -> Vec<u8> {
    let steps = |bytes: u64| bytes.div_ceil(256);
    let mut place = steps(16 + 8 * (blocks.len() as u64 + 1) + 16);
    let (mut first, mut table) = (0, Vec::new());
    for &(kind, stored, parts) in blocks {
        table.push(place | kind << 26 | first << 30 | (steps(stored) * 256 - stored) << 52);
        place += steps(stored);
        first += parts;
    }
    table.push(place | first << 30);
    let mut all = b"RDS5".to_vec();
    all.extend((table.len() as u32).to_le_bytes());
    all.extend((first * 4096).to_le_bytes());
    all.extend(table.iter().flat_map(|word| word.to_le_bytes()));
    all.resize(place as usize * 256, 0x5A);
    all
}

fn made(name: &str) -> Folder {
    let folder = Folder::new(name);
    for (at, blocks) in [
        (r"data\ttdb\maps\TTDB_Maps_0_7.ttpf", &[(0, 4096, 1), (1, 1000, 2), (8, 700, 3), (7, 512, 1)][..]),
        (r"pack\story000\data\ttdb\vfx.ttpf", &[(3, 300, 1)]),
        (r"pack\story000\data\ttdb\vfx.txt", &[(3, 300, 1)]),
    ] {
        let path = folder.0.join(at);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, packed(blocks)).unwrap();
    }
    folder
}

/// As the engine spells them: the names are part of the keys.
#[test]
fn the_files_are_named_as_the_engine_names_them() {
    let folder = made("textures-names");
    let names: Vec<_> = files_of(&folder.0).into_iter().map(|(_, name)| name).collect();
    assert_eq!(names, [r"g:\.\data\ttdb\maps\ttdb_maps_0_7.ttpf", r"g:\pack\story000\data\ttdb\vfx.ttpf"]);
}

/// The place, the lengths and the packing are those a read of play's has.
#[test]
fn each_block_that_is_kept_is_what_play_reads() {
    let folder = made("textures-blocks");
    let (path, name) = files_of(&folder.0).remove(0);
    let file = open(&path, &name).unwrap();
    assert_eq!(ones(&file, true).map(|one| (one.stored, one.bytes, one.format)).collect::<Vec<_>>(), [(1000, 8192, 1), (700, 12288, STREAM), (512, 4096, 7)]);
    let ones: Vec<_> = ones(&file, false).collect();
    assert_eq!(ones.iter().map(|one| (one.stored, one.bytes, one.format)).collect::<Vec<_>>(), [(1000, 8192, 1), (512, 4096, 7)]);
    for (one, first) in ones.iter().zip([4096, 4096 * 6]) {
        let [read] = file.reads(first, 0x1000, u64::from(one.bytes)).unwrap()[..] else { panic!("one read") };
        let super::super::reads::Source::File(from, at) = read.from else { panic!("from the file") };
        assert_eq!((at, read.stored, read.bytes, read.packing), (one.at, one.stored, one.bytes, Packing::Blocks(one.format)));
        assert_eq!(Key::new(from, at, read.stored, read.bytes, one.format), one.key);
    }
}

/// What cannot be unpacked is counted and not kept, and every one is looked at once.
#[test]
fn what_cannot_be_unpacked_is_not_kept() {
    let (folder, kept) = (made("textures-game"), Folder::new("textures-kept"));
    let go = |only, stop| prepare_textures(&folder.0, &kept.0, 1 << 20, only, false, &AtomicBool::new(stop), &|_| {});
    let all = Prepared { done: 3, of: 3, bytes: 16384, of_bytes: 16384, failed: 3 };
    assert_eq!(go(None, false), Ok(all));
    assert_eq!(go(Some("VFX"), false), Ok(Prepared { done: 1, of: 1, bytes: 4096, of_bytes: 4096, failed: 1 }));
    assert_eq!(go(None, true), Ok(Prepared { of: 3, of_bytes: 16384, ..Prepared::default() }), "told to stop");
    assert!(go(Some("nowhere"), false).is_err());
    assert_eq!(std::fs::metadata(kept.0.join("index.bin")).unwrap().len(), 48, "nothing but how it begins");
}
