//! What the module's head guarantees, one path at a time, and then all of them at random against a model of the promise.

use std::collections::BTreeMap;
use std::os::windows::fs::OpenOptionsExt as _;

use super::*;

const NOW: Duration = Duration::ZERO;

fn hold(file: PathBuf, share: u32) -> std::fs::File {
    std::fs::File::options().read(true).share_mode(share).open(file).unwrap()
}

/// The folder, which another program has to itself: what is in it cannot be listed.
fn hold_folder(dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::options().access_mode(1).share_mode(0).custom_flags(0x0200_0000).open(dir)
}

/// Saves these blobs of `slot`, or takes them away, as the title does.
fn save_blobs(saves: &Saves, blobs: &[(&str, Option<&str>)], patience: Duration) -> HRESULT {
    let changes = blobs.iter().map(|(name, data)| ((*name).to_owned(), data.map(|data| data.as_bytes().to_vec()))).collect();
    Update { changes, ..update_of(&saves.root, "slot", &[]) }.submit_at(&saves_lock(), patience)
}

/// All that the title reads of `slot`.
fn blobs_of(saves: &Saves) -> Vec<String> {
    let blobs = read(&Container { dir: saves.dir("slot"), name: "slot".into() }, None).unwrap();
    blobs.into_iter().map(|(name, data)| format!("{name}: {}", String::from_utf8(data).unwrap())).collect()
}

/// Gives a file another date, and leaves what is in it.
fn date(file: &Path) {
    let date = std::time::SystemTime::now() - Duration::from_secs(120);
    let file = std::fs::File::options().write(true).open(file).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(date)).unwrap();
}

/// The names in the container's folder, `.old` for whichever took the place of one.
fn names_in(saves: &Saves, name: &str) -> Vec<String> {
    let dir = std::fs::read_dir(saves.dir(name)).into_iter().flatten().flatten();
    let short = |name: String| name.split_once(OLD).map(|(version, _)| format!("{version}.old")).unwrap_or(name);
    let mut names: Vec<_> = dir.map(|e| short(e.file_name().to_string_lossy().into_owned())).collect();
    names.sort();
    names
}

fn put(saves: &Saves, name: &str, number: u64, data: &[u8]) {
    commit(&saves.dir(name), number, name, "", &[("a", Source::Data(data))]).unwrap();
}

/// The folder of the one before the newest.
fn kept(saves: &Saves, name: &str, number: u64) -> PathBuf {
    let all = find(&saves.dir(name)).unwrap().versions;
    all.into_iter().find(|v| v.number == number && v.next.is_some()).unwrap().dir
}

/// The folder has been there for two minutes, and nothing came into it since.
fn was_made_long_ago(dir: &Path) {
    use std::os::windows::fs::FileTimesExt as _;
    let made = std::time::SystemTime::now() - Duration::from_secs(120);
    // (To write its times, and as a folder.)
    let dir = std::fs::File::options().access_mode(0x100).custom_flags(0x0200_0000).open(dir).unwrap();
    dir.set_times(std::fs::FileTimes::new().set_created(made).set_modified(made)).unwrap();
}

/// What the player was told is kept, since the last time, by the names of the folders.
fn told_aside() -> Vec<String> {
    TOLD_ASIDE.take().iter().map(|at| at.file_name().unwrap().to_string_lossy().into_owned()).collect()
}

/// A save as another build's, whole and not to be read by this one.
fn put_another_builds(saves: &Saves, name: &str, number: u64) {
    let version = saves.dir(name).join(format!("v{number}"));
    std::fs::create_dir_all(&version).unwrap();
    let theirs = [0xFF_u8; 40];
    for (file, data) in [(MANIFEST, &theirs[..]), (MANIFEST_HASH, &fnv1a(&theirs).to_le_bytes()), ("0", b"theirs")] {
        std::fs::write(version.join(file), data).unwrap();
    }
}

/// Whoever opens the new save's files, and however: the save is made, on the title's own thread, without a wait. What could
/// not be removed for it goes with a later save.
#[test]
fn a_new_save_that_is_held_is_made_however_it_is_held() {
    let saves = Saves::new("held-how");
    for (nth, share) in [7, 1, 0].into_iter().enumerate() {
        let name = format!("slot{share}");
        assert_eq!(saves.save_with(&name, b"first", NOW), S_OK);
        let dir = saves.dir(&name);
        let mut held = Vec::new();
        let blobs = [("a", Source::Data(b"second")), ("b", Source::Data(b"more"))];
        let made = make(&dir, 2, &name, "", &blobs, |from, to| {
            held = [MANIFEST, "0", "1"].map(|file| hold(from.join(file), share)).into();
            std::fs::rename(from, to)
        });
        let made = made.unwrap();
        let first = [(dir.join("v1"), files_in(&dir.join("v1")).unwrap())];
        assert_eq!((&made.dir, &made.blobs), (&dir.join("v2"), &vec![("a".into(), 6), ("b".into(), 4)]), "share {share}");
        Told::now().wrote(&dir, Known { own: Some(made), replaced: first.into(), ..Known::default() });
        // (What is deleted while it is open and shared for that is gone at once.)
        assert_eq!(dir.join("v2.new").exists(), share != 7, "{nth}");
        drop(held);
        assert_eq!(saves.read(&name), Ok(b"second".to_vec()));
        assert_eq!(saves.save_with(&name, b"third", NOW), S_OK);
        assert_eq!((names_in(&saves, &name), saves.read(&name)), (vec!["v2.old".into(), "v3".into()], Ok(b"third".to_vec())));
    }
    saves.end();
}

/// Nothing but the manifest makes a folder a version: a game that ends in the middle of [`publish`] leaves the save before.
#[test]
fn half_a_new_save_in_its_place_is_none() {
    let saves = Saves::new("half");
    assert_eq!(saves.save_with("slot", b"first", NOW), S_OK);
    let half = saves.dir("slot").join("v2");
    std::fs::create_dir(&half).unwrap();
    std::fs::write(half.join("0"), b"second").unwrap();
    std::fs::write(half.join(BLOB_COUNT), 1_u32.to_le_bytes()).unwrap();
    assert_eq!(saves.read("slot"), Ok(b"first".to_vec()));
    assert_eq!((saves.save_with("slot", b"third", NOW), saves.read("slot")), (S_OK, Ok(b"third".to_vec())));
    assert_eq!(names_in(&saves, "slot"), ["v1.old", "v2", "v3"], "it may be a save being put there: it stays for now");
    saves.end();
}

/// An antivirus looked at the new save, was in no hurry, and took a file of it away once the save before was gone: there was
/// none left. The one before stays until the next save, and is the save then.
#[test]
fn a_save_that_is_damaged_later_leaves_the_one_before() {
    let saves = Saves::new("before");
    for data in [b"first", b"secnd", b"third"] {
        assert_eq!(saves.save_with("slot", data, NOW), S_OK);
    }
    assert_eq!(names_in(&saves, "slot"), ["v2.old", "v3"]);
    std::fs::remove_file(saves.dir("slot").join("v3").join("0")).unwrap();
    assert_eq!(saves.read("slot"), Ok(b"secnd".to_vec()));
    assert_eq!((saves.shown(None), saves.shown(Some("slot"))), (vec!["slot".to_owned()], vec!["slot".to_owned()]));
    // The game goes on from it, and it stays the one before until there is a newer one that is whole.
    was_made_long_ago(&saves.dir("slot").join("v3"));
    assert_eq!((saves.save_with("slot", b"forth", NOW), saves.read("slot")), (S_OK, Ok(b"forth".to_vec())));
    assert_eq!(names_in(&saves, "slot"), ["v2.old", "v4"]);
    assert_eq!(told_aside().len(), 1, "of the damaged one");
    assert_eq!(saves.save_with("slot", b"fifth", NOW), S_OK);
    assert_eq!(names_in(&saves, "slot"), ["v4.old", "v5"]);
    saves.end();
}

/// What could not be put away for being held goes with the next save, and is not taken for somebody else's.
#[test]
fn the_titles_own_that_is_held_goes_with_a_later_save() {
    let saves = Saves::new("own-held");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    let held = hold(saves.dir("slot").join("v2").join(MANIFEST), 0);
    assert_eq!(saves.save_with("slot", b"third", NOW), S_OK, "its files are known, held or not");
    assert_eq!(names_in(&saves, "slot"), ["v1.old", "v2", "v3"]);
    assert_eq!(saves.save_with("slot", b"forth", NOW), S_OK);
    assert_eq!(names_in(&saves, "slot"), ["v2", "v3.old", "v4"]);
    drop(held);
    assert_eq!(saves.save_with("slot", b"fifth", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len(), told_aside().len()), (vec!["v4.old".into(), "v5".into()], 0, 0));
    saves.end();
}

/// A synchronised folder brings a save of a lower number than the game has by then, or the game was closed as it did.
#[test]
fn an_older_number_that_is_not_the_games_own_is_kept() {
    let saves = Saves::new("lower");
    assert!(saves.shown(None).is_empty());
    assert_eq!([b"first", b"secnd", b"third"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 3]);
    // In the game: one arrives under the game's own.
    std::fs::remove_dir_all(kept(&saves, "slot", 2)).unwrap();
    put(&saves, "slot", 2, b"a long game");
    assert_eq!(saves.shown(None), ["slot"]);
    assert_eq!(saves.read("slot"), Ok(b"third".to_vec()));
    assert_eq!(names_in(&saves, "slot"), ["v2", "v3"], "asking changes nothing");
    assert_eq!(saves.save_with("slot", b"forth", NOW), S_OK);
    assert_eq!(saves.aside().iter().map(|(_, blob)| &blob[..]).collect::<Vec<_>>(), [b"a long game"]);
    assert_eq!(told_aside().len(), 1);
    // Before the game: it was there first, and is not what the game shows.
    put(&saves, "slot", 1, b"another long game");
    Told::forget(&saves.root);
    assert_eq!((saves.shown(None), saves.read("slot")), (vec!["slot".to_owned()], Ok(b"forth".to_vec())));
    assert_eq!((saves.save_with("slot", b"fifth", NOW), saves.aside().len()), (S_OK, 2));
    saves.end();
}

/// One that was hidden for being held is held still as the new game saves: it is set aside under its second name, and what is
/// left of it in the container goes later.
#[test]
fn a_hidden_save_is_set_aside_while_it_is_held() {
    let saves = Saves::new("aside-held");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    let newest = saves.dir("slot").join("v2");
    let held = [newest.join(MANIFEST), newest.join("0"), kept(&saves, "slot", 1).join("0")].map(|file| hold(file, 0));
    assert!(saves.shown(None).is_empty());
    assert_eq!(saves.save_with("slot", b"new game", NOW), S_OK);
    let to = saves.title.join(ASIDE).join(format!("{}.0", saves.dir("slot").file_name().unwrap().to_string_lossy()));
    assert_eq!((names_in(&saves, "slot").len(), told_aside().len()), (3, 1));
    drop(held);
    assert_eq!(["v2", "v1"].map(|v| std::fs::read(to.join(v).join("0")).unwrap()), [b"secnd", b"first"]);
    assert_eq!(saves.save_with("slot", b"next", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len()), (vec!["v3.old".into(), "v4".into()], 1));
    saves.end();
}

/// A slow drive or a big folder: a save comes file by file for more than a minute, and what is there of it is held as the game
/// saves. It is set aside under second names, and its folder noted as one that may go; the rest arrives after that.
#[test]
fn a_save_that_ends_arriving_after_it_was_set_aside_is_not_deleted() {
    let saves = Saves::new("arrives-late");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    put(&saves, "slot", 37, b"a long game");
    let there = saves.dir("slot").join("v37");
    let manifest = std::fs::read(there.join(MANIFEST)).unwrap();
    std::fs::remove_file(there.join(MANIFEST)).unwrap();
    was_made_long_ago(&there);
    let held = hold(there.join("0"), 0);
    assert_eq!(saves.save_with("slot", b"next", NOW), S_OK);
    drop(held);
    // Its last file comes: it is whole, where who brings it has put it.
    std::fs::write(there.join(MANIFEST), &manifest).unwrap();
    assert_eq!(saves.save_with("slot", b"last", NOW), S_OK);
    let aside = saves.title.join(ASIDE);
    let mut left = vec![there, aside];
    let mut is_whole = false;
    while let Some(dir) = left.pop() {
        let has = |file: &str, data: &[u8]| std::fs::read(dir.join(file)).is_ok_and(|there| there == data);
        is_whole |= has(MANIFEST, &manifest) && has("0", b"a long game");
        left.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|path| path.is_dir()));
    }
    assert!(is_whole, "it was whole on the disk, and is nowhere any more");
    saves.end();
}

/// A synchronised folder brings another PC's game: its newest is not all there yet, the one before it is, under the name that
/// this build gives.
#[test]
fn another_pcs_save_before_the_newest_is_not_taken_for_our_own() {
    let saves = Saves::new("other-old");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    let dir = saves.dir("slot");
    put(&saves, "slot", 7, b"a long game");
    put(&saves, "slot", 8, b"a longer game");
    let before = current(&dir).unwrap().map(|v8| format!("v7{OLD}{:016x}", v8.id)).unwrap();
    std::fs::rename(dir.join("v7"), dir.join(&before)).unwrap();
    std::fs::remove_file(dir.join("v8").join(MANIFEST)).unwrap();
    assert_eq!(saves.save_with("slot", b"third", NOW), S_OK);
    let is_there = dir.join(before).join("0").is_file();
    let is_aside = saves.aside().iter().any(|(_, blob)| blob == b"a long game");
    assert!(is_there || is_aside, "the only whole save of the other PC is gone: {:?}", names_in(&saves, "slot"));
    saves.end();
}

/// The same, brought while the game was closed: only the one before the game's own goes, whatever the numbers.
#[test]
fn after_a_new_start_the_one_before_our_own_is_known_from_another_pcs() {
    let saves = Saves::new("other-old-closed");
    assert_eq!(saves.save_with("slot", b"first", NOW), S_OK);
    put(&saves, "slot", 7, b"a long game");
    assert_eq!(saves.save_with("slot", b"secnd", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len()), (vec!["v1.old".into(), "v8".into()], 1));
    let dir = saves.dir("slot");
    put(&saves, "slot", 6, b"another long game");
    std::fs::rename(dir.join("v6"), dir.join(format!("v6{OLD}{:016x}", 7))).unwrap();
    Told::forget(&saves.root);
    told_aside();
    assert_eq!(saves.read("slot"), Ok(b"secnd".to_vec()));
    assert_eq!(saves.save_with("slot", b"third", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), told_aside().len()), (vec!["v8.old".into(), "v9".into()], 1));
    assert_eq!(saves.aside().into_iter().map(|(_, blob)| blob).collect::<Vec<_>>(), [&b"a long game"[..], b"another long game"]);
    saves.end();
}

/// A title that saves without having asked goes on from what is there, with the one before it: nobody is told of anything.
#[test]
fn a_save_without_a_question_before_it_sets_nothing_aside() {
    let saves = Saves::new("blind");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    Told::forget(&saves.root);
    assert_eq!(saves.save_with("slot", b"third", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len(), told_aside().len()), (vec!["v2.old".into(), "v3".into()], 0, 0));
    saves.end();
}

/// Who synchronises the folder writes over a file of the title's own version: what is there is not the title's any more.
#[test]
fn our_own_version_that_another_pc_writes_over_is_kept() {
    let saves = Saves::new("over");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    write_over(&saves.dir("slot").join("v2").join("0"), b"their");
    assert_eq!([b"third", b"forth", b"fifth"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 3]);
    let there = saves.title.join(ASIDE).join(format!("{}.0", saves.dir("slot").file_name().unwrap().to_string_lossy()));
    assert_eq!(std::fs::read(there.join("v2").join("0")).unwrap(), b"their");
    assert_eq!((names_in(&saves, "slot"), saves.read("slot")), (vec!["v4.old".into(), "v5".into()], Ok(b"fifth".to_vec())));
    saves.end();
}

/// A program that synchronises the folder makes a file of its own beside the save's, and takes it away: the save is there all
/// along, and the title is never told that there is none.
#[test]
fn a_file_that_comes_and_goes_beside_a_save_does_not_hide_it() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let saves = Saves::new("comes-and-goes");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    let (dir, is_over) = (saves.dir("slot"), AtomicBool::new(false));
    let passing = dir.join("v1").join("~0.tmp");
    let hidden = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(Relaxed) {
                let _ = std::fs::write(&passing, b"theirs");
                let _ = std::fs::remove_file(&passing);
            }
        });
        let hidden = (0..2000).filter(|_| matches!(current_named(&dir, "slot"), Ok(None))).count();
        is_over.store(true, Relaxed);
        hidden
    });
    assert_eq!(hidden, 0, "times out of 2000 that the save was said not to be there");
    saves.end();
}

/// Another PC's save lies above the game's own, and the host does not say what the game's own holds. The blobs that an
/// update does not have were taken from the other one: two games in one save.
#[test]
fn an_update_never_has_a_blob_of_another_game() {
    let saves = Saves::new("two-in-one");
    let dir = saves.dir("slot");
    let theirs = |number: u64| {
        let blobs = ["a", "b", "c"].map(|name| (name, Source::Data(b"theirs")));
        commit(&dir, number, "slot", "", &blobs).unwrap();
    };
    // What the game wrote is known, whatever becomes of the files.
    assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    theirs(9);
    let held = hold_folder(&dir.join("v1")).unwrap();
    assert_eq!(save_blobs(&saves, &[("a", Some("two"))], NOW), S_OK);
    assert_eq!(names_in(&saves, "slot"), ["v1", "v10"], "what cannot be looked at stays");
    drop(held);
    std::fs::remove_dir_all(dir.join("v10")).unwrap();
    theirs(19);
    assert_eq!(save_blobs(&saves, &[("a", Some("three"))], NOW), S_OK);
    assert_eq!((blobs_of(&saves), names_in(&saves, "slot")), (vec!["a: three".into(), "b: one".into()], vec!["v20".into()]));
    // What it was only told of is read then, once the host says that it is as it was.
    Told::forget(&saves.root);
    assert_eq!(saves.shown(None), ["slot"]);
    theirs(29);
    let held = hold_folder(&dir.join("v20")).unwrap();
    assert_eq!(save_blobs(&saves, &[("a", Some("four"))], NOW), NO_ACCESS);
    assert_eq!(names_in(&saves, "slot"), ["v20", "v29"]);
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
    });
    assert_eq!(save_blobs(&saves, &[("a", Some("four"))], Duration::from_secs(20)), S_OK);
    other.join().unwrap();
    assert_eq!((blobs_of(&saves), names_in(&saves, "slot")), (vec!["a: four".into(), "b: one".into()], vec!["v20.old".into(), "v30".into()]));
    // Written over since, or gone: one that has not all of it is refused, and one that has needs nothing.
    Told::forget(&saves.root);
    assert_eq!(saves.shown(None), ["slot"]);
    std::fs::write(dir.join("v30").join("1"), b"two").unwrap();
    assert_eq!(save_blobs(&saves, &[("a", Some("five"))], NOW), NO_ACCESS);
    std::fs::remove_dir_all(dir.join("v30")).unwrap();
    theirs(39);
    assert_eq!(save_blobs(&saves, &[("a", Some("five"))], NOW), NO_ACCESS);
    assert_eq!(names_in(&saves, "slot"), ["v20.old", "v39"]);
    assert_eq!(save_blobs(&saves, &[("a", Some("five")), ("b", Some("five"))], NOW), S_OK);
    assert_eq!(blobs_of(&saves), ["a: five", "b: five"]);
    let aside: Vec<_> = std::fs::read_dir(saves.title.join(ASIDE)).unwrap().map(|e| e.unwrap().path()).collect();
    for theirs in ["v9", "v19", "v29", "v39"] {
        assert!(aside.iter().any(|to| to.join(theirs).join("2").is_file()), "{theirs}");
    }
    saves.end();
}

/// The game's own version is there, whole, with another date on one of its files (a program that synchronises or restores the
/// folder): an update of one blob never takes the other one from the version before, which the game has gone past.
#[test]
fn an_update_never_goes_back_to_a_blob_of_the_version_before() {
    let saves = Saves::new("dates");
    let dir = saves.dir("slot");
    let save = |blobs: &[(&str, Option<&str>)]| {
        let changes = blobs.iter().map(|(name, data)| ((*name).to_owned(), data.map(|data| data.as_bytes().to_vec()))).collect();
        Update { changes, ..update_of(&saves.root, "slot", &[]) }.submit_at(&saves_lock(), NOW)
    };
    let there = || {
        let blobs = read(&Container { dir: dir.clone(), name: "slot".into() }, None).unwrap();
        blobs.into_iter().map(|(name, data)| format!("{name}: {}", String::from_utf8(data).unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(save(&[("a", Some("one")), ("b", Some("one"))]), S_OK);
    assert_eq!(save(&[("a", Some("two")), ("b", Some("two"))]), S_OK);
    let date = std::time::SystemTime::now() - Duration::from_secs(120);
    let file = std::fs::File::options().write(true).open(dir.join("v2").join("0")).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(date)).unwrap();
    drop(file);
    let is_made = save(&[("a", Some("three"))]) == S_OK;
    assert!(!is_made || there() == ["a: three", "b: two"], "made of two versions: {:?}", there());
    saves.end();
}

/// The game's own version is gone, and in it the game had deleted a blob: a whole update does not bring that blob back from
/// the version before.
#[test]
fn a_blob_that_the_game_deleted_does_not_come_back() {
    let saves = Saves::new("deleted-blob");
    let dir = saves.dir("slot");
    let save = |blobs: &[(&str, Option<&str>)]| {
        let changes = blobs.iter().map(|(name, data)| ((*name).to_owned(), data.map(|data| data.as_bytes().to_vec()))).collect();
        Update { changes, ..update_of(&saves.root, "slot", &[]) }.submit_at(&saves_lock(), NOW)
    };
    assert_eq!(save(&[("a", Some("one")), ("b", Some("one")), ("c", Some("one"))]), S_OK);
    assert_eq!(save(&[("c", None)]), S_OK);
    std::fs::remove_dir_all(dir.join("v2")).unwrap();
    assert_eq!(save(&[("a", Some("two")), ("b", Some("two"))]), S_OK);
    let blobs = read(&Container { dir: dir.clone(), name: "slot".into() }, None).unwrap();
    assert_eq!(blobs.into_iter().map(|(name, _)| name).collect::<Vec<_>>(), ["a", "b"]);
    saves.end();
}

/// The title asks how much there is of another PC's save, and is given none of it: its game goes on from what it had.
#[test]
fn a_question_for_the_size_is_no_reading() {
    let saves = Saves::new("size");
    let dir = saves.dir("slot");
    assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    commit(&dir, 9, "slot", "", &["a", "b"].map(|name| (name, Source::Data(b"theirs")))).unwrap();
    let c = Container { dir, name: "slot".into() };
    let this = std::ptr::null();
    let mut count = 0;
    let ask = |out: *mut u8, size: usize, count: &mut u32| read_blobs(this, &c, std::ptr::null(), count, size, out);
    assert_eq!(ask(std::ptr::null_mut(), 0, &mut count), BUFFER_TOO_SMALL);
    assert_eq!(save_blobs(&saves, &[("a", Some("two"))], NOW), S_OK);
    assert_eq!(blobs_of(&saves), ["a: two", "b: one"]);
    // Given it, it goes on from that one.
    commit(&c.dir, 19, "slot", "", &["a", "b"].map(|name| (name, Source::Data(b"theirs")))).unwrap();
    let mut out = vec![0_u8; 4096];
    assert_eq!((ask(out.as_mut_ptr(), out.len(), &mut count), count), (S_OK, 2));
    assert_eq!(save_blobs(&saves, &[("a", Some("three"))], NOW), S_OK);
    assert_eq!(blobs_of(&saves), ["a: three", "b: theirs"]);
    saves.end();
}

/// The title reads one blob of another PC's save, and saves that one: the other one was taken from there, unread.
#[test]
fn a_blob_read_alone_does_not_bring_the_rest_of_another_version() {
    let saves = Saves::new("read-alone");
    let dir = saves.dir("slot");
    assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    commit(&dir, 9, "slot", "", &["a", "b"].map(|name| (name, Source::Data(b"theirs")))).unwrap();
    let c = Container { dir, name: "slot".into() };
    assert_eq!(read(&c, Some(vec!["a".into()])).unwrap(), [("a".to_owned(), b"theirs".to_vec())]);
    let is_made = save_blobs(&saves, &[("a", Some("two"))], NOW) == S_OK;
    assert!(!is_made || blobs_of(&saves) == ["a: two", "b: one"], "the title never saw it: {:?}", blobs_of(&saves));
    saves.end();
}

/// Of two versions the title knows a part each. Which of them its game goes on from is not to be told, by what it read or by
/// what it saves: a save of all is made, and one of a part once it has read the rest, or where the rest is the same.
#[test]
fn a_title_that_knows_a_part_of_two_versions_saves_all_or_nothing() {
    let saves = Saves::new("two-parts");
    let dir = saves.dir("slot");
    let theirs = |number: u64, blobs: &[(&str, &str)]| {
        let blobs: Vec<_> = blobs.iter().map(|(name, data)| (*name, Source::Data(data.as_bytes()))).collect();
        commit(&dir, number, "slot", "", &blobs).unwrap();
    };
    let look = |names: &[&str]| {
        let names = names.iter().map(|name| (*name).to_owned()).collect();
        read(&Container { dir: dir.clone(), name: "slot".into() }, Some(names)).map(|blobs| blobs.len())
    };
    let begin = || assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    // It looks at one blob, and saves the one or the other.
    begin();
    theirs(9, &[("a", "theirs"), ("b", "theirs")]);
    assert_eq!(look(&["a"]), Ok(1));
    assert_eq!(save_blobs(&saves, &[("a", Some("two"))], NOW), NO_ACCESS);
    assert_eq!(save_blobs(&saves, &[("b", Some("two"))], NOW), NO_ACCESS);
    assert_eq!(names_in(&saves, "slot"), ["v1", "v9"]);
    // All of it is a save of its own.
    begin();
    assert_eq!((blobs_of(&saves), names_in(&saves, "slot")), (vec!["a: one".into(), "b: one".into()], vec!["v10".into()]));
    // It reads the rest as well: that is the one it goes on from. What it never knew of is that one's too, and what that one
    // has not is not in it.
    begin();
    assert_eq!(save_blobs(&saves, &[("d", Some("one"))], NOW), S_OK);
    theirs(19, &[("a", "theirs"), ("b", "theirs"), ("c", "theirs")]);
    assert_eq!((look(&["b"]), save_blobs(&saves, &[("a", Some("two"))], NOW)), (Ok(1), NO_ACCESS));
    assert_eq!((look(&["a"]), save_blobs(&saves, &[("a", Some("two"))], NOW)), (Ok(1), S_OK));
    assert_eq!(blobs_of(&saves), ["a: two", "b: theirs", "c: theirs"]);
    // All that this one has is the blob that it reads: what it knew of the other is in the version set aside.
    begin();
    theirs(24, &[("a", "theirs")]);
    let aside = saves.aside().len();
    assert_eq!((look(&["a"]), save_blobs(&saves, &[("a", Some("two"))], NOW)), (Ok(1), S_OK));
    assert_eq!((blobs_of(&saves), saves.aside().len()), (vec!["a: two".to_owned()], aside + 1));
    // The rest is the same in both.
    begin();
    theirs(29, &[("a", "theirs"), ("b", "one")]);
    assert_eq!((look(&["a"]), save_blobs(&saves, &[("a", Some("two"))], NOW)), (Ok(1), S_OK));
    assert_eq!(blobs_of(&saves), ["a: two", "b: one"]);
    // Over three versions, and one between that has none of it.
    theirs(39, &[("a", "theirs")]);
    assert_eq!(look(&["a"]), Ok(1));
    theirs(49, &[("a", "others"), ("b", "others")]);
    assert_eq!((look(&["a"]), save_blobs(&saves, &[("a", Some("three"))], NOW)), (Ok(1), NO_ACCESS));
    saves.end();
}

/// The game's own is known by what is in it: with every date changed it is saved over as ever, and lost it leaves the one
/// before in its place. Nobody is told of anything, and what the game wrote last is in the next save either way.
#[test]
fn our_own_with_other_dates_or_lost_makes_no_difference() {
    let saves = Saves::new("dates-all");
    let dir = saves.dir("slot");
    assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    assert_eq!(save_blobs(&saves, &[("a", Some("two")), ("b", Some("two"))], NOW), S_OK);
    for file in ["0", "1", MANIFEST, MANIFEST_HASH, BLOB_COUNT] {
        date(&dir.join("v2").join(file));
    }
    assert_eq!(save_blobs(&saves, &[("a", Some("three"))], NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), blobs_of(&saves)), (vec!["v2.old".into(), "v3".into()], vec!["a: three".into(), "b: two".into()]));
    std::fs::remove_dir_all(dir.join("v3")).unwrap();
    assert_eq!(save_blobs(&saves, &[("b", Some("four"))], NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), blobs_of(&saves)), (vec!["v2.old".into(), "v3".into()], vec!["a: three".into(), "b: four".into()]));
    assert_eq!(save_blobs(&saves, &[("b", Some("five"))], NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len(), told_aside().len()), (vec!["v3.old".into(), "v4".into()], 0, 0));
    saves.end();
}

/// What another program writes into one version stays in it: the next save has its own files, and so has what is set aside
/// while it is held.
#[test]
fn no_two_versions_share_a_file() {
    let saves = Saves::new("own-files");
    let dir = saves.dir("slot");
    assert_eq!(save_blobs(&saves, &[("a", Some("one")), ("b", Some("one"))], NOW), S_OK);
    assert_eq!(save_blobs(&saves, &[("a", Some("two"))], NOW), S_OK);
    std::fs::write(kept(&saves, "slot", 1).join("1"), b"theirs").unwrap();
    assert_eq!(blobs_of(&saves), ["a: two", "b: one"]);
    put(&saves, "slot", 9, b"a long game");
    let held = hold(dir.join("v9").join("0"), 7);
    assert_eq!(save_blobs(&saves, &[("a", Some("three"))], NOW), S_OK);
    std::fs::write(dir.join("v9").join("0"), b"written over").unwrap();
    drop(held);
    let aside = saves.title.join(ASIDE).join(format!("{}.0", dir.file_name().unwrap().to_string_lossy()));
    assert_eq!(std::fs::read(aside.join("v9").join("0")).unwrap(), b"a long game");
    // (Neither is the one before deleted with what is written into it.)
    assert_eq!(std::fs::read(aside.join("v1").join("1")).unwrap(), b"theirs");
    saves.end();
}

/// A version that is held for good and has something of others in it was set aside again at every save, and said each time.
#[test]
fn what_is_held_for_good_is_set_aside_once() {
    let saves = Saves::new("held-for-good");
    let dir = saves.dir("slot");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    put(&saves, "slot", 9, b"a long game");
    std::fs::write(dir.join("v9").join("0-OTHER-PC"), b"theirs").unwrap();
    std::fs::create_dir(dir.join("v9").join("folder")).unwrap();
    std::fs::write(dir.join("v9").join("folder").join("file"), b"theirs").unwrap();
    let held = hold(dir.join("v9").join("0"), 7);
    for data in [b"first", b"secnd", b"third"] {
        assert_eq!(saves.save_with("slot", data, NOW), S_OK);
    }
    assert_eq!((names_in(&saves, "slot"), saves.aside().len(), told_aside().len()), (vec!["v11.old".into(), "v12".into(), "v9".into()], 1, 1));
    let aside = saves.title.join(ASIDE).join(format!("{}.0", dir.file_name().unwrap().to_string_lossy())).join("v9");
    assert_eq!(std::fs::read(aside.join("0-OTHER-PC")).unwrap(), b"theirs");
    assert_eq!(std::fs::read(aside.join("folder").join("file")).unwrap(), b"theirs");
    // Something new in it is new.
    std::fs::write(dir.join("v9").join("0-A-THIRD-PC"), b"theirs").unwrap();
    assert_eq!((saves.save_with("slot", b"forth", NOW), saves.aside().len(), told_aside().len()), (S_OK, 2, 1));
    drop(held);
    saves.end();
}

/// Writes over a file with as many bytes. That may be within one tick of the clock, and nothing would tell the two apart:
/// the date is moved on by hand.
fn write_over(file: &Path, data: &[u8]) {
    let before = std::fs::metadata(file).unwrap().modified().unwrap();
    std::fs::write(file, data).unwrap();
    let later = before + std::time::Duration::from_secs(1);
    std::fs::File::options().write(true).open(file).unwrap().set_modified(later).unwrap();
}

/// All that is read is of one version: one that is written into between two of its blobs is read again.
#[test]
fn a_version_that_is_written_into_as_it_is_read_is_not_taken() {
    let saves = Saves::new("read-whole");
    let dir = saves.dir("slot");
    commit(&dir, 1, "slot", "", &[("a", Source::Data(b"one")), ("b", Source::Data(b"one"))]).unwrap();
    let mut version = current(&dir).unwrap().unwrap();
    version.read(&["a".to_owned()]).unwrap();
    write_over(&dir.join("v1").join("1"), b"two");
    assert!(version.read(&["b".to_owned()]).is_err());
    // While somebody writes into it neither its size nor its date may say so.
    let mut version = current(&dir).unwrap().unwrap();
    let writer = std::fs::File::options().write(true).share_mode(7).open(dir.join("v1").join("1")).unwrap();
    assert!(version.read(&["b".to_owned()]).is_err());
    drop(writer);
    version.read(&["b".to_owned()]).unwrap();
    std::fs::remove_file(dir.join("v1").join("1")).unwrap();
    assert_ne!(version.read(&["b".to_owned()]).unwrap_err().kind(), std::io::ErrorKind::NotFound, "no answer that there is none");
    saves.end();
}

/// Something that is not ours lies beside the game's own version and can never be read, here a folder that leads to itself.
/// The save is shown and saved over all the same, and the one before is set aside with it, not deleted.
#[test]
fn what_others_put_there_and_cannot_be_read_stops_no_save() {
    let saves = Saves::new("unreadable-beside");
    let save = |blobs: &[(&str, &str)]| {
        let changes = blobs.iter().map(|(name, data)| ((*name).to_owned(), Some(data.as_bytes().to_vec()))).collect();
        Update { changes, ..update_of(&saves.root, "slot", &[]) }.submit_at(&saves_lock(), NOW)
    };
    assert_eq!(save(&[("a", "one"), ("b", "one")]), S_OK);
    let theirs = saves.dir("slot").join("v1").join("theirs");
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&theirs, &theirs]).output().unwrap();
    let why = std::fs::metadata(&theirs).unwrap_err();
    assert!(made.status.success() && why.kind() != std::io::ErrorKind::NotFound, "INCONCLUSIVE: {made:?}, {why}");
    assert_eq!((saves.shown(None), saves.read("slot")), (vec!["slot".to_owned()], Ok(b"one".to_vec())));
    assert_eq!(save(&[("a", "two")]), S_OK);
    let c = Container { dir: saves.dir("slot"), name: "slot".into() };
    assert_eq!(read(&c, None).unwrap(), [("a".to_owned(), b"two".to_vec()), ("b".to_owned(), b"one".to_vec())]);
    assert_eq!((names_in(&saves, "slot"), saves.aside().len()), (vec!["v2".to_owned()], 1));
    let aside = saves.title.join(ASIDE).join(format!("{}.0", c.dir.file_name().unwrap().to_string_lossy())).join("v1");
    assert_eq!(std::fs::read(aside.join("0")).unwrap(), b"one");
    assert!(aside.join("theirs").symlink_metadata().is_ok());
    assert_eq!(save(&[("b", "three")]), S_OK);
    saves.end();
}

/// What comes into a folder as it is removed stays, under a name that is nobody's, and is set aside.
#[test]
fn what_comes_as_a_version_is_removed_stays() {
    let saves = Saves::new("removed");
    let dir = saves.dir("slot");
    put(&saves, "slot", 5, b"mine");
    let entry = |found: &Found| found.versions[0].clone();
    let seen = files_in(&dir.join("v5")).unwrap();
    std::fs::write(dir.join("v5").join("0"), b"their").unwrap();
    let there = entry(&find(&dir).unwrap()).remove(&seen).unwrap_err();
    assert_eq!((names_in(&saves, "slot"), std::fs::read(there.join("0")).unwrap()), (vec!["v5.old".into()], b"their".to_vec()));
    assert_eq!(entry(&find(&dir).unwrap()).remove(&seen), Err(there.clone()), "nor the next time");
    assert_eq!((saves.save_with("slot", b"next", NOW), names_in(&saves, "slot")), (S_OK, vec!["v5.old".into(), "v6".into()]));
    // (Without a question before it, that was the one there: it is the one before.)
    assert_eq!(entry(&find(&dir).unwrap()).remove(&files_in(&dir.join("v6")).unwrap()), Ok(()));
    saves.end();
}

/// One that arrives file by file is left to who brings it, and kept once it is whole.
#[test]
fn a_save_that_is_still_arriving_is_left_alone_and_then_kept() {
    let saves = Saves::new("arriving");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    put(&saves, "slot", 37, b"a long game");
    let manifest = saves.dir("slot").join("v37").join(MANIFEST);
    let bytes = std::fs::read(&manifest).unwrap();
    std::fs::remove_file(&manifest).unwrap();
    assert_eq!((saves.save_with("slot", b"next", NOW), saves.aside().len()), (S_OK, 0));
    assert_eq!((names_in(&saves, "slot"), saves.read("slot")), (vec!["v1.old".into(), "v37".into(), "v38".into()], Ok(b"next".to_vec())));
    std::fs::write(&manifest, bytes).unwrap();
    assert_eq!((saves.save_with("slot", b"last", NOW), saves.aside().len()), (S_OK, 1));
    assert_eq!((saves.read("slot"), told_aside().len()), (Ok(b"last".to_vec()), 1));
    saves.end();
}

/// The title is shown one that came late, and saves over it, or loads it first: it is kept either way.
#[test]
fn a_late_save_that_is_shown_is_kept_as_well() {
    let saves = Saves::new("late-shown");
    for (name, loads) in [("saved", false), ("loaded", true)] {
        told_aside();
        assert!(saves.shown(Some(name)).is_empty());
        assert_eq!(saves.save_with(name, b"new game", NOW), S_OK);
        put(&saves, name, 9, b"a long game");
        assert_eq!(saves.shown(Some(name)), [name]);
        if loads {
            assert_eq!(saves.read(name), Ok(b"a long game".to_vec()));
        }
        assert_eq!(saves.save_with(name, b"next", NOW), S_OK);
        let kept = saves.title.join(ASIDE).join(format!("{}.0", saves.dir(name).file_name().unwrap().to_string_lossy()));
        assert_eq!(std::fs::read(kept.join("v9").join("0")).unwrap(), b"a long game");
        assert_eq!(saves.read(name), Ok(b"next".to_vec()));
    }
    saves.end();
}

/// Another build's that arrives as the game goes on does not stop the game's saves, and is kept.
#[test]
fn another_builds_save_that_arrives_is_kept_and_stops_none() {
    let saves = Saves::new("later-arrives");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    put_another_builds(&saves, "slot", 50);
    assert_eq!(saves.save_with("slot", b"next", NOW), S_OK);
    assert_eq!((names_in(&saves, "slot"), saves.aside()[0].1.as_slice()), (vec!["v1.old".into(), "v51".into()], &b"theirs"[..]));
    // One that is there as the game starts is what the player has: it is neither hidden behind an older one nor replaced.
    put(&saves, "other", 3, b"older");
    put_another_builds(&saves, "other", 4);
    assert_eq!((saves.shown(None), saves.read("other")), (vec!["slot".to_owned()], Err(NO_ACCESS)));
    assert_eq!((saves.save_with("other", b"new game", NOW), names_in(&saves, "other")), (NO_ACCESS, vec!["v3".into(), "v4".into()]));
    saves.end();
}

/// The title takes away what it was shown, and nothing else.
#[test]
fn a_delete_takes_what_the_title_was_shown_and_nothing_else() {
    let saves = Saves::new("delete");
    // Its own, with the one before.
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("own", data, NOW)), [S_OK; 2]);
    assert_eq!((delete(&saves.root, "own"), saves.dir("own").exists(), saves.aside().len()), (S_OK, false, 0));
    assert_eq!(saves.read("own"), Err(BLOB_NOT_FOUND));
    // Somebody puts it back, and the title saves without a look.
    put(&saves, "own", 2, b"put back");
    assert_eq!((saves.save_with("own", b"new game", NOW), saves.aside().len()), (S_OK, 1));
    // With one beside it that is not its own.
    put(&saves, "own", 1, b"a long game");
    assert_eq!((delete(&saves.root, "own"), saves.dir("own").exists(), saves.aside().len()), (S_OK, false, 2));
    // Damaged: it could not be taken away at all.
    put(&saves, "torn", 1, b"torn");
    std::fs::write(saves.dir("torn").join("v1").join(MANIFEST), b"torn").unwrap();
    assert_eq!(saves.read("torn"), Err(NO_ACCESS));
    assert_eq!((delete(&saves.root, "torn"), saves.dir("torn").exists(), saves.aside().len()), (S_OK, false, 3));
    // Nothing was there, and one came since.
    assert_eq!(delete(&saves.root, "none"), S_OK);
    put(&saves, "none", 3, b"a long game");
    assert_eq!((delete(&saves.root, "none"), saves.dir("none").exists(), saves.aside().len()), (S_OK, false, 4));
    // Another build's stays, and one that is held.
    put_another_builds(&saves, "later", 1);
    assert_eq!((delete(&saves.root, "later"), saves.dir("later").exists()), (NO_ACCESS, true));
    put(&saves, "held", 1, b"held");
    let held = hold(saves.dir("held").join("v1").join("0"), 7);
    assert_eq!(delete(&saves.root, "held"), NO_ACCESS);
    drop(held);
    assert_eq!((saves.read("held"), delete(&saves.root, "held")), (Ok(b"held".to_vec()), S_OK));
    assert!(!saves.dir("held").exists());
    saves.end();
}

/// Two PCs save under one number, and the program that synchronises them keeps both under the names it gives; players copy
/// folders by hand. None of it is a save to be shown, and none of it goes with ours.
#[test]
fn what_others_put_beside_a_save_stays() {
    let saves = Saves::new("beside");
    let dir = saves.dir("slot");
    assert_eq!(saves.save_with("slot", b"mine", NOW), S_OK);
    std::fs::write(dir.join("v1").join("0-OTHER-PC"), b"theirs").unwrap();
    assert_eq!([b"next", b"last"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    let kept = saves.title.join(ASIDE).join(format!("{}.0", dir.file_name().unwrap().to_string_lossy()));
    assert_eq!(std::fs::read(kept.join("v1").join("0-OTHER-PC")).unwrap(), b"theirs");
    // A copy of a version and one of the container, by the player.
    let copy = |from: &Path, to: &Path| {
        copy_dir(from, to).unwrap();
    };
    copy(&dir.join("v3"), &dir.join("v3 - Copy"));
    copy(&dir, &saves.root.join(format!("{} - Copy", dir.file_name().unwrap().to_string_lossy())));
    // One of the whole folder of the saves, in it: it was taken for a save of the first layout, and deleted.
    let backup = saves.root.join("backup");
    copy(&dir, &backup.join(dir.file_name().unwrap()));
    let mut unread = 0;
    assert_eq!(containers_told(&saves.root, NOW, &mut |_, _| unread += 1).len(), 1);
    assert_eq!((unread, saves.save_with("slot", b"more", NOW)), (0, S_OK));
    assert!(dir.join("v3 - Copy").is_dir() && backup.join(dir.file_name().unwrap()).join("v3").is_dir());
    assert_eq!((delete(&saves.root, "slot"), dir.exists(), saves.shown(None).len()), (S_OK, false, 0));
    let kept = saves.title.join(ASIDE).join(format!("{}.1", dir.file_name().unwrap().to_string_lossy()));
    assert!(kept.join("v3 - Copy").is_dir());
    saves.end();
}

/// A save of the first layout goes only where the container of its name holds the same.
#[test]
fn a_save_of_the_first_layout_is_not_lost_to_another_of_its_name() {
    let saves = Saves::new("first-layout");
    let first = |name: &str, files: &[(&str, &[u8])]| {
        let old = saves.root.join(file_name(name));
        std::fs::create_dir_all(&old).unwrap();
        files.iter().for_each(|(file, data)| std::fs::write(old.join(file), data).unwrap());
        old
    };
    // Another save has its name.
    let old = first("slot", &[("a", b"a long game")]);
    put(&saves, "slot", 1, b"new game");
    assert_eq!((saves.shown(None), saves.read("slot")), (vec!["slot".to_owned()], Ok(b"new game".to_vec())));
    assert!(!old.exists() && told_aside() == ["slot.0"]);
    assert_eq!(std::fs::read(saves.title.join(ASIDE).join("slot.0").join("a")).unwrap(), b"a long game");
    // Something in it is no blob: it is kept beside the save made of it.
    let old = first("more", &[("a", b"kept"), ("notes.txt", b"mine")]);
    assert_eq!((saves.shown(Some("more")), saves.read("more")), (vec!["more".to_owned()], Ok(b"kept".to_vec())));
    assert!(!old.exists() && saves.title.join(ASIDE).join("more.0").join("notes.txt").is_file());
    // What has its name is damaged: this one is shown.
    let old = first("whole", &[("a", b"a long game")]);
    put(&saves, "whole", 3, b"torn");
    std::fs::write(saves.dir("whole").join("v3").join(MANIFEST), b"torn").unwrap();
    assert_eq!((saves.read("whole"), old.exists()), (Ok(b"a long game".to_vec()), false));
    // Held, it is not shown; the new game's first save leaves it to the player.
    told_aside();
    let old = first("held", &[("a", b"a long game")]);
    let held = hold(old.join("a"), 0);
    assert!(!saves.shown(None).contains(&"held".to_owned()));
    drop(held);
    assert_eq!((saves.save_with("held", b"new game", NOW), saves.read("held")), (S_OK, Ok(b"new game".to_vec())));
    assert!(!old.exists() && told_aside() == ["held.0"]);
    saves.end();
}

/// What stops a save in the middle leaves all there was, and says so.
#[test]
fn a_save_that_cannot_be_made_changes_nothing() {
    let saves = Saves::new("refused");
    assert_eq!([b"first", b"secnd"].map(|data| saves.save_with("slot", data, NOW)), [S_OK; 2]);
    let there = names_in(&saves, "slot");
    let dir = saves.dir("slot");
    // The disk is full at the end, or as a file is written.
    let full = |_: &Path, _: &Path| Err(std::io::Error::from_raw_os_error(112));
    let made = make(&dir, 3, "slot", "", &[("a", Source::Data(b"third"))], full);
    assert_eq!(made.unwrap_err().kind(), std::io::ErrorKind::StorageFull);
    // Its files are held, and the folder takes no other.
    let mut held = None;
    let made = make(&dir, 3, "slot", "", &[("a", Source::Data(b"third"))], |from, to| {
        held.get_or_insert_with(|| hold(from.join("0"), 0));
        if to.ends_with("v3") {
            std::fs::write(to, b"in the way").unwrap();
        }
        Err(std::io::Error::from_raw_os_error(5))
    });
    drop(held);
    assert!(made.is_ok_and(|v| v.number == 4), "the next number is free");
    std::fs::remove_file(dir.join("v3")).unwrap();
    for made in ["v3.new", "v4"] {
        std::fs::remove_dir_all(dir.join(made)).unwrap();
    }
    assert_eq!((names_in(&saves, "slot"), saves.read("slot")), (there, Ok(b"secnd".to_vec())));
    saves.end();
}

/// One that was never known here and cannot be read is not guessed at: the save is refused, the title told so, and it did not
/// wait long. The title's own is known, and saved over all the same.
#[test]
fn a_save_that_cannot_be_gone_on_from_is_refused_soon() {
    let saves = Saves::new("unknown-base");
    put(&saves, "slot", 5, b"a long game");
    let held = hold(saves.dir("slot").join("v5").join(MANIFEST), 0);
    let place = saves_lock();
    let began = Instant::now();
    assert_eq!(update_of(&saves.root, "slot", &[("a", 1)]).submit_at(&place, TITLES_PATIENCE), NO_ACCESS);
    assert!(began.elapsed() >= TITLES_PATIENCE && began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
    drop(place);
    drop(held);
    assert_eq!((names_in(&saves, "slot"), saves.read("slot")), (vec!["v5".into()], Ok(b"a long game".to_vec())));
    let held = [MANIFEST, "0"].map(|file| hold(saves.dir("slot").join("v5").join(file), 0));
    assert_eq!(saves.save_with("slot", b"next", NOW), S_OK);
    drop(held);
    assert_eq!((names_in(&saves, "slot"), saves.read("slot")), (vec!["v5".into(), "v6".into()], Ok(b"next".to_vec())));
    saves.end();
}

/// Two games take turns, and one that hangs in its own is not waited for long.
#[test]
fn another_game_with_the_same_saves_is_waited_for_a_moment() {
    let saves = Saves::new("two-games");
    let (root, (held, is_held)) = (saves.root.clone(), std::sync::mpsc::channel());
    let (done, is_done) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || {
        let alone = Alone::with(&root);
        assert!(!alone.0.is_null());
        held.send(()).unwrap();
        let _ = is_done.recv();
    });
    is_held.recv().unwrap();
    let began = Instant::now();
    assert!(Alone::with(&saves.dir("slot")).0.is_null(), "the same saves, by any folder of them");
    assert!(began.elapsed() >= OTHER_GAME - Duration::from_millis(20) && began.elapsed() < OTHER_GAME * 4);
    assert!(!Alone::with(&Saves::new("two-games-other").root).0.is_null(), "others' saves are others' turns");
    drop(done);
    other.join().unwrap();
    assert!(!Alone::with(&saves.root).0.is_null());
}

/// Holds, arrivals, damage and new starts at random among what the title does, against the promise: whatever was whole is
/// still on the disk, unless the title took it away as it was shown it, or two saves of the same game were made since.
/// (Each save has a length of its own: it is known by that, held or not.)
#[test]
fn whatever_happens_no_whole_save_is_lost() {
    let steps = std::env::var("LEONIDA_SAVES_STEPS").ok().and_then(|n| n.parse().ok()).unwrap_or(300_usize);
    let mut chance = Chance(0x9E37_79B9_7F4A_7C15 ^ steps as u64);
    let mut done = 0;
    let mut seen = BTreeMap::<&'static str, u32>::new();
    while done < steps {
        let seed = chance.0;
        let mut game = Game::new(&mut chance);
        for _ in 0..30 {
            let what = game.step();
            *seen.entry(what).or_default() += 1;
            done += 1;
            let lost = game.lost();
            assert!(lost.is_empty(), "seed {seed:#x}: {lost:?} lost after {:?}", game.log);
        }
    }
    println!("{done} steps: {seen:?}");
    assert!(seen.len() >= 12, "{seen:?}");
}

struct Chance(u64);

impl Chance {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

/// What the title is given of a version.
enum Seen {
    Told,
    FirstBlob,
    All,
}

/// The title and all that can happen to one container, with what is promised of each save by its length.
struct Game<'a> {
    // (First, to be let go before the folder is removed.)
    held: Vec<std::fs::File>,
    saves: Saves,
    chance: &'a mut Chance,
    /// Those that must be on the disk, each with its game and how many saves of that one were made since.
    promised: BTreeMap<u64, (u32, u32)>,
    /// The game that the title plays, and the number of all there were.
    game: u32,
    games: u32,
    /// The length of the second blob in the last version that the title saw, if there is one: what a save has that leaves it
    /// out, and nothing else.
    second: Option<u64>,
    /// It has read or written that version, or a part of it, and was not only told of it.
    has_content: bool,
    /// The length of the second blob that it read or wrote last, in whatever version: another one than that of the version
    /// it saw last, and it saves all or nothing.
    remembered: Option<u64>,
    /// Those of them that were a whole version: its manifest must be beside each.
    whole: BTreeSet<u64>,
    /// The versions of which the manifest has not come yet, with what it will be.
    halves: Vec<(PathBuf, Vec<u8>)>,
    /// What the title was shown last, or has saved; none where it was told that there is none.
    shown: Option<u64>,
    /// What its game goes on from: the one it saved or read last, or was shown first.
    own: Option<u64>,
    /// It was told something since it started: one that saves or deletes without having asked means what is there.
    has_asked: bool,
    next: u64,
    log: Vec<String>,
}

impl<'a> Game<'a> {
    const NAME: &'static str = "slot";

    fn new(chance: &'a mut Chance) -> Self {
        let saves = Saves::new("random");
        std::fs::create_dir_all(&saves.root).unwrap();
        Game { saves, chance, held: vec![], promised: BTreeMap::new(), game: 0, games: 0, second: None, remembered: None, has_content: false, whole: BTreeSet::new(), halves: vec![], shown: None, own: None, has_asked: false, next: 1000, log: vec![] }
    }

    fn data(&mut self) -> Vec<u8> {
        self.next += 1;
        vec![b'x'; self.next as usize]
    }

    /// The second blob beside `data`, with a length of its own as well.
    fn second(data: &[u8]) -> Vec<u8> {
        vec![b'y'; data.len() + 20_000]
    }

    fn put(&self, number: u64, data: &[u8]) {
        let blobs = [("a", Source::Data(data)), ("b", Source::Data(&Self::second(data)))];
        commit(&self.saves.dir(Self::NAME), number, Self::NAME, "", &blobs).unwrap();
    }

    fn begins_a_game(&mut self) {
        self.games += 1;
        self.game = self.games;
    }

    /// A whole save that is nobody's here.
    fn promise(&mut self, length: u64) {
        self.games += 1;
        self.promised.insert(length, (self.games, 0));
    }

    /// The title has the version there for its own, having read it or only been told of it.
    fn is_its_own(&mut self, seen: Seen) {
        let now = current(&self.saves.dir(Self::NAME)).ok().flatten();
        let own = now.as_ref().map(|now| now.blobs[0].1);
        if own != self.own
            && let Some((game, since)) = own.and_then(|own| self.promised.get_mut(&own))
        {
            // It is what the title goes on from, whatever was made since.
            (self.game, *since) = (*game, 0);
        }
        self.own = own;
        self.second = now.and_then(|now| now.blobs.get(1).map(|(_, length)| *length));
        match seen {
            Seen::Told => (self.has_content, self.remembered) = (false, None),
            Seen::FirstBlob => self.has_content = true,
            Seen::All => (self.has_content, self.remembered) = (true, self.second),
        }
    }

    /// The version folders of the container.
    fn versions(&self) -> Vec<PathBuf> {
        find(&self.saves.dir(Self::NAME)).map(|found| found.versions.into_iter().map(|v| v.dir).collect()).unwrap_or_default()
    }

    /// The lengths of all that is a save's data under `saves` and beside it, and whether a manifest is with it.
    fn there(&self) -> BTreeMap<u64, bool> {
        let (mut left, mut lengths) = (vec![self.saves.title.clone()], BTreeMap::new());
        while let Some(dir) = left.pop() {
            let has_manifest = std::fs::metadata(dir.join(MANIFEST)).is_ok_and(|m| m.is_file());
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    // (What is being written or taken away is nobody's save.)
                    let name = entry.file_name().to_string_lossy().into_owned();
                    left.extend((!name.ends_with(".new") && !name.ends_with(".gone")).then(|| entry.path()));
                } else {
                    let length = std::fs::metadata(entry.path()).map_or(0, |m| m.len());
                    *lengths.entry(length).or_default() |= has_manifest;
                }
            }
        }
        lengths
    }

    fn lost(&self) -> Vec<u64> {
        let there = self.there();
        let is_kept = |length: &u64| there.get(length).is_some_and(|is_whole| *is_whole || !self.whole.contains(length));
        self.promised.keys().copied().filter(|length| !is_kept(length)).collect()
    }

    fn note(&mut self, what: &'static str, how: String) -> &'static str {
        self.log.push(format!("{what} {how}"));
        what
    }

    fn step(&mut self) -> &'static str {
        // (Not half a second for each that is held.)
        let mut told = Told::now();
        told.wait_no_more(&self.saves.dir(Self::NAME));
        told.wait_no_more(&self.saves.root);
        drop(told);
        match self.chance.below(34) {
            0..=8 => self.save(false),
            29 | 30 => self.save(true),
            9 | 10 => {
                let all = self.chance.below(2) == 0;
                let shown = !self.saves.shown((!all).then_some(Self::NAME)).is_empty();
                self.shown = if shown { self.newest_whole() } else { None };
                if shown && !self.has_content {
                    self.is_its_own(Seen::Told);
                }
                self.has_asked = true;
                self.note("lists", format!("all: {all}, shown: {:?}", self.shown))
            }
            11 | 12 => {
                let (c, is_all) = (Container { dir: self.saves.dir(Self::NAME), name: Self::NAME.into() }, self.chance.below(2) == 0);
                let blobs = read(&c, (!is_all).then(|| vec!["a".to_owned()]));
                self.shown = blobs.ok().map(|blobs| blobs[0].1.len() as u64);
                if self.shown.is_some() {
                    self.is_its_own(if is_all { Seen::All } else { Seen::FirstBlob });
                }
                self.has_asked = true;
                self.note(if is_all { "reads" } else { "reads the first" }, format!("{:?}", self.shown))
            }
            13 => self.delete(),
            14 | 15 => self.hold(),
            16 | 17 => {
                self.held.clear();
                self.note("lets go", String::new())
            }
            18 | 19 => self.arrives(),
            20 => self.damaged(),
            21 => {
                // The game is closed and started again.
                Told::forget(&self.saves.root);
                (self.shown, self.own, self.second, self.remembered) = (None, None, None, None);
                (self.has_asked, self.has_content) = (false, false);
                self.note("starts again", String::new())
            }
            22 => self.first_layout(),
            23 => self.conflicts(),
            24..=26 => self.ends_arriving(),
            27 => self.one_before_arrives(),
            31..=33 => self.other_date(),
            _ => {
                put_another_builds(&self.saves, Self::NAME, 1 + self.chance.below(30) as u64 + self.next);
                self.next += 40;
                self.note("another build's arrives", String::new())
            }
        }
    }

    /// The length of what the title is shown where it is shown a version.
    fn newest_whole(&self) -> Option<u64> {
        current(&self.saves.dir(Self::NAME)).ok().flatten().map(|v| v.blobs[0].1)
    }

    /// All of the game, or its first blob alone; `unseen`: a folder there cannot be listed for as long.
    fn save(&mut self, unseen: bool) -> &'static str {
        let (data, before) = (self.data(), self.there());
        if !self.has_asked {
            self.shown = self.newest_whole();
            self.is_its_own(Seen::Told);
        }
        let mut changes = vec![("a".to_owned(), Some(data.clone()))];
        // The other blob: written, taken away, or left out, and then it is what the title saw last.
        let (what, second) = match self.chance.below(6) {
            0 => {
                changes.push(("b".to_owned(), None));
                ("without the second", None)
            }
            1 | 2 => ("the first alone", self.second),
            _ => {
                changes.push(("b".to_owned(), Some(Self::second(&data))));
                ("all", Some(Self::second(&data).len() as u64))
            }
        };
        let versions = self.versions();
        let held = (unseen && !versions.is_empty()).then(|| hold_folder(&versions[self.chance.below(versions.len())]).ok());
        let place = saves_lock();
        let hr = Update { changes, ..update_of(&self.saves.root, Self::NAME, &[]) }.submit_at(&place, NOW);
        drop((place, held));
        if hr != S_OK {
            // Nothing has changed.
            assert_eq!(self.there(), before, "refused, {:?}", self.log);
            return self.note("save refused", format!("{hr:#x}, {what}, unseen: {unseen}"));
        }
        let made = data.len() as u64;
        let (shown, own) = (self.shown.replace(made), self.own.replace(made));
        if shown.is_none() || own.is_none() {
            self.begins_a_game();
        }
        // Its own, which it saved over in the open, and the one before that in the same game.
        for (length, (game, since)) in &mut self.promised {
            if *game == self.game && (*since > 0 || Some(*length) == own) {
                *since += 1;
            }
        }
        self.promised.retain(|_, (_, since)| *since < 2);
        self.promised.insert(made, (self.game, 0));
        self.whole.insert(made);
        self.has_asked = true;
        let length = |blob: &str| std::fs::metadata(self.versions()[0].join(blob)).map(|m| m.len()).ok();
        assert_eq!(length("0"), Some(made), "told that it is made: it is what there is, {:?}", self.log);
        // (Told that there is nothing, the title saves all that it needs: what it was only told of before may be gone.)
        let is_new = shown.is_none() && !self.has_content && length("1").is_none();
        assert!(length("1") == second || is_new, "{made} has {:?} and not {second:?}, {what}: {:?}", length("1"), self.log);
        let is_apart = self.remembered.is_some() && self.second.is_some() && self.remembered != self.second;
        assert!(what == "all" || what == "without the second" || !is_apart, "{made} may be of two games: {:?}", self.log);
        (self.second, self.has_content) = (length("1"), true);
        self.remembered = self.second;
        self.note("saves", format!("{made} over {own:?}, shown {shown:?}, {what}, unseen: {unseen}"))
    }

    fn delete(&mut self) -> &'static str {
        let shown = if self.has_asked { self.shown } else { self.newest_whole() };
        if delete(&self.saves.root, Self::NAME) != S_OK {
            return self.note("delete refused", String::new());
        }
        if let Some(shown) = shown {
            // What it was shown, and those before it in the same game.
            let of = self.promised.get(&shown).map(|(game, _)| *game);
            self.promised.retain(|length, (game, since)| *length != shown && (Some(*game) != of || *since == 0));
        }
        (self.shown, self.own, self.second, self.remembered) = (None, None, None, None);
        (self.has_asked, self.has_content) = (true, false);
        self.note("deletes", format!("shown {shown:?}"))
    }

    fn hold(&mut self) -> &'static str {
        let versions = self.versions();
        if versions.is_empty() {
            return self.note("nothing to hold", String::new());
        }
        let version = &versions[self.chance.below(versions.len())];
        let file = version.join([MANIFEST, "0", BLOB_COUNT][self.chance.below(3)]);
        let share = [0, 1, 7][self.chance.below(3)];
        let held = std::fs::File::options().read(true).share_mode(share).open(&file).ok();
        self.held.extend(held);
        self.note("holds", format!("{} share {share}", file.display()))
    }

    /// Another program puts a whole save there, under any number, or one that is not whole yet.
    fn arrives(&mut self) -> &'static str {
        let highest = self.versions().iter().filter_map(|v| version_number(&v.file_name()?.to_string_lossy())).max().unwrap_or(0);
        let number = 1 + self.chance.below(highest as usize + 5) as u64;
        let version = self.saves.dir(Self::NAME).join(format!("v{number}"));
        if version.exists() {
            return self.note("nothing arrives", String::new());
        }
        let data = self.data();
        self.put(number, &data);
        self.promise(data.len() as u64);
        if self.chance.below(2) == 0 {
            let manifest = std::fs::read(version.join(MANIFEST)).unwrap();
            std::fs::remove_file(version.join(MANIFEST)).unwrap();
            // (Nothing came for two minutes, or it is on its way.)
            let is_slow = self.chance.below(2) == 0;
            if is_slow {
                was_made_long_ago(&version);
            }
            self.halves.push((version, manifest));
            return self.note("half arrives", format!("{} as v{number}, slow: {is_slow}", data.len()));
        }
        self.whole.insert(data.len() as u64);
        self.note("arrives", format!("{} as v{number}", data.len()))
    }

    /// The last file of one that was not whole yet comes, if it has a place still.
    fn ends_arriving(&mut self) -> &'static str {
        let Some((version, manifest)) = self.halves.pop() else { return self.note("nothing was arriving", String::new()) };
        let blob = std::fs::metadata(version.join("0")).map(|m| m.len());
        let Ok(length) = blob.or_else(|_| std::fs::create_dir_all(&version).map(|()| 0)) else {
            return self.note("nothing was arriving", String::new());
        };
        if std::fs::write(version.join(MANIFEST), manifest).is_ok() && self.promised.contains_key(&length) {
            self.whole.insert(length);
        }
        self.note("ends arriving", format!("{length} in {}", version.display()))
    }

    /// Another PC's save before its newest, under the name this build gives it, the newest being on its way or not there.
    fn one_before_arrives(&mut self) -> &'static str {
        let number = 1 + self.chance.below(self.next as usize) as u64;
        let (version, data) = (self.saves.dir(Self::NAME).join(format!("v{number}")), self.data());
        if version.exists() {
            return self.note("nothing arrives", String::new());
        }
        self.put(number, &data);
        let mark = self.chance.0;
        std::fs::rename(&version, self.saves.dir(Self::NAME).join(format!("v{number}{OLD}{mark:016x}"))).unwrap();
        self.promise(data.len() as u64);
        self.whole.insert(data.len() as u64);
        self.note("another PC's one before arrives", format!("{} as v{number}.old", data.len()))
    }

    /// A program gives a file another date, and leaves what is in it.
    fn other_date(&mut self) -> &'static str {
        let versions = self.versions();
        let Some(version) = versions.get(self.chance.below(versions.len().max(1))) else {
            return self.note("no file for another date", String::new());
        };
        let file = version.join(["0", "1", MANIFEST][self.chance.below(3)]);
        let date = std::time::SystemTime::now() - Duration::from_millis(1 + self.chance.below(1 << 30) as u64);
        let times = std::fs::FileTimes::new().set_modified(date);
        let is_done = std::fs::File::options().write(true).open(&file).and_then(|open| open.set_times(times)).is_ok();
        self.note("a file has another date", format!("{}: {is_done}", file.display()))
    }

    /// An antivirus or a failing disk: a manifest is not what it was, or the data is gone and nobody can help it.
    fn damaged(&mut self) -> &'static str {
        self.held.clear();
        let versions = self.versions();
        let Some(version) = versions.get(self.chance.below(versions.len().max(1))) else {
            return self.note("nothing to damage", String::new());
        };
        let blob = version.join("0");
        if self.chance.below(2) == 0 {
            if let (Ok(()), Ok(m)) = (std::fs::write(version.join(MANIFEST), b"torn"), std::fs::metadata(&blob)) {
                self.whole.remove(&m.len());
            }
        } else if let Ok(m) = std::fs::metadata(&blob) {
            self.promised.remove(&m.len());
            std::fs::remove_file(&blob).unwrap();
        }
        self.note("is damaged", version.display().to_string())
    }

    /// Another PC's save under the number of one that is there: the program that brings it gives it a name of its own.
    fn conflicts(&mut self) -> &'static str {
        let versions = self.versions();
        let Some(version) = versions.get(self.chance.below(versions.len().max(1))).cloned() else {
            return self.note("nothing to conflict with", String::new());
        };
        let data = self.data();
        std::fs::write(version.join(format!("0-OTHER-PC-{}", data.len())), &data).unwrap();
        self.promise(data.len() as u64);
        self.note("another PC's comes beside", format!("{} in {}", data.len(), version.display()))
    }

    fn first_layout(&mut self) -> &'static str {
        let old = self.saves.root.join(Self::NAME);
        if old.exists() {
            return self.note("nothing of the first layout", String::new());
        }
        let data = self.data();
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("a"), &data).unwrap();
        self.promise(data.len() as u64);
        self.note("one of the first layout arrives", data.len().to_string())
    }
}

/// How long the title's own thread waits, with what another program does to it. A measurement, to be run alone on a quiet
/// machine: `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn the_titles_thread_never_waits_long() {
    let saves = Saves::new("times");
    let mut times = BTreeMap::<&str, Vec<f64>>::new();
    let mut time = |what: &'static str, call: &mut dyn FnMut()| {
        let began = Instant::now();
        call();
        times.entry(what).or_default().push(began.elapsed().as_secs_f64() * 1e3);
    };
    // One after the other, as the title makes them.
    for nth in 0..30_u8 {
        let mut data = vec![7_u8; 307_040];
        data[0] = nth;
        let changes = vec![("a".to_owned(), Some(data)), ("b".to_owned(), Some(vec![nth; 296]))];
        let update = Update { changes, ..update_of(&saves.root, "alone", &[]) };
        time("0 a save, as always", &mut || assert_eq!(update.submit_at(&saves_lock(), TITLES_PATIENCE), S_OK));
    }
    for nth in 0..30_u8 {
        // As the title's own: its data, and a header.
        let (mut data, header) = (vec![7_u8; 307_040], vec![nth; 296]);
        data[0] = nth;
        let changes = vec![("a".to_owned(), Some(data.clone())), ("b".to_owned(), Some(header.clone()))];
        let update = Update { changes, ..update_of(&saves.root, "slot", &[]) };
        time("1 a save, nothing held", &mut || assert_eq!(update.submit_at(&saves_lock(), TITLES_PATIENCE), S_OK));
        let dir = saves.dir("slot");
        let version = current(&dir).unwrap().unwrap().dir;
        let held = [MANIFEST, "0", "1"].map(|file| hold(version.join(file), 0));
        time("2 a save over one that is held", &mut || assert_eq!(update.submit_at(&saves_lock(), TITLES_PATIENCE), S_OK));
        drop(held);
        let new = Saves::new("times-new");
        let mut held = None;
        time("3 a save whose new files are held", &mut || {
            let blobs = [("a", Source::Data(&data)), ("b", Source::Data(&header))];
            let made = make(&new.dir("slot"), 1, "slot", "", &blobs, |from, to| {
                held = Some(hold(from.join("0"), 1));
                std::fs::rename(from, to)
            });
            assert!(made.is_ok());
        });
        drop(held);
        if nth % 5 > 0 {
            continue;
        }
        let name = format!("unknown{nth}");
        let held = [&saves, &new].map(|saves| {
            put(saves, &name, 1, b"held");
            hold(saves.dir(&name).join("v1").join(MANIFEST), 0)
        });
        time("4 a save over one never asked for that is held", &mut || {
            assert_eq!(new.save_with(&name, b"next", TITLES_PATIENCE), NO_ACCESS);
        });
        time("5 the list, one held for good", &mut || assert!(!saves.shown(None).contains(&name)));
        time("6 the list again, the same held", &mut || assert!(!saves.shown(None).contains(&name)));
        time("7 it is read, held still", &mut || assert_eq!(saves.read(&name), Err(NO_ACCESS)));
        drop(held);
        time("8 it is saved over, and set aside", &mut || assert_eq!(saves.save_with(&name, b"next", TITLES_PATIENCE), S_OK));
    }
    for (what, times) in &mut times {
        times.sort_by(f64::total_cmp);
        println!("{what}: median {:.1} ms, worst {:.1}", times[times.len() / 2], times[times.len() - 1]);
    }
    saves.end();
}

/// `LEONIDA_TEST_SAVES_EXCHANGE=<folder>`: the native engine's test of the same name (`native/crates/leonida-native-pc/src/system/saves.rs`) and this one
/// take turns there (`scripts/saves_between_engines.py`). Each finds what the other has left, byte by byte, and leaves the next save.
#[test]
fn saves_go_from_one_engine_to_the_other() {
    let Some(folder) = std::env::var_os("LEONIDA_TEST_SAVES_EXCHANGE").map(PathBuf::from) else {
        println!("SKIP: LEONIDA_TEST_SAVES_EXCHANGE is not set");
        return;
    };
    let provider = Provider::open(&folder.join("saves"), Some("a config/1")).unwrap();
    let bytes = |turn: u8, len: usize| (0..len).map(|n| (n as u8).wrapping_mul(31) ^ turn).collect::<Vec<_>>();
    let turn = std::fs::read(folder.join("turn")).map_or(0, |turn| turn[0]);
    if turn > 0 {
        let found = containers_told(&provider.root, READ_PATIENCE, &mut |path, e| panic!("{}: {e}", path.display()));
        let told: Vec<_> = found.iter().map(|(name, v)| (&name[..], &v.display[..], v.number)).collect();
        assert_eq!(told, [("Player", "Ä name", u64::from(turn)), ("a/b.c-d", "", u64::from(turn))]);
        for name in ["Player", "a/b.c-d"] {
            let expected = [("Data", turn, 70_000), ("First", 1, 9), ("Header", turn, 8)];
            let expected = expected.map(|(blob, turn, len)| (blob.to_owned(), bytes(turn, len)));
            assert_eq!(read(&provider.container(name), None).unwrap(), expected, "{name}, turn {turn}");
            let found = find(&container_dir(&provider.root, name)).unwrap();
            let there: Vec<_> = found.versions.iter().map(|v| (v.number, v.next.is_some())).collect();
            let before = (turn > 1).then(|| (u64::from(turn) - 1, true));
            assert_eq!(there, [(u64::from(turn), false)].into_iter().chain(before).collect::<Vec<_>>(), "{name}, turn {turn}");
        }
        assert!(!folder.join(ASIDE).exists(), "nothing was in anybody's way");
    }
    let turn = turn + 1;
    for name in ["Player", "a/b.c-d"] {
        let first = (turn == 1).then(|| ("First".to_owned(), Some(bytes(1, 9))));
        let update = Update {
            dir: container_dir(&provider.root, name),
            name: name.to_owned(),
            display: (name == "Player" && turn == 1).then(|| "Ä name".to_owned()),
            changes: [("Header".to_owned(), Some(bytes(turn, 8))), ("Data".to_owned(), Some(bytes(turn, 70_000)))].into_iter().chain(first).collect(),
        };
        assert_eq!(update.submit(), S_OK, "{name}, turn {turn}");
    }
    std::fs::write(folder.join("turn"), [turn]).unwrap();
    println!("turn {turn}: left by this engine");
}
