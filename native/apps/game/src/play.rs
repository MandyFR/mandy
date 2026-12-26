//! `leonida-native play <the game's exe>`: everything between "the player wants this engine" and the game's own window. What this engine needs of the
//! game is made on the player's PC and lies in the cache, never beside the programs that are given out: it is the player's own game.
//!
//! In this order, each a reason to stay with the other engine if it cannot be ([`CANNOT`]):
//!
//! 1. the parts of this engine are there; 2. the game is the one version all of it is for; 3. nobody plays already; 4. a card of this PC can do what is
//!    asked of it; 5. the disk has room; 6. `render.pack`, the game's programs for this kind of card, is made once (minutes: `make-pack`, the one way to
//!    what lies in `pack/`); 7. the game's program is made into one Windows starts; 8. it runs. Its own window shows how far its pipelines are.
//!
//! The list of those comes from the one shipped beside `leonida.exe` ([`list`]). Without it the game plays all the same, and compiles in play.
use std::io::Write as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use leonida_native_pc::{render, title};

/// What `play` ends with when the game did not begin: whoever asked goes on without this engine. The last line says why, behind [`WHY`].
const CANNOT: u8 = 77;
/// In front of the one line with the reason. (`apps/leonida/src/native.rs` of the repository looks for it.)
const WHY: &str = "native: not here: ";

/// The program made out of the game's. (NVIDIA's driver keeps its settings by this name.)
const PROGRAM: &str = "leonida-native-game.exe";
const LIBRARY: &str = "leonida_native.dll";
const MAKER: &str = "make-pack.exe";
const RUNTIME: &str = "D3D12/D3D12Core.dll";
const PACK: &str = "render.pack";
/// Another number, and every player's pack is made again.
const PACK_IS: u32 = 1;
/// What the program's log says once all of ours is in place.
const BEGINS: &str = "everything is in place; the game begins";

const GIB: u64 = 1 << 30;
/// The pack at the most, with what it is made from piece by piece; the pipelines with what the driver and Windows keep of them; and what is left alone.
const ROOM: [u64; 3] = [2 * GIB, 7 * GIB, 2 * GIB];

type Said<T> = Result<T, String>;

/// Where everything is.
struct Folders {
    /// The programs that are given out: this one's.
    here: PathBuf,
    /// What is made for the player, in the cache.
    made: PathBuf,
    /// The player's settings, saves and what says that somebody plays.
    data: PathBuf,
    log: PathBuf,
    config: leonida_native_core::Config,
}

pub fn play(exe: &Path) -> u8 {
    match begin(exe) {
        Ok(ended) => ended,
        Err(why) => {
            println!("{WHY}{why}");
            CANNOT
        }
    }
}

fn of(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

fn begin(exe: &Path) -> Said<u8> {
    let exe = &std::path::absolute(exe).map_err(|e| of(exe, e))?;
    let at = folders()?;
    let parts = parts(&at.here)?;
    let build = blake3::hash(&std::fs::read(exe).map_err(|e| of(exe, e))?).to_hex();
    if build.as_str() != title::BUILD {
        return Err(format!("this is another version of the game than this engine is for (BLAKE3 {build})"));
    }
    if somebody_plays(&at.data) {
        return Err("the game is running already".into());
    }
    let card = render::enough()?;
    println!("native: {}, programs for {}", card.name, card.kind);
    if !card.in_place {
        println!("native: no Resizable BAR: what the processor writes goes to the card by copies, which is slower");
    }
    if let Some(gib) = short_of_memory(card.memory) {
        println!("native: this card has {gib} GB: nobody has measured this engine on so little yet");
    }

    let put = |from: &Path, name: &str| -> Said<()> {
        let to = at.made.join(name);
        std::fs::create_dir_all(to.parent().unwrap_or(&at.made)).map_err(|e| of(&to, e))?;
        let is = std::fs::read(from).map_err(|e| of(from, e))?;
        if std::fs::read(&to).ok().as_deref() != Some(&is) {
            std::fs::write(&to, is).map_err(|e| of(&to, e))?;
        }
        Ok(())
    };
    put(&parts.library, LIBRARY)?;
    put(&parts.runtime, RUNTIME)?;
    let game = exe.parent().ok_or("the game's folder")?;
    let made_for = format!("{build} {} {PACK_IS}", card.kind);
    let has_pack = pack_is_there(&at.made, &made_for);
    let has_pipelines = at.config.cache_dir.join("pipelines").is_dir();
    room(&at.made, u64::from(!has_pack) * ROOM[0] + u64::from(!has_pipelines) * ROOM[1])?;
    if !has_pack {
        make_pack(&parts.maker, game, &at.made, &card.kind, &made_for)?;
    }
    let program = at.made.join(PROGRAM);
    super::make(exe, &program, option_env!("LEONIDA_NATIVE_BUILD_ID").unwrap_or("dev"))?;
    settings(&at.data);
    list(&at.here, &at.made);
    keep_saves(&at.data).map_err(|e| format!("the saves could not be copied first, and without that this engine does not touch them: {e}"))?;
    run(&at, &program, game)
}

fn folders() -> Said<Folders> {
    let here = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).ok_or("this program does not know where it is")?;
    // (`leonida.exe` says where the player keeps things; without it they are where it has them by itself.)
    let config = leonida_native_core::Config::load().map_err(|e| format!("{e:#}"))?;
    let made = config.cache_subdir("program").map_err(|e| format!("{e:#}"))?;
    let data = config.data_subdir(&format!("{:08X}", title::ID)).map_err(|e| format!("{e:#}"))?;
    let log = match std::env::var_os("LEONIDA_NATIVE_LOG_FILE").filter(|v| !v.is_empty()) {
        Some(log) => log.into(),
        None => config.cache_subdir("logs").map_err(|e| format!("{e:#}"))?.join("native.log"),
    };
    Ok(Folders { here, made, data, log, config })
}

struct Parts {
    library: PathBuf,
    maker: PathBuf,
    runtime: PathBuf,
}

/// What this engine consists of, beside this program. (Microsoft's runtime may be the one beside `leonida.exe`, one folder above.)
fn parts(here: &Path) -> Said<Parts> {
    let there = |all: &[PathBuf]| all.iter().find(|p| p.is_file()).cloned().ok_or_else(|| format!("{} is missing", all[0].display()));
    Ok(Parts {
        library: there(&[here.join(LIBRARY)])?,
        maker: there(&[here.join(MAKER)])?,
        runtime: there(&[here.join(RUNTIME), here.join("..").join(RUNTIME)])?,
    })
}

/// Whether somebody plays with these saves: this engine keeps the file `playing` to itself (`system/alone.rs`), and the other one holds it open.
fn somebody_plays(data: &Path) -> bool {
    const HELD: i32 = 32; // ERROR_SHARING_VIOLATION
    let playing = data.join("playing");
    playing.is_file() && std::fs::File::options().write(true).share_mode(0).open(playing).is_err_and(|e| e.raw_os_error() == Some(HELD))
}

fn short_of_memory(bytes: u64) -> Option<u64> {
    (bytes < 10 * GIB).then(|| bytes.div_ceil(GIB))
}

fn free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: a path with its end, and a place for the answer.
    let known = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0;
    known.then_some(free)
}

fn room(folder: &Path, needs: u64) -> Said<()> {
    let needs = if needs == 0 { return Ok(()) } else { needs + ROOM[2] };
    match free(folder) {
        Some(free) if free < needs => Err(format!("getting ready takes {} GB on the disk of {}, and {} are free", needs / GIB, folder.display(), free / GIB)),
        _ => Ok(()),
    }
}

fn note(made: &Path) -> PathBuf {
    made.join("render.pack.from")
}

/// A whole pack for this game and card. (Where the engine finds that it came to harm on the disk, it puts a word beside it.)
fn pack_is_there(made: &Path, made_for: &str) -> bool {
    let Ok(pack) = std::fs::metadata(made.join(PACK)) else { return false };
    !made.join("render.pack.damaged").exists() && std::fs::read_to_string(note(made)).is_ok_and(|n| n.trim() == format!("{made_for} {}", pack.len()))
}

/// The game's programs, out of the player's own files. What is begun is kept, and the next time goes on there.
fn make_pack(maker: &Path, game: &Path, made: &Path, kind: &str, made_for: &str) -> Said<()> {
    println!("native: the game's shaders are made ready for this card, once: this takes minutes");
    let _ = std::io::stdout().flush();
    let (pack, new) = (made.join(PACK), made.join("render.pack.part"));
    let began = Instant::now();
    // (One thread is left to whatever else the player does meanwhile.)
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1);
    let ended = Command::new(maker)
        .args([game, &new])
        .args(["--threads", &threads.to_string(), "--card", kind])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| of(maker, e))?;
    if !ended.success() {
        return Err(format!("the game's shaders were not made ready ({ended})"));
    }
    for old in [note(made), made.join("render.pack.damaged")] {
        let _ = std::fs::remove_file(old);
    }
    std::fs::rename(&new, &pack).map_err(|e| of(&pack, e))?;
    let bytes = std::fs::metadata(&pack).map_err(|e| of(&pack, e))?.len();
    std::fs::write(note(made), format!("{made_for} {bytes}")).map_err(|e| of(&note(made), e))?;
    println!("native: ready in {} s, {} MB", began.elapsed().as_secs(), bytes >> 20);
    Ok(())
}

/// The pipelines to compile before play, out of the list shipped beside `leonida.exe` (or beside this program). One that is right already is not
/// touched. Whatever goes wrong is said, and keeps nobody from playing: what is not listed is compiled when it is first drawn with.
fn list(here: &Path, made: &Path) {
    const SHIPPED: &str = "pipeline-recipes.bin";
    let shipped = [here.join(SHIPPED), here.join("..").join(SHIPPED)].into_iter().find(|p| p.is_file());
    let came = shipped.ok_or_else(|| format!("{SHIPPED} is missing")).and_then(|shipped| leonida_native_recipes::make(&shipped, &made.join("render.pipelines")));
    match came {
        Ok((turned, new)) => println!("native: the list of pipelines {}: {turned}", if new { "is made" } else { "is there" }),
        Err(why) => println!("native: no new list of pipelines, so more of them are compiled in play: {why}"),
    }
}

/// The first time, the player's settings are those of the other engine. From then on each has its own.
fn settings(data: &Path) {
    let (ours, theirs) = (data.join("native-settings.ini"), data.join("settings.ini"));
    if !ours.exists() && theirs.is_file() {
        let _ = std::fs::copy(theirs, ours);
    }
}

/// Copies of the saves as they were before this engine had them, the newest [`COPIES`]. The other engine reads and writes the same folders, and nobody has
/// played long enough with the two in turn to say that nothing is ever lost.
const BEFORE: &str = "saves-before-native";
const COPIES: usize = 3;

fn keep_saves(data: &Path) -> std::io::Result<()> {
    let from = data.join("saves");
    if !from.is_dir() {
        return Ok(());
    }
    let all = data.join(BEFORE);
    std::fs::create_dir_all(&all)?;
    let numbered = || -> std::io::Result<Vec<u64>> {
        let mut numbers: Vec<u64> = std::fs::read_dir(&all)?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
        numbers.sort_unstable();
        Ok(numbers)
    };
    let (before, new) = (numbered()?, all.join("being-copied"));
    // (Whole or not at all: it has its number only then.)
    match std::fs::remove_dir_all(&new) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => copy(&from, &new)?,
    }
    std::fs::rename(&new, all.join((before.last().unwrap_or(&0) + 1).to_string()))?;
    let numbers = numbered()?;
    for old in &numbers[..numbers.len().saturating_sub(COPIES)] {
        // (One too many does no harm.)
        let _ = std::fs::remove_dir_all(all.join(old.to_string()));
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() { copy(&entry.path(), &to)? } else { _ = std::fs::copy(entry.path(), to)? }
    }
    Ok(())
}

/// Runs the game to its end. An error: it ended before it began.
fn run(at: &Folders, program: &Path, game: &Path) -> Said<u8> {
    let _ = std::fs::create_dir_all(at.log.parent().unwrap_or(&at.made));
    let _ = std::fs::remove_file(&at.log);
    let mut run = Command::new(program);
    run.current_dir(&at.made).envs([
        ("LEONIDA_NATIVE_GAME_DIR", game),
        ("LEONIDA_NATIVE_LOG_FILE", &at.log),
        ("LEONIDA_NATIVE_CACHE_DIR", &at.config.cache_dir),
        ("LEONIDA_NATIVE_DATA_DIR", &at.config.data_dir),
    ]);
    if std::env::var_os("LEONIDA_NATIVE_DSTORAGE_CACHE_GB").is_none() {
        // Unpacked textures are kept on the disk to save the processor work: only where there is plenty.
        run.env("LEONIDA_NATIVE_DSTORAGE_CACHE_GB", unpacked(free(&at.made).unwrap_or(0)).to_string());
    }
    println!("native: {}, its log: {}", program.display(), at.log.display());
    let _ = std::io::stdout().flush();
    let mut child = run.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| of(program, e))?;
    let ended = loop {
        if let Some(ended) = child.try_wait().map_err(|e| of(program, e))? {
            break ended;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let said = std::fs::read(&at.log).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default();
    outcome(ended, &said)
}

/// So many GB, of a disk with so many bytes free.
fn unpacked(free: u64) -> u64 {
    (free / GIB).saturating_sub(40).div_euclid(2).min(20)
}

fn outcome(ended: ExitStatus, log: &str) -> Said<u8> {
    let why = || {
        let after = |line: &str| ["the game cannot start: ", "the game ends here: "].iter().find_map(|mark| Some(line.split_once(mark)?.1.trim().to_owned()));
        log.lines().rev().find_map(after)
    };
    match (ended.success(), log.contains(BEGINS)) {
        (true, _) => Ok(0),
        // (It was played: starting the other engine now would only surprise.)
        (false, true) => {
            println!("native: the game ended with {ended}{}", why().map_or(String::new(), |why| format!(": {why}")));
            Ok(1)
        }
        (false, false) => Err(why().unwrap_or_else(|| format!("the game's program ended before it began ({ended})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let at = std::env::temp_dir().join(format!("leonida-native-play-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Scratch(at)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_part_is_named() {
        let at = Scratch::new("parts");
        let here = at.0.join("native");
        std::fs::create_dir_all(at.0.join("D3D12")).unwrap();
        std::fs::create_dir_all(&here).unwrap();
        assert!(parts(&here).is_err_and(|why| why.contains(LIBRARY)));
        std::fs::write(here.join(LIBRARY), b"").unwrap();
        std::fs::write(here.join(MAKER), b"").unwrap();
        assert!(parts(&here).is_err_and(|why| why.contains("D3D12Core.dll")));
        std::fs::write(at.0.join(RUNTIME), b"").unwrap();
        assert!(parts(&here).is_ok_and(|p| p.runtime.is_file()));
    }

    #[test]
    fn a_pack_counts_only_whole_and_for_this_game_and_card() {
        let at = Scratch::new("pack");
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"));
        std::fs::write(at.0.join(PACK), b"12345").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"), "without a note nobody knows what it is for");
        std::fs::write(note(&at.0), "game nvidia-32 1 5").unwrap();
        assert!(pack_is_there(&at.0, "game nvidia-32 1") && !pack_is_there(&at.0, "game amd-64-later 1") && !pack_is_there(&at.0, "game nvidia-32 2"));
        std::fs::write(at.0.join(PACK), b"123").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"), "cut short");
        std::fs::write(at.0.join(PACK), b"12345").unwrap();
        std::fs::write(at.0.join("render.pack.damaged"), b"").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"));
    }

    #[test]
    fn two_games_do_not_play_with_the_same_saves() {
        let at = Scratch::new("playing");
        assert!(!somebody_plays(&at.0));
        let playing = at.0.join("playing");
        // As this engine holds it, and as the other one does: that one lets others of its kind in.
        for share in [0, 3] {
            let held = std::fs::File::options().write(true).create(true).truncate(false).share_mode(share).open(&playing).unwrap();
            assert!(somebody_plays(&at.0), "share mode {share}");
            drop(held);
            assert!(!somebody_plays(&at.0), "a file that is only left over");
        }
    }

    #[test]
    fn a_game_that_never_began_leaves_it_to_the_other_engine() {
        use std::os::windows::process::ExitStatusExt as _;
        let [well, badly] = [0, 1].map(ExitStatus::from_raw);
        assert_eq!(outcome(well, ""), Ok(0));
        assert_eq!(outcome(badly, &format!("INFO {BEGINS}\nERROR the game ends here: the card was lost")), Ok(1));
        assert_eq!(outcome(badly, "ERROR the game cannot start: no card.\n"), Err("no card.".into()));
        assert!(outcome(badly, "").is_err_and(|why| why.contains("before it began")));
    }

    #[test]
    fn unpacked_textures_are_kept_only_where_there_is_plenty() {
        assert_eq!([0, 40, 44, 60, 500].map(|gib| unpacked(gib * GIB)), [0, 0, 2, 10, 20]);
        assert_eq!([8, 7, 10, 12].map(|gib| short_of_memory(gib * GIB)), [Some(8), Some(7), None, None]);
    }

    #[test]
    fn the_saves_are_copied_before_every_start_and_the_last_copies_stay() {
        let at = Scratch::new("saves");
        keep_saves(&at.0).unwrap();
        assert!(!at.0.join(BEFORE).exists(), "nobody has saved yet");
        let save = at.0.join("saves/user/config/one~1/v1/0");
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        for n in 1..=5 {
            std::fs::write(&save, n.to_string()).unwrap();
            // (A start that was ended in the middle of it.)
            std::fs::create_dir_all(at.0.join(BEFORE).join("being-copied/half")).unwrap();
            keep_saves(&at.0).unwrap();
        }
        let kept = |n: u32| std::fs::read_to_string(at.0.join(BEFORE).join(n.to_string()).join("user/config/one~1/v1/0")).ok();
        assert_eq!([1, 2, 3, 4, 5].map(kept), [None, None, Some("3".into()), Some("4".into()), Some("5".into())]);
        assert_eq!(std::fs::read_to_string(&save).unwrap(), "5");
        assert_eq!(std::fs::read_dir(at.0.join(BEFORE)).unwrap().count(), COPIES);
    }

    #[test]
    fn without_a_list_of_pipelines_the_game_plays_all_the_same() {
        let at = Scratch::new("list");
        let (here, made) = (at.0.join("native"), at.0.join("made"));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join("render.pipelines"), b"the one before").unwrap();
        // None there, and one that is none: the list of before stays.
        list(&here, &made);
        std::fs::write(at.0.join("pipeline-recipes.bin"), b"no such list").unwrap();
        list(&here, &made);
        assert_eq!(std::fs::read(made.join("render.pipelines")).unwrap(), b"the one before");
    }

    #[test]
    fn the_first_settings_are_the_other_engines() {
        let at = Scratch::new("settings");
        settings(&at.0);
        assert!(!at.0.join("native-settings.ini").exists());
        std::fs::write(at.0.join("settings.ini"), "a = 1").unwrap();
        settings(&at.0);
        std::fs::write(at.0.join("settings.ini"), "a = 2").unwrap();
        settings(&at.0);
        assert_eq!(std::fs::read_to_string(at.0.join("native-settings.ini")).unwrap(), "a = 1");
    }
}
