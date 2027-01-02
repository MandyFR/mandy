//! What the player is asked, or told, before a game or a shader preparation starts.

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::Serialize;

use crate::{config::Config, diagnostics, hungry, native_engine, page_file, process, runtimes, selfinstall, settings, stats::PrepareState};

/// How many missing files are named; the rest is counted.
const NAMED: usize = 3;

// What a preparation writes, as the game counts it before it begins (apps/leonida/src/room.rs): the translated shaders,
// then the compiled pipelines with their book; and what is left free past them. About 5 GB in all.
const SHADERS: u64 = 26_000 * (34 << 10);
const PIPELINES: u64 = (300 << 20) + 94_378 * 5 / 6 * (38 << 10);
const SPARE: u64 = 1 << 30;

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCheck {
    /// The game's archives that are not in its folder: the first names, and how many there are.
    missing: Vec<String>,
    missing_count: usize,
    /// How many archives the whole game has.
    archives: usize,
    /// So many are missing that there is no game to start (`diagnostics::not_the_game`): this is no question.
    not_the_game: bool,
    /// The archive whose copy did not finish, and its sizes (`diagnostics::cut_short`).
    short: Option<String>,
    /// The drive that has not the room for the preparation this start begins with.
    room: Option<Room>,
    /// What Windows lacks to give the game its memory.
    memory: Option<page_file::Short>,
    /// The runtime packages' DLLs that went, often to an antivirus' quarantine: what needs them stays off in the game.
    gone: Vec<runtimes::Gone>,
    /// A Mac with less memory free than the game takes, and who holds it.
    hungry: Option<hungry::Hungry>,
    /// A Mac's Mandy without Apple's D3DMetal: the player has it from Apple, and nothing starts before.
    metal: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    /// `C:`, or a network folder.
    drive: String,
    free: u64,
    needed: u64,
}

/// `state` says whether the start prepares the shaders first.
pub fn check(config: &Config, state: PrepareState) -> StartCheck {
    // Its other files are the console's own, and one of a slightly other size is another packaging's: those are only
    // noted in the log (`diagnostics::play_gate`). One that lacks much is asked about.
    let (_, problems) = diagnostics::size_summary(&config.paths.game_dir, &config.launch.advanced);
    StartCheck {
        missing_count: diagnostics::missing_archives(&problems).count(),
        missing: diagnostics::missing_archives(&problems).take(NAMED).map(str::to_owned).collect(),
        archives: diagnostics::archives(),
        not_the_game: diagnostics::not_the_game(&problems),
        short: diagnostics::cut_short(&config.paths.game_dir, &config.launch.advanced),
        room: if native_engine::chosen(config) {
            short_of_room(&native_engine::needs(config), native_engine::SPARE, selfinstall::free_bytes, size)
        } else {
            short_of_room(&needs(config, state), SPARE, selfinstall::free_bytes, size)
        },
        memory: page_file::short(),
        // (On a Mac nothing takes them away, and the game does without what the launcher has not fetched yet.)
        gone: process::runtime_dir(&config.paths.leonida_exe)
            .ok()
            .filter(|_| !cfg!(target_os = "macos"))
            .map(|root| runtimes::gone(&root, &config.paths.game_dir))
            .unwrap_or_default(),
        hungry: hungry::look(),
        #[cfg(target_os = "macos")]
        metal: crate::mac_parts::lacks_metal(),
        #[cfg(not(target_os = "macos"))]
        metal: false,
    }
}

/// What the start writes and where: everything the first time, the pipelines alone for a new driver. Where the launcher
/// cannot tell, the game looks at the room itself.
fn needs(config: &Config, state: PrepareState) -> Vec<(PathBuf, u64)> {
    let cache = process::run_cache_dir(config);
    if cache.as_os_str().is_empty() {
        return Vec::new();
    }
    let pipelines = pipelines_dir(config).unwrap_or_else(|| cache.join("pipelines"));
    match state {
        PrepareState::NotPrepared => vec![(cache.join("shaders"), SHADERS), (pipelines, PIPELINES)],
        PrepareState::NewDriver => vec![(pipelines, PIPELINES)],
        PrepareState::Prepared | PrepareState::Unknown => Vec::new(),
    }
}

/// The folder asked for the pipelines when it is not the cache's own: the advanced options win over the game's settings.
fn pipelines_dir(config: &Config) -> Option<PathBuf> {
    let typed = process::parse_advanced(&config.launch.advanced).0;
    let typed = typed.into_iter().rev().find(|(name, _)| name == "LEONIDA_PIPELINE_CACHE_DIR").map(|(_, dir)| dir);
    let saved = || {
        let text = settings::read_optional(&settings::path(&config.paths.data_dir)).ok()?;
        let values = text.lines().filter_map(|line| line.split_once('='));
        values.filter(|(key, _)| key.trim() == "pipeline_cache_dir").map(|(_, dir)| dir.to_owned()).next_back()
    };
    let dir = typed.filter(|dir| !dir.trim().is_empty()).or_else(saved)?;
    let dir = dir.trim().trim_matches('"').trim();
    (!dir.is_empty() && dir != settings::DEFAULT).then(|| PathBuf::from(dir))
}

/// The first drive without the room for what `needs` writes there. What a preparation cut short left there already
/// counts, and is only looked at when the drive is short. `spare` is left free past them.
fn short_of_room(
    needs: &[(PathBuf, u64)],
    spare: u64,
    free: impl Fn(&Path) -> Option<u64>,
    size: impl Fn(&Path) -> u64,
) -> Option<Room> {
    let mut drives: BTreeMap<String, Vec<&(PathBuf, u64)>> = BTreeMap::new();
    for need in needs {
        drives.entry(drive_of(&need.0)).or_default().push(need);
    }
    drives.into_iter().find_map(|(drive, needs)| {
        let whole: u64 = needs.iter().map(|(_, bytes)| bytes).sum();
        // (A drive that does not say is not taken for a full one.)
        let free = free(&needs[0].0).filter(|free| *free < whole + spare)?;
        let there: u64 = needs.iter().map(|(dir, bytes)| size(dir).min(*bytes)).sum();
        let needed = whole - there + spare;
        (free < needed).then_some(Room { drive, free, needed })
    })
}

pub(crate) fn drive_of(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_owned(),
        _ => path.display().to_string(),
    }
}

/// The bytes of the files under `dir`.
fn size(dir: &Path) -> u64 {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| entry.metadata().ok().map(|meta| (entry, meta)))
        .map(|(entry, meta)| if meta.is_dir() { size(&entry.path()) } else { meta.len() })
        .sum()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A game folder with every file of the package, each one byte long.
    fn whole_game() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in diagnostics::manifest() {
            let path = dir.path().join(&file.name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"1").unwrap();
        }
        dir
    }

    fn of(game_dir: &Path, advanced: &str) -> StartCheck {
        let mut config = Config::default();
        config.paths.game_dir = game_dir.to_owned();
        config.launch.advanced = advanced.to_owned();
        // (The memory of the PC the tests run on is not theirs to say; `whole_game`'s archives are all cut short.)
        StartCheck { memory: None, short: None, hungry: None, ..check(&config, PrepareState::Prepared) }
    }

    /// A Mac has no antivirus that takes files away, and what is not there yet is the launcher's to fetch: the game does without meanwhile.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_is_not_told_of_a_quarantine() {
        let game = whole_game();
        let mut config = Config::default();
        config.paths.game_dir = game.path().to_owned();
        let program = tempfile::tempdir().unwrap();
        config.paths.leonida_exe = program.path().join("leonida.exe");
        fs::write(&config.paths.leonida_exe, b"1").unwrap();
        assert!(!runtimes::gone(program.path(), game.path()).is_empty(), "as Windows would have it");
        assert_eq!(check(&config, PrepareState::Prepared).gone, []);
    }

    /// A check that finds nothing to say.
    fn clear() -> StartCheck {
        StartCheck { archives: diagnostics::archives(), ..StartCheck::default() }
    }

    const GB: u64 = 1 << 30;

    /// The drive short of room is told, with what is still to write: a whole preparation is about 5 GB.
    #[cfg(windows)]
    #[test]
    fn a_drive_without_the_room_is_told() {
        let mut config = Config::default();
        config.paths.cache_dir = PathBuf::from(r"C:\Mandy\cache");
        let first = needs(&config, PrepareState::NotPrepared);
        let short = |needs: &[(PathBuf, u64)], c: u64, d: u64, there: u64| {
            short_of_room(needs, SPARE, |dir| Some(if dir.starts_with(r"D:\") { d } else { c }), |_| there)
        };
        let lacks = short(&first, 3 * GB, 0, 0).unwrap();
        assert_eq!((lacks.drive.as_str(), lacks.free), ("C:", 3 * GB));
        assert_eq!(lacks.needed.div_ceil(GB), 5, "{}", lacks.needed);
        assert!(short(&first, 4 * GB + GB / 2, 0, 0).is_some(), "it fits, and leaves nothing to Windows");
        assert_eq!(short(&first, 5 * GB, 0, 0), None);
        // A preparation cut short left most of it there.
        assert_eq!(short(&first, 3 * GB, 0, 2 * GB), None);
        assert!(short(&first, GB / 2, 0, 9 * GB).is_some_and(|lacks| lacks.needed == SPARE), "never less than the spare");
        // A drive that does not say has room; a start that prepares nothing, or may, needs none.
        assert_eq!(short_of_room(&first, SPARE, |_| None, |_| 0), None);
        for state in [PrepareState::Prepared, PrepareState::Unknown] {
            assert!(needs(&config, state).is_empty());
        }
        let again = needs(&config, PrepareState::NewDriver);
        assert_eq!(short(&again, 3 * GB, 0, 0).map(|lacks| lacks.needed), Some(PIPELINES + SPARE));
        assert!(needs(&Config::default(), PrepareState::NotPrepared).is_empty(), "no cache folder chosen");
    }

    /// The pipelines may be kept on another drive: each drive has its own part.
    #[cfg(windows)]
    #[test]
    fn pipelines_kept_elsewhere_count_on_their_own_drive() {
        let data = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = PathBuf::from(r"C:\Mandy\cache");
        config.paths.data_dir = data.path().to_owned();
        let settings = settings::path(data.path());
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let at = |config: &Config| needs(config, PrepareState::NewDriver).remove(0).0;
        assert_eq!(at(&config), Path::new(r"C:\Mandy\cache\pipelines"));
        fs::write(&settings, "pipeline_cache_dir = default\n").unwrap();
        assert_eq!(at(&config), Path::new(r"C:\Mandy\cache\pipelines"));
        fs::write(&settings, "upscaler = dlss\npipeline_cache_dir = \"D:\\Mandy pipelines\"\n").unwrap();
        assert_eq!(at(&config), Path::new(r"D:\Mandy pipelines"));
        let lacks = short_of_room(&needs(&config, PrepareState::NotPrepared), SPARE, |dir| Some(if dir.starts_with(r"D:\") { GB } else { 9 * GB }), |_| 0);
        assert_eq!(lacks.map(|lacks| (lacks.drive, lacks.needed)), Some(("D:".into(), PIPELINES + SPARE)));
        config.launch.advanced = r"LEONIDA_PIPELINE_CACHE_DIR=E:\typed".into();
        assert_eq!(at(&config), Path::new(r"E:\typed"));
    }

    #[test]
    fn the_size_of_a_folder_counts_the_folders_in_it() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a/b")).unwrap();
        fs::write(dir.path().join("a/b/one"), [0; 30]).unwrap();
        fs::write(dir.path().join("two"), [0; 12]).unwrap();
        assert_eq!(size(dir.path()), 42);
        assert_eq!(size(&dir.path().join("none")), 0);
    }

    /// Said before the preparation, not after the crash.
    #[test]
    fn an_archive_whose_copy_did_not_finish_is_told_before_the_start() {
        let game = whole_game();
        let mut config = Config::default();
        config.paths.game_dir = game.path().to_owned();
        let told = check(&config, PrepareState::NotPrepared).short.unwrap();
        assert!(told.contains(".rpf (0.0 / "), "{told}");
        config.launch.advanced = "LEONIDA_SKIP_FILE_CHECK=1".into();
        assert_eq!(check(&config, PrepareState::NotPrepared).short, None);
    }

    /// The archives that are not there are asked about; another size, and what only the console reads, are not.
    #[test]
    fn only_archives_that_are_not_there_are_asked_about() {
        let game = whole_game();
        assert_eq!(of(game.path(), ""), clear(), "every file has another size, none is missing");
        for name in ["gameos.xvd", "xbs_logo_44.png", "Update.alignmentchunk"] {
            fs::remove_file(game.path().join(name)).unwrap();
        }
        assert_eq!(of(game.path(), ""), clear());
        for name in ["audio.rpf", "data/ttdb/ui/ttdb_ui.ttpf", "levels.rpf", "script.rpf"] {
            fs::remove_file(game.path().join(name)).unwrap();
        }
        let asked = of(game.path(), "");
        assert_eq!(asked.missing_count, 4);
        assert_eq!(asked.missing, ["audio.rpf", "data/ttdb/ui/ttdb_ui.ttpf", "levels.rpf"]);
        assert!(!asked.not_the_game, "it is the player's to say");
        assert_eq!(of(game.path(), "LEONIDA_SKIP_FILE_CHECK=1"), clear());
        // No game folder: the start itself says so.
        assert_eq!(of(Path::new(""), ""), clear());
    }

    /// The exe alone, as a player had it (108 files of 109 missing: 78 s of shaders, then a crash), a copy that stopped
    /// halfway, and the archive the game opens first.
    #[test]
    fn a_folder_without_the_game_in_it_starts_nothing() {
        let alone = tempfile::tempdir().unwrap();
        fs::write(alone.path().join(crate::config::GAME_EXE), b"1").unwrap();
        let check = of(alone.path(), "");
        assert!(check.not_the_game);
        assert_eq!((check.missing_count, check.archives), (diagnostics::archives(), diagnostics::archives()));
        let refused = diagnostics::play_gate(alone.path(), "").unwrap_err().to_string();
        let all = diagnostics::archives();
        assert!(refused.starts_with(&format!("{all} of the game's {all} data files are not in ")), "{refused}");
        assert!(!of(alone.path(), "LEONIDA_SKIP_FILE_CHECK=1").not_the_game, "the player's own word");
        assert!(diagnostics::play_gate(alone.path(), "LEONIDA_SKIP_FILE_CHECK=1").is_ok());

        let game = whole_game();
        fs::remove_file(game.path().join("appdata0.rpf")).unwrap();
        let check = of(game.path(), "");
        assert_eq!((check.missing_count, check.not_the_game), (1, true));

        let game = whole_game();
        let names: Vec<&str> = diagnostics::manifest()
            .iter()
            .map(|file| file.name.as_str())
            .filter(|name| diagnostics::is_archive(name) && *name != "appdata0.rpf")
            .collect();
        for (gone, name) in names.iter().enumerate() {
            fs::remove_file(game.path().join(name)).unwrap();
            assert_eq!(of(game.path(), "").not_the_game, (gone + 1) * 2 > all, "{} of {all}", gone + 1);
        }
    }
}
