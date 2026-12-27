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
/// In front of what the launcher shows of a start that takes minutes: `@progress <shaders | pipelines> <done> <of so many> <seconds left>`, the one
/// form it reads. Its own process says so with this variable.
const PROGRESS: &str = "@progress ";
const SHOWS: &str = "MANDY_LAUNCHER";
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
    // (Before the minutes that follow: without a copy they would be for nothing.)
    if let Some(copy) = keep_saves(&at.data)? {
        println!("native: the saves as they are now are kept in {}", copy.display());
    }
    if !has_pack {
        make_pack(&parts.maker, game, &at.made, &card.kind, &made_for)?;
    }
    let program = at.made.join(PROGRAM);
    super::make(exe, &program, option_env!("LEONIDA_NATIVE_BUILD_ID").unwrap_or("dev"))?;
    settings(&at.data);
    list(&at.here, &at.made);
    // (Once more: somebody may have played with the other engine meanwhile.)
    keep_saves(&at.data)?;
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

/// So long the maker makes nothing new on a Mac, and it is taken for dead. (It takes some six minutes there, with something new every second.)
const STILL: Duration = Duration::from_secs(180);
/// It is begun so often at the most.
const TRIES: u32 = 4;

/// Bytes of what is made at `part`, and of the pieces of what is not whole yet.
fn so_far(part: &Path) -> u64 {
    let mut work = part.as_os_str().to_owned();
    work.push(".work");
    let pieces = std::fs::read_dir(work).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok());
    std::fs::metadata(part).map_or(0, |m| m.len()) + pieces.map(|m| m.len()).sum::<u64>()
}

/// Runs what `begin` begins to its end. With `still`: one that dies, or has nothing new (`grown`) for so long, is ended and begun again, for it goes on where it was.
/// (Under Wine on a Mac it once died in Wine's own memory and stood still for ever: docs/macos.md.) Not one that came no further than the one before.
fn watched(mut begin: impl FnMut() -> std::io::Result<std::process::Child>, grown: impl Fn() -> u64, still: Option<Duration>) -> std::io::Result<ExitStatus> {
    let mut before = None;
    for turn in 1.. {
        let mut child = begin()?;
        let (mut now, mut since) = (grown(), Instant::now());
        let ended = loop {
            if let Some(ended) = child.try_wait()? {
                break ended;
            }
            let is = grown();
            if is != now {
                (now, since) = (is, Instant::now());
            } else if still.is_some_and(|still| since.elapsed() >= still) {
                child.kill()?;
                break child.wait()?;
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        now = grown();
        if ended.success() || still.is_none() || turn == TRIES || before == Some(now) {
            return Ok(ended);
        }
        before = Some(now);
        println!("native: making them ready stopped at {} MB; it goes on from there", now >> 20);
    }
    unreachable!("the last turn returns")
}

/// The game's programs, out of the player's own files. What is begun is kept, and the next time goes on there.
fn make_pack(maker: &Path, game: &Path, made: &Path, kind: &str, made_for: &str) -> Said<()> {
    println!("native: the game's shaders are made ready for this card, once: this takes minutes");
    let _ = std::io::stdout().flush();
    let (pack, new) = (made.join(PACK), made.join("render.pack.part"));
    let began = Instant::now();
    // (One thread is left to whatever else the player does meanwhile.)
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1);
    let begin = || Command::new(maker).args([game, &new]).args(["--threads", &threads.to_string(), "--card", kind]).stdin(Stdio::null()).spawn();
    let ended = watched(begin, || so_far(&new), kind.contains("-mac").then_some(STILL)).map_err(|e| of(maker, e))?;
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

/// Says what the player set in Mandy that this engine has nothing for yet. (Its settings are Mandy's own files, which the game's process reads itself.)
fn settings(data: &Path) {
    let lacking = leonida_native_pc::settings::lacking(data);
    if !lacking.is_empty() {
        println!("native: this engine has nothing yet for: {}", lacking.join(", "));
    }
}

/// The saves as they are before this engine has them, copied ([`super::kept`]).
fn keep_saves(data: &Path) -> Said<Option<PathBuf>> {
    super::kept::keep(data).map_err(|e| format!("the saves could not be copied first, and without that this engine does not touch them: {e}"))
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
    let shows = std::env::var(SHOWS).is_ok_and(|v| v.trim() == "1");
    let to = if shows { Stdio::piped() } else { Stdio::null() };
    let mut child = run.stdin(Stdio::null()).stdout(to).stderr(Stdio::null()).spawn().map_err(|e| of(program, e))?;
    if let Some(says) = child.stdout.take() {
        // (Until the game and all it started are gone: one that begins anew has the same place to say it.)
        std::thread::spawn(move || progress_of(says));
    }
    let mut begun = false;
    let ended = loop {
        if let Some(ended) = child.try_wait().map_err(|e| of(program, e))? {
            break ended;
        }
        // (Whoever started this counts the time played from here.)
        if !begun && std::fs::read(&at.log).is_ok_and(|log| String::from_utf8_lossy(&log).contains(BEGINS)) {
            begun = true;
            println!("native: the game begins");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let said = std::fs::read(&at.log).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default();
    outcome(ended, &said)
}

/// Hands on how far the game's program is, and nothing else it says.
fn progress_of(says: impl std::io::Read) {
    use std::io::BufRead as _;
    let mut says = std::io::BufReader::new(says);
    let mut line = Vec::new();
    while says.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        let text = String::from_utf8_lossy(&line);
        if text.starts_with(PROGRESS) && writeln!(std::io::stdout(), "{}", text.trim_end()).is_err() {
            return;
        }
        line.clear();
    }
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

    /// Under Wine on a Mac the maker died in Wine's own memory once, and stood still for ever.
    #[test]
    fn a_maker_that_dies_or_stands_still_is_begun_again() {
        use std::cell::Cell;
        let (still, starts, made) = (Duration::from_millis(1500), Cell::new(0), Cell::new(0u64));
        let cmd = |how: &[&str]| Command::new("cmd").args(how).stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
        // (One that waits for a word nobody says, one that ends badly, one that ends well.)
        let begin = |all: &'static [&'static str]| {
            starts.set(0);
            made.set(0);
            let (starts, made) = (&starts, &made);
            move || {
                let how = all[starts.get()];
                starts.set(starts.get() + 1);
                made.set(made.get() + u64::from(how != "nothing"));
                match how {
                    "stands" => cmd(&[]),
                    "well" => cmd(&["/c", "exit", "0"]),
                    _ => cmd(&["/c", "exit", "3"]),
                }
            }
        };
        let grown = || made.get();
        let ended = watched(begin(&["stands", "badly", "well"]), grown, Some(still)).unwrap();
        assert_eq!((ended.success(), starts.get()), (true, 3), "each goes on where the one before was");
        let ended = watched(begin(&["badly", "nothing", "well"]), grown, Some(still)).unwrap();
        assert_eq!((ended.code(), starts.get()), (Some(3), 2), "one that comes no further would not the next time either");
        let ended = watched(begin(&["badly", "well"]), grown, None).unwrap();
        assert_eq!((ended.code(), starts.get()), (Some(3), 1), "on a PC it is begun once");
        let at = Scratch::new("grown");
        let part = at.0.join("render.pack.part");
        assert_eq!(so_far(&part), 0);
        std::fs::write(&part, b"12345").unwrap();
        std::fs::create_dir_all(at.0.join("render.pack.part.work")).unwrap();
        std::fs::write(at.0.join("render.pack.part.work").join("a"), b"123").unwrap();
        assert_eq!(so_far(&part), 8, "what is made, and the pieces of what is not");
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
    fn mandys_settings_are_only_read() {
        let at = Scratch::new("settings");
        let text = "resolution = 5120x2160\nupscaler = xess\n";
        std::fs::write(at.0.join("settings.ini"), text).unwrap();
        settings(&at.0);
        assert_eq!(leonida_native_pc::settings::lacking(&at.0), ["resolution = 5120x2160"]);
        assert_eq!(std::fs::read_to_string(at.0.join("settings.ini")).unwrap(), text);
        assert_eq!(std::fs::read_dir(&at.0).unwrap().count(), 1, "no copy of them is made");
    }
}
