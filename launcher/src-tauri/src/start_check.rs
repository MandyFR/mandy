//! What the player is asked, or told, before a game or a shader preparation starts.

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::Serialize;

use crate::{config::Config, diagnostics, page_file, process, runtimes, selfinstall, settings, stats::PrepareState};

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
    /// The drive that has not the room for the preparation this start begins with.
    room: Option<Room>,
    /// What Windows lacks to give the game its memory.
    memory: Option<page_file::Short>,
    /// The runtime packages' DLLs that went, often to an antivirus' quarantine: what needs them stays off in the game.
    gone: Vec<runtimes::Gone>,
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
    let missing = missing_archives(&config.paths.game_dir, &config.launch.advanced);
    StartCheck {
        missing_count: missing.len(),
        missing: missing.into_iter().take(NAMED).collect(),
        room: short_of_room(&needs(config, state), selfinstall::free_bytes, size),
        memory: page_file::short(),
        gone: process::runtime_dir(&config.paths.leonida_exe)
            .map(|root| runtimes::gone(&root, &config.paths.game_dir))
            .unwrap_or_default(),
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
/// counts, and is only looked at when the drive is short.
fn short_of_room(
    needs: &[(PathBuf, u64)],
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
        let free = free(&needs[0].0).filter(|free| *free < whole + SPARE)?;
        let there: u64 = needs.iter().map(|(dir, bytes)| size(dir).min(*bytes)).sum();
        let needed = whole - there + SPARE;
        (free < needed).then_some(Room { drive, free, needed })
    })
}

fn drive_of(path: &Path) -> String {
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

/// The archives of the package that are not in the game's folder. Its other files are the console's own, and one of
/// another size is another packaging's: those are only noted in the log (`diagnostics::play_gate`).
fn missing_archives(game_dir: &Path, advanced: &str) -> Vec<String> {
    let archive = |name: &str| name.ends_with(".rpf") || name.ends_with(".ttpf");
    let (_, problems) = diagnostics::size_summary(game_dir, advanced);
    problems.into_iter().filter(|file| file.kind == "missing" && archive(&file.name)).map(|file| file.name).collect()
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
        // (The memory of the PC the tests run on is not theirs to say.)
        StartCheck { memory: None, ..check(&config, PrepareState::Prepared) }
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
            short_of_room(needs, |dir| Some(if dir.starts_with(r"D:\") { d } else { c }), |_| there)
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
        assert_eq!(short_of_room(&first, |_| None, |_| 0), None);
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
        let lacks = short_of_room(&needs(&config, PrepareState::NotPrepared), |dir| Some(if dir.starts_with(r"D:\") { GB } else { 9 * GB }), |_| 0);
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

    /// The archives that are not there are asked about; another size, and what only the console reads, are not.
    #[test]
    fn only_archives_that_are_not_there_are_asked_about() {
        let game = whole_game();
        assert_eq!(of(game.path(), ""), StartCheck::default(), "every file has another size, none is missing");
        for name in ["gameos.xvd", "xbs_logo_44.png", "Update.alignmentchunk"] {
            fs::remove_file(game.path().join(name)).unwrap();
        }
        assert_eq!(of(game.path(), ""), StartCheck::default());
        for name in ["audio.rpf", "data/ttdb/ui/ttdb_ui.ttpf", "levels.rpf", "script.rpf"] {
            fs::remove_file(game.path().join(name)).unwrap();
        }
        let asked = of(game.path(), "");
        assert_eq!(asked.missing_count, 4);
        assert_eq!(asked.missing, ["audio.rpf", "data/ttdb/ui/ttdb_ui.ttpf", "levels.rpf"]);
        assert_eq!(of(game.path(), "LEONIDA_SKIP_FILE_CHECK=1"), StartCheck::default());
        // No game folder: the start itself says so.
        assert_eq!(of(Path::new(""), ""), StartCheck::default());
    }
}
