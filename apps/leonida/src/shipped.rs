//! `leonida shipped-pipelines`: the pipeline list shipped with leonida
//! (`leonida_gpu::pipeline::shipped`), made from the earlier line's recipes
//! (`convert`) and put into a player's lists ([`import`]) before the first
//! start, so that a fresh install knows every pipeline before the title runs.
//! The containers its records name are found by hash in the player's own
//! copy of the title (its `shaders.rpf`, then its executables): the
//! pipelines are made from the player's files on the player's card.
//!
//! The list is looked for beside the executable (a package's `bin\`), then
//! in the source tree's `pipelines\` ([`locate`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result};
use clap::Subcommand;
use leonida_gpu::pipeline::shipped::{self, FILE_NAME, Import, Imported};

use crate::shader::{MAX_FILE, sources};

/// The title's shader archive, in its folder.
const ARCHIVE: &str = "shaders.rpf";

/// `leonida shipped-pipelines` actions.
#[derive(Subcommand)]
pub(crate) enum Action {
    /// Make the shipped list from the earlier line's `pipeline-recipes.bin`;
    /// every record's key is worked out again and must be the recipe's.
    Convert {
        /// The earlier line's `pipeline-recipes.bin`.
        from: PathBuf,
        /// The list to write (the source tree's `pipelines\shipped-pipelines.bin`).
        to: PathBuf,
    },
    /// Put the shipped list into a player's lists: the records they lack,
    /// with the containers those name, found in the game's files. Run while
    /// no game uses that pipelines folder.
    Import(Where),
    /// Count what an import would do, writing nothing.
    Check(Where),
}

/// Which game, pipelines folder and list an import or check takes.
#[derive(clap::Args)]
pub(crate) struct Where {
    /// The game's folder or its executable. Default: `LEONIDA_GAME_DIR`.
    game: Option<PathBuf>,
    /// The pipelines folder (the lists beside the blobs). Default:
    /// `LEONIDA_PIPELINE_CACHE_DIR`, else the cache's `pipelines` (a
    /// `pipeline_cache_dir` in the settings file is not read here: name it).
    #[arg(long)]
    pipelines: Option<PathBuf>,
    /// The shipped list. Default: beside the executable, else the source tree's.
    #[arg(long)]
    list: Option<PathBuf>,
}

impl Where {
    /// The list given (`None`: [`locate`] it), the pipelines folder, the game.
    fn resolve(self) -> Result<(Option<PathBuf>, PathBuf, PathBuf)> {
        let cfg = leonida_core::Config::load()?;
        let game = match self.game {
            Some(game) => game,
            None => cfg.game_dir.clone().context("no game folder given and LEONIDA_GAME_DIR is not set")?,
        };
        let env = std::env::var_os("LEONIDA_PIPELINE_CACHE_DIR");
        let pipelines = match (self.pipelines, leonida_core::config::pipelines_override(env.as_deref(), None)) {
            (Some(dir), _) | (None, Some((dir, _))) => dir,
            (None, None) => cfg.cache_subdir("pipelines")?,
        };
        Ok((self.list, pipelines, game))
    }
}

/// Where the list is looked for, in order, from the executable's folder:
/// beside it (a package), then the source tree's `pipelines\` (a build from
/// a checkout, wherever its target folder is).
fn candidates(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("pipelines").join(FILE_NAME);
    exe_dir.map(|dir| dir.join(FILE_NAME)).into_iter().chain([tree]).collect()
}

/// The shipped list: the first of [`candidates`] that is a file.
pub(crate) fn locate() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    candidates(exe.as_deref().and_then(Path::parent)).into_iter().find(|path| path.is_file())
}

/// Before the first start plans: puts the shipped list ([`locate`]) into the
/// lists in `pipelines` (the folder the game keeps them in), the containers
/// its records need taken from the files of `game` (the title's folder or
/// executable). `None` when no list is found. Run while no game uses
/// `pipelines`; a later run has nothing to do but read the lists.
pub(crate) fn import(pipelines: &Path, game: &Path) -> Result<Option<Imported>> {
    let Some(list) = locate() else { return Ok(None) };
    import_from(&list, pipelines, game).map(Some)
}

/// [`import`] of the list at `list`.
pub(crate) fn import_from(list: &Path, pipelines: &Path, game: &Path) -> Result<Imported> {
    leonida_core::ensure_outside_repo(pipelines)?;
    let import = plan(list, pipelines)?;
    let what = || format!("adding the shipped list to the lists in {}", pipelines.display());
    if import.still_needed() == 0 {
        return import.finish().with_context(what);
    }
    let files = game_files(game)?;
    let import = Mutex::new(import);
    let failed = Mutex::new(None);
    each_container(&files, &|bytes| {
        let short = shipped::short_of(bytes);
        let mut import = lock(&import);
        if import.needs(short)
            && let Err(e) = import.take(bytes)
        {
            *lock(&failed) = Some(e);
            return false;
        }
        import.still_needed() > 0
    })?;
    if let Some(e) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e).with_context(what);
    }
    import.into_inner().unwrap_or_else(|e| e.into_inner()).finish().with_context(what)
}

/// What [`import_from`] would do; writes nothing.
pub(crate) fn check_from(list: &Path, pipelines: &Path, game: &Path) -> Result<Imported> {
    let import = plan(list, pipelines)?;
    let found = Mutex::new(HashSet::new());
    if import.still_needed() > 0 {
        let files = game_files(game)?;
        each_container(&files, &|bytes| {
            let short = shipped::short_of(bytes);
            let mut found = lock(&found);
            if import.needs(short) {
                found.insert(short);
            }
            found.len() < import.still_needed()
        })?;
    }
    Ok(import.dry(&found.into_inner().unwrap_or_else(|e| e.into_inner())))
}

fn plan(list: &Path, pipelines: &Path) -> Result<Import> {
    let shipped = std::fs::read(list).with_context(|| format!("reading {}", list.display()))?;
    Import::plan(pipelines, shipped)
        .with_context(|| format!("reading {} and the lists in {}", list.display(), pipelines.display()))
}

/// The files the containers are looked for in: the title's shader archive,
/// then its executables. Without the archive, an error: a wrong folder
/// would otherwise note every record as missing.
fn game_files(game: &Path) -> Result<Vec<PathBuf>> {
    let folder = if game.is_file() { game.parent().unwrap_or(Path::new(".")) } else { game };
    let archive = folder.join(ARCHIVE);
    anyhow::ensure!(
        archive.is_file(),
        "no {ARCHIVE} in {}: the containers of the shipped pipelines are looked for in the game's folder",
        folder.display()
    );
    let mut programs: Vec<PathBuf> = std::fs::read_dir(folder)
        .with_context(|| format!("listing {}", folder.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .collect();
    programs.sort();
    Ok(std::iter::once(archive).chain(programs).collect())
}

/// Hands each container of `files` to `offer`, on every core, until it
/// answers that none is wanted any more.
fn each_container(files: &[PathBuf], offer: &(dyn Fn(&[u8]) -> bool + Sync)) -> Result<()> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let stop = AtomicBool::new(false);
    for path in files {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if std::fs::metadata(path).map_or(0, |m| m.len()) > MAX_FILE {
            continue;
        }
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let jobs = sources(&data);
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads.min(jobs.len()) {
                s.spawn(|| {
                    while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Some(bytes) = job.bytes()
                            && !offer(&bytes)
                        {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                });
            }
        });
    }
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn not_found() -> String {
    format!("no {FILE_NAME} beside the executable or in the source tree (--list names one)")
}

/// `leonida shipped-pipelines convert`.
fn convert(from: &Path, to: &Path) -> Result<()> {
    let old = std::fs::read(from).with_context(|| format!("reading {}", from.display()))?;
    let (list, c) = shipped::convert(&old)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("converting {}", from.display()))?;
    // Written beside, then renamed: a list cut short is never read.
    let part = to.with_extension("part");
    std::fs::write(&part, &list).with_context(|| format!("writing {}", part.display()))?;
    std::fs::rename(&part, to).with_context(|| format!("writing {}", to.display()))?;
    println!(
        "{} recipes: {} masked twins dropped, {} depth-bounds-always left out; {} keys worked out again as the \
         recipe's, {} otherwise (left out); {} records written to {} ({} bytes), naming {} containers",
        c.read,
        c.masked,
        c.depth_bounds_always,
        c.keys_matched,
        c.keys_mismatched,
        c.written,
        to.display(),
        list.len(),
        c.containers
    );
    Ok(())
}

/// `leonida shipped-pipelines`.
pub(crate) fn run(action: Action) -> Result<()> {
    let began = std::time::Instant::now();
    match action {
        Action::Convert { from, to } => convert(&from, &to)?,
        Action::Import(at) => {
            let (list, pipelines, game) = at.resolve()?;
            let done = match list {
                Some(list) => import_from(&list, &pipelines, &game)?,
                None => import(&pipelines, &game)?.with_context(not_found)?,
            };
            println!("{done} (into {})", pipelines.display());
        }
        Action::Check(at) => {
            let (list, pipelines, game) = at.resolve()?;
            let list = list.or_else(locate).with_context(not_found)?;
            let would = check_from(&list, &pipelines, &game)?;
            println!("check, nothing written: {would} ({} against {})", list.display(), pipelines.display());
        }
    }
    println!("{:.1} s", began.elapsed().as_secs_f64());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use leonida_gpu::pipeline::shipped::{FILE_NAME, short_of};

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "leonida-shipped-app-{tag}-{}-{}-{seq}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A hand-made container stand-in, never a title's shader: a container
    /// header with no parts, then `text`.
    fn container(text: &[u8]) -> Vec<u8> {
        let total = 32 + text.len();
        let mut c = b"DXBC".to_vec();
        c.extend([0x11; 16]);
        c.extend([1, 0, 0, 0]);
        c.extend((total as u32).to_le_bytes());
        c.extend(0u32.to_le_bytes());
        c.extend(text);
        c
    }

    /// A list of compute creations naming `containers`, as the game lists
    /// them: per record one shader (stage 5) by its short hash, no stream.
    fn list_naming(containers: &[&[u8]]) -> Vec<u8> {
        let mut list = b"VICPSOS1".to_vec();
        for c in containers {
            let mut body = vec![1, 5];
            body.extend(short_of(c).to_le_bytes());
            body.push(0);
            list.extend((body.len() as u32).to_le_bytes());
            list.extend(body);
        }
        list
    }

    /// The containers a store holds.
    fn stored(path: &Path) -> HashSet<Vec<u8>> {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..8], b"VICPSHD1");
        let mut rest = &bytes[8..];
        let mut all = HashSet::new();
        while !rest.is_empty() {
            let len = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
            all.insert(rest[4..4 + len].to_vec());
            rest = &rest[4 + len..];
        }
        all
    }

    /// A game folder with its shader archive (two containers among other
    /// bytes) and an executable holding a third.
    fn game_with(rpf: &[&[u8]], exe: &[u8]) -> PathBuf {
        let game = temp_dir("game");
        let mut archive = b"9FPR other archive bytes ".to_vec();
        for c in rpf {
            archive.extend(*c);
            archive.extend(b" between entries ");
        }
        std::fs::write(game.join("shaders.rpf"), archive).unwrap();
        let mut program = b"MZ program bytes ".to_vec();
        program.extend(exe);
        std::fs::write(game.join("title.exe"), program).unwrap();
        game
    }

    #[test]
    fn the_actions_take_their_paths() {
        use clap::Parser;
        for args in [
            &["leonida", "shipped-pipelines", "convert", "old.bin", "new.bin"][..],
            &["leonida", "shipped-pipelines", "import", "--pipelines", "p", "--list", "l", "game"],
            &["leonida", "shipped-pipelines", "import"],
            &["leonida", "shipped-pipelines", "check", "game"],
        ] {
            assert!(crate::Cli::try_parse_from(args).is_ok(), "{args:?}");
        }
        assert!(crate::Cli::try_parse_from(["leonida", "shipped-pipelines", "convert", "old.bin"]).is_err());
    }

    #[test]
    fn the_list_is_looked_for_beside_the_executable_then_in_the_source_tree() {
        let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("pipelines").join(FILE_NAME);
        let exe_dir = Path::new("C:\\Games\\Leonida\\bin");
        assert_eq!(candidates(Some(exe_dir)), [exe_dir.join(FILE_NAME), tree.clone()]);
        assert_eq!(candidates(None), [tree]);
    }

    /// The containers the shipped records need are taken from the game's
    /// archive, then from its executables; one found nowhere leaves its
    /// record out, noted, and the next import passes over it. A check
    /// counts the same and writes nothing.
    #[test]
    fn the_finder_takes_the_containers_the_records_need_from_the_games_files() {
        let (in_archive, unneeded, in_exe, nowhere) = (
            container(b"hand-made stand-in kept in the archive"),
            container(b"hand-made stand-in no record names"),
            container(b"hand-made stand-in kept in the executable"),
            container(b"hand-made stand-in found nowhere"),
        );
        let game = game_with(&[&unneeded, &in_archive], &in_exe);
        let work = temp_dir("work");
        let list = work.join(FILE_NAME);
        std::fs::write(&list, list_naming(&[&in_archive, &in_exe, &nowhere])).unwrap();
        let pipelines = work.join("pipelines");
        let expected = Imported { shipped: 3, wanted: 3, needed: 3, containers: 2, added: 2, missing: 1, ..Imported::default() };
        assert_eq!(check_from(&list, &pipelines, &game).unwrap(), expected);
        assert!(!pipelines.exists(), "a check writes nothing");
        assert_eq!(import_from(&list, &pipelines, &game).unwrap(), expected);
        assert_eq!(stored(&pipelines.join("created-shaders.bin")), HashSet::from([in_archive, in_exe]));
        assert_eq!(
            import_from(&list, &pipelines, &game.join("title.exe")).unwrap(),
            Imported { shipped: 3, known: 2, missing_before: 1, ..Imported::default() }
        );
        let _ = std::fs::remove_dir_all(&game);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Without the game's shader archive nothing is looked for and nothing
    /// is noted: the next import looks again.
    #[test]
    fn a_folder_without_the_shader_archive_is_refused_and_nothing_is_noted() {
        let game = temp_dir("no-archive");
        let work = temp_dir("work-no-archive");
        let list = work.join(FILE_NAME);
        std::fs::write(&list, list_naming(&[&container(b"hand-made stand-in")])).unwrap();
        let pipelines = work.join("pipelines");
        let refused = import_from(&list, &pipelines, &game).unwrap_err();
        assert!(format!("{refused:#}").contains("shaders.rpf"), "{refused:#}");
        assert!(!pipelines.join("shipped-missing.txt").exists());
        let _ = std::fs::remove_dir_all(&game);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// The earlier line's recipes convert again to the list in the source
    /// tree, byte for byte, every key worked out again as the recipe's.
    /// `LEONIDA_OLD_RECIPES`: that line's `pipeline-recipes.bin`.
    #[test]
    #[ignore = "needs the earlier line's pipeline-recipes.bin (LEONIDA_OLD_RECIPES)"]
    fn the_earlier_recipes_convert_to_the_list_in_the_source_tree() {
        let old = std::fs::read(std::env::var_os("LEONIDA_OLD_RECIPES").expect("LEONIDA_OLD_RECIPES")).unwrap();
        let began = std::time::Instant::now();
        let (list, counts) = leonida_gpu::pipeline::shipped::convert(&old).unwrap();
        println!("{counts:?}, {} bytes, {:.1} s", list.len(), began.elapsed().as_secs_f64());
        assert_eq!(counts.keys_mismatched, 0);
        assert_eq!(list, std::fs::read(&candidates(None)[0]).unwrap(), "the list in the source tree");
    }

    /// A fresh install: the player's game holds the containers the shipped
    /// list names. Reads the game only and writes nothing.
    /// `LEONIDA_GAME_DIR`: the player's game folder; with
    /// `LEONIDA_SHIPPED_PLAYER_PIPELINES`, also counted against a player's
    /// own pipelines folder (read only too).
    #[test]
    #[ignore = "reads the player's game (LEONIDA_GAME_DIR), read only"]
    fn the_players_game_holds_the_containers_of_the_shipped_list() {
        let game = leonida_core::Config::load().unwrap().game_dir.expect("LEONIDA_GAME_DIR");
        let list = &candidates(None)[0];
        let fresh = temp_dir("fresh-install").join("pipelines");
        let began = std::time::Instant::now();
        let counts = check_from(list, &fresh, &game).unwrap();
        println!("fresh install: {counts} ({counts:?}), {:.1} s", began.elapsed().as_secs_f64());
        assert!(!fresh.exists(), "a check writes nothing");
        assert!(counts.containers > 0);
        if let Some(player) = std::env::var_os("LEONIDA_SHIPPED_PLAYER_PIPELINES") {
            let player = PathBuf::from(player);
            let before = std::fs::metadata(player.join("created-pipelines.bin")).map(|m| m.len()).ok();
            let began = std::time::Instant::now();
            let counts = check_from(list, &player, &game).unwrap();
            println!("against a player's lists: {counts} ({counts:?}), {:.1} s", began.elapsed().as_secs_f64());
            assert_eq!(std::fs::metadata(player.join("created-pipelines.bin")).map(|m| m.len()).ok(), before);
        }
    }

    /// The pipelines folder takes containers of the game: never one inside
    /// the source tree.
    #[test]
    fn a_pipelines_folder_inside_the_source_tree_is_refused() {
        let work = temp_dir("work-in-tree");
        let list = work.join(FILE_NAME);
        std::fs::write(&list, list_naming(&[&container(b"hand-made stand-in")])).unwrap();
        let inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("target-shipped-test");
        assert!(import_from(&list, &inside, &work).is_err());
        assert!(!inside.exists());
        let _ = std::fs::remove_dir_all(&work);
    }
}
