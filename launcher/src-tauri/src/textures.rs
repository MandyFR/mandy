//! The game's textures made ready ahead of play, for the native engine: its own command (`leonida-native textures`,
//! native/crates/leonida-native-pc/src/system/prepare.rs) started by a button, how far it is, and what it made deleted again.
//! It fills the store play has unpacked textures from. A pause ends it: what is there stays, and the next one goes on from there.

use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::{
    closing::Family,
    config::{self, Config, GAME_EXE},
    native_engine, process, selfinstall, start_check,
};

/// `LaunchOptions::textures_ahead`: none, those that take long to unpack, or every one.
pub const NO: &str = "no";
pub const LARGE: &str = "large";
pub const ALL: &str = "all";

const GB: u64 = 1 << 30;
/// So much stays free on the drive.
const SPARE: u64 = 20 * GB;

/// The store, in the native engine's part of the cache folder (`store.rs` there): its two files, and how each begins.
const STORE: &str = "dstorage";
const FILES: [&str; 2] = ["index.bin", "data.bin"];
const LETTERS: &[u8; 16] = b"mandy dstorage\0\0";
/// Beside them, the launcher's own note: which textures are all there, and how long the data was then.
const READY: &str = "made-ready.txt";

/// Why the last one ended, where the window has words of its own for it.
const BY_A_GAME: &str = "game";
const NO_ROOM: &str = "room";

/// What a choice takes, and how much the store may have at the most: a little more, for what else play kept there.
fn takes(all: bool) -> (u64, u64) {
    if all { (152 * GB, 160) } else { (17 * GB, 20) }
}

/// What the window shows of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TexturesAhead {
    /// The engine is there, on a system its command was made for.
    there: bool,
    /// The bytes of the store.
    made: u64,
    /// Its drive, and the bytes free there.
    drive: String,
    free: Option<u64>,
    running: bool,
    /// So many of so many textures, and about so many seconds more; all 0 until it is known.
    done: u64,
    of: u64,
    left: u64,
    /// These are all there: [`LARGE`] or [`ALL`].
    ready: Option<String>,
    /// Why the last one ended before it was through: [`BY_A_GAME`], [`NO_ROOM`], or the engine's words. None after a pause.
    why: Option<String>,
}

#[derive(Default)]
struct Work {
    child: Option<Child>,
    /// Ends it with the launcher, however that ends.
    family: Option<Family>,
    /// It was told to end.
    paused: bool,
    far: (u64, u64, u64),
    why: Option<String>,
}

#[derive(Clone, Default)]
pub struct Control(Arc<Mutex<Work>>);

impl Control {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn look(&self, config: &Config) -> TexturesAhead {
        let Some(store) = store(config) else { return TexturesAhead::default() };
        let work = self.work();
        let (done, of, left) = work.far;
        TexturesAhead {
            // (Nobody has tried the command under Proton.)
            there: cfg!(windows) && native_engine::is_there(&config.paths.leonida_exe),
            made: size(&store),
            drive: start_check::drive_of(&store),
            free: selfinstall::free_bytes(&store),
            running: work.child.is_some(),
            done,
            of,
            left,
            ready: ready(&store).map(str::to_owned),
            why: work.why.clone(),
        }
    }

    /// Begins, or goes on. `a_game_runs` is asked every other second, and `tell` hears how far it is.
    pub fn start(
        &self,
        config: Config,
        all: bool,
        a_game_runs: impl Fn() -> bool + Send + 'static,
        tell: impl Fn(TexturesAhead) + Send + 'static,
    ) -> Result<()> {
        let now = self.look(&config);
        ensure!(now.there, "The native engine is not there");
        let needed = takes(all).0.saturating_sub(now.made) + SPARE;
        if let Some(free) = now.free {
            ensure!(free >= needed, "Not enough room on {}: {} GB are needed, {} are free", now.drive, needed.div_ceil(GB), free / GB);
        }
        self.run(command(&config, all)?, config, all, SPARE, a_game_runs, tell)
    }

    fn run(
        &self,
        mut command: Command,
        config: Config,
        all: bool,
        spare: u64,
        a_game_runs: impl Fn() -> bool + Send + 'static,
        tell: impl Fn(TexturesAhead) + Send + 'static,
    ) -> Result<()> {
        let mut work = self.work();
        ensure!(work.child.is_none(), "The textures are being made ready already");
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("Starting leonida-native.exe")?;
        let (said, wrong) = (child.stdout.take(), child.stderr.take());
        *work = Work { family: Family::bound(&child), child: Some(child), ..Work::default() };
        drop(work);
        let (send, lines) = mpsc::channel();
        thread::spawn(move || lines_of(said).try_for_each(|line| send.send(line)));
        let wrong = thread::spawn(move || lines_of(wrong).filter(|line| !line.trim().is_empty()).last());
        let control = self.clone();
        thread::spawn(move || {
            control.follow(&config, all, spare, &lines, wrong, &a_game_runs, &tell);
            tell(control.look(&config));
        });
        Ok(())
    }

    /// Until it ended, by itself or not.
    #[allow(clippy::too_many_arguments)]
    fn follow(
        &self,
        config: &Config,
        all: bool,
        spare: u64,
        lines: &mpsc::Receiver<String>,
        wrong: thread::JoinHandle<Option<String>>,
        a_game_runs: &impl Fn() -> bool,
        tell: &impl Fn(TexturesAhead),
    ) {
        const EVERY: Duration = Duration::from_secs(2);
        let (mut looked, mut seen) = (Instant::now(), false);
        loop {
            match lines.recv_timeout(Duration::from_millis(250)) {
                Ok(line) => {
                    if let Some(far) = far(&line) {
                        self.work().far = far;
                        tell(self.look(config));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if looked.elapsed() >= EVERY {
                looked = Instant::now();
                // (Twice in a row: the launcher's own questions to leonida.exe are soon answered.)
                let runs = a_game_runs();
                if runs && seen {
                    self.end(Some(BY_A_GAME));
                } else if store(config).and_then(|store| selfinstall::free_bytes(&store)).is_some_and(|free| free < spare) {
                    self.end(Some(NO_ROOM));
                }
                seen = runs;
            }
        }
        let mut work = self.work();
        let ended = work.child.as_mut().map(Child::wait);
        if !work.paused {
            let whole = work.far.0 == work.far.1 && work.far.1 > 0;
            match ended {
                Some(Ok(ended)) if ended.success() && whole => {
                    if let Some(store) = store(config) {
                        note_ready(&store, all);
                    }
                }
                Some(Ok(ended)) if ended.success() => work.why = Some("the store is full: delete it, and begin again".into()),
                ended => {
                    let said = wrong.join().ok().flatten();
                    work.why = said.or_else(|| Some(format!("its program ended with {}", ended?.ok()?)));
                }
            }
        }
        (work.child, work.family) = (None, None);
    }

    /// Ends it; the store is free once this comes back. Nothing where none runs.
    fn end(&self, why: Option<&str>) {
        let mut work = self.work();
        if let Some(family) = &work.family {
            family.end();
        }
        let Some(child) = work.child.as_mut() else { return };
        let _ = child.kill();
        let _ = child.wait();
        if !work.paused {
            (work.paused, work.why) = (true, why.map(str::to_owned));
        }
    }

    pub fn pause(&self) {
        self.end(None);
    }

    /// The same for a game that is about to start.
    pub fn give_way(&self) {
        self.end(Some(BY_A_GAME));
    }

    /// Deletes the store, and says how many bytes that were. Its two files alone, and only where both are the engine's:
    /// whatever else lies in the folder stays, and so does the folder then.
    pub fn delete(&self, config: &Config) -> Result<u64> {
        self.pause();
        let Some(store) = store(config) else { return Ok(0) };
        let there: Vec<PathBuf> = FILES.iter().map(|file| store.join(file)).filter(|file| fs::symlink_metadata(file).is_ok()).collect();
        for file in &there {
            ensure!(is_the_engines(file), "{} was not made by the native engine: nothing was deleted", file.display());
        }
        let freed = size(&store);
        for file in &there {
            fs::remove_file(file).with_context(|| format!("Deleting {}", file.display()))?;
        }
        match fs::remove_file(store.join(READY)) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error).context("Deleting the note on the textures"),
            _ => {}
        }
        // (Only once it is empty.)
        let _ = fs::remove_dir(&store);
        self.work().why = None;
        Ok(freed)
    }
}

fn store(config: &Config) -> Option<PathBuf> {
    native_engine::folder(config).map(|folder| folder.join(STORE))
}

/// The bytes of the store's two files; another's do not count.
fn size(store: &Path) -> u64 {
    let files = FILES.iter().map(|file| store.join(file)).filter(|file| is_the_engines(file));
    files.filter_map(|file| fs::metadata(file).ok()).map(|file| file.len()).sum()
}

fn is_the_engines(file: &Path) -> bool {
    let mut begins = [0; LETTERS.len()];
    fs::File::open(file).and_then(|mut file| file.read_exact(&mut begins)).is_ok() && begins == *LETTERS
}

/// Which textures are all there, by the launcher's note. The engine begins a store anew when it unpacks in another way: that one
/// is shorter than the note says.
fn ready(store: &Path) -> Option<&'static str> {
    let note = fs::read_to_string(store.join(READY)).ok()?;
    let (which, bytes) = note.trim().split_once(' ')?;
    let which = [LARGE, ALL].into_iter().find(|known| *known == which)?;
    (bytes.parse::<u64>().ok()? <= size(store)).then_some(which)
}

fn note_ready(store: &Path, all: bool) {
    let which = if all || ready(store) == Some(ALL) { ALL } else { LARGE };
    // (Without it the button stays, and is through in a moment.)
    let _ = fs::write(store.join(READY), format!("{which} {}\n", size(store)));
}

/// The engine's own line: `@progress textures <done> <of so many> <seconds left>`.
fn far(line: &str) -> Option<(u64, u64, u64)> {
    let mut numbers = line.trim().strip_prefix("@progress textures ")?.split(' ').map(|number| number.parse().ok());
    Some((numbers.next()??, numbers.next()??, numbers.next()??))
}

fn lines_of(pipe: Option<impl Read>) -> impl Iterator<Item = String> {
    let lines = pipe.map(BufReader::new).into_iter().flat_map(|pipe| pipe.split(b'\n'));
    lines.map_while(Result::ok).map(|line| String::from_utf8_lossy(&line).into_owned())
}

/// The engine's command, told of the folders as leonida.exe tells it (`apps/leonida/src/native.rs`).
fn command(config: &Config, all: bool) -> Result<Command> {
    config::validate_path("gameDir", &config.paths.game_dir)?;
    config::ensure_set("dataDir", &config.paths.data_dir)?;
    let beside = process::runtime_dir(&config.paths.leonida_exe)?;
    let cache = native_engine::folder(config).context("The cache folder is not set")?;
    let mut command = process::command(beside.join(native_engine::FILES[0]));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_uppercase().starts_with("LEONIDA_") {
            command.env_remove(key);
        }
    }
    // (Microsoft's C++ runtime may lie beside leonida.exe alone.)
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Ok(path) = std::env::join_paths(std::env::split_paths(&path).chain([beside.clone()])) {
        command.env("PATH", path);
    }
    // (The advanced options too: one of them says how some textures are read, and play has to find them made the same way.)
    command
        .envs(process::parse_advanced(&config.launch.advanced).0)
        .env("LEONIDA_NATIVE_CACHE_DIR", cache)
        .env("LEONIDA_NATIVE_DATA_DIR", config::data_dir(&config.paths.data_dir)?)
        .env("MANDY_LAUNCHER", "1")
        .current_dir(&beside)
        .arg("textures")
        .arg(config.paths.game_dir.join(GAME_EXE))
        .arg(takes(all).1.to_string());
    if all {
        command.arg("all");
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A launcher's folders, with a store of so many bytes behind its letters.
    fn with_store(bytes: usize) -> (tempfile::TempDir, Config, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = dir.path().join("cache");
        let store = store(&config).unwrap();
        fs::create_dir_all(&store).unwrap();
        for file in FILES {
            fs::write(store.join(file), [LETTERS.as_slice(), &vec![7; bytes]].concat()).unwrap();
        }
        (dir, config, store)
    }

    #[test]
    fn the_engines_words_are_those_it_has() {
        assert_eq!(far("@progress textures 12 108605 340\r"), Some((12, 108_605, 340)));
        for other in ["@progress shaders 1 2 3", "@progress textures 1 2", "@progress textures a 2 3", "native: 3 of 3 textures", ""] {
            assert_eq!(far(other), None, "{other}");
        }
        let store = include_str!("../../../native/crates/leonida-native-pc/src/system/store.rs");
        assert!(store.contains(r#"const LETTERS: &[u8; 16] = b"mandy dstorage\0\0";"#));
        assert!(FILES.iter().all(|file| store.contains(&format!("\"{file}\""))));
        let play = include_str!("../../../native/apps/game/src/play.rs");
        assert!(play.contains(r#"println!("{PROGRESS}textures {} {} {left}", far.done, far.of)"#));
        assert!(play.contains(r#"const PROGRESS: &str = "@progress ";"#) && play.contains(r#"cache_subdir("dstorage")"#));
        let main = include_str!("../../../native/apps/game/src/main.rs");
        assert!(main.contains(r#"("textures", [exe, gigabytes, only @ ..])"#) && main.contains(r#"word == "all""#));
    }

    /// Only the engine's own two files go, and nothing at all where one of them is another's.
    #[test]
    fn deleting_touches_the_engines_store_alone() {
        let (_dir, config, store) = with_store(100);
        let control = Control::default();
        fs::write(store.join("mine.txt"), "a player's").unwrap();
        fs::write(store.join("index.bin"), "a player's own file").unwrap();
        assert!(control.delete(&config).unwrap_err().to_string().ends_with("nothing was deleted"));
        assert!(store.join("data.bin").is_file() && store.join("index.bin").is_file());
        assert_eq!(control.look(&config).made, 116, "the other's does not count");

        let (_dir, config, store) = with_store(100);
        note_ready(&store, false);
        fs::write(store.join("mine.txt"), "a player's").unwrap();
        assert_eq!(control.delete(&config).unwrap(), 232);
        let left: Vec<_> = fs::read_dir(&store).unwrap().flatten().map(|entry| entry.file_name()).collect();
        assert_eq!(left, ["mine.txt"]);
        assert_eq!(control.delete(&config).unwrap(), 0, "nothing is there");
        fs::remove_file(store.join("mine.txt")).unwrap();
        control.delete(&config).unwrap();
        assert!(!store.exists() && store.parent().unwrap().is_dir());
        assert_eq!(control.delete(&Config::default()).unwrap(), 0, "no cache folder is chosen");
    }

    #[test]
    fn a_note_holds_as_long_as_the_store_it_was_written_for() {
        let (_dir, _config, store) = with_store(100);
        assert_eq!(ready(&store), None);
        note_ready(&store, false);
        assert_eq!(ready(&store), Some(LARGE));
        note_ready(&store, true);
        note_ready(&store, false);
        assert_eq!(ready(&store), Some(ALL), "the large ones are among them");
        // The engine began it anew.
        fs::write(store.join("data.bin"), LETTERS).unwrap();
        assert_eq!(ready(&store), None);
    }

    #[test]
    fn it_does_not_begin_without_the_engine() {
        let (_dir, config, _store) = with_store(1);
        let refused = Control::default().start(config, false, || false, |_| {}).unwrap_err().to_string();
        assert_eq!(refused, "The native engine is not there");
    }

    #[cfg(windows)]
    #[test]
    fn the_command_is_told_the_folders_play_uses() {
        let (dir, mut config, store) = with_store(1);
        let at = |name: &str| dir.path().join(name);
        for file in ["game/game_scarlett_master.exe", "bin/leonida.exe"] {
            fs::create_dir_all(at(file).parent().unwrap()).unwrap();
            fs::write(at(file), b"exe").unwrap();
        }
        config.paths.game_dir = at("game");
        config.paths.leonida_exe = at("bin/leonida.exe");
        config.paths.data_dir = at("data");
        config.launch.advanced = "LEONIDA_NATIVE_CACHE_DIR=X:\\typed; LEONIDA_X=1".into();
        let told = |all| {
            let command = command(&config, all).unwrap();
            let args: Vec<_> = command.get_args().skip(2).map(|arg| arg.to_string_lossy().into_owned()).collect();
            let of = |name: &str| command.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| value.map(PathBuf::from));
            (args.join(" "), of("LEONIDA_NATIVE_CACHE_DIR"), of("LEONIDA_X"), of("MANDY_LAUNCHER"))
        };
        let folder = store.parent().map(Path::to_owned);
        assert_eq!(told(false), ("20".into(), folder, Some("1".into()), Some("1".into())));
        assert_eq!(told(true).0, "160 all");
    }

    /// Another program in the engine's place, which says `lines` and then does `last`.
    #[cfg(windows)]
    fn runs(control: &Control, config: &Config, lines: &[&str], last: &str, game: bool) -> TexturesAhead {
        use std::os::windows::process::CommandExt;
        let said: String = lines.iter().map(|line| format!("echo {line}&")).collect();
        let mut command = process::command("cmd.exe");
        command.raw_arg(format!("/d /c \"{said}{last}\""));
        let (tell, told) = mpsc::channel();
        control.run(command, config.clone(), false, 0, move || game, move |now| drop(tell.send(now))).unwrap();
        let limit = Instant::now() + Duration::from_secs(30);
        loop {
            let now = told.recv_timeout(limit.saturating_duration_since(Instant::now())).expect("it ends");
            if !now.running {
                return now;
            }
            if last.starts_with("ping") && !game {
                control.pause();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn it_is_through_or_says_why_not() {
        let (_dir, config, store) = with_store(100);
        let control = Control::default();
        let half = "@progress textures 4 9 30";
        // Paused: no reason is told, and it is not through.
        let paused = runs(&control, &config, &[half], "ping -n 60 127.0.0.1 >nul", false);
        assert_eq!((paused.done, paused.of, paused.left, paused.why, paused.ready), (4, 9, 30, None, None));
        // A game came.
        let game = runs(&control, &config, &[half], "ping -n 60 127.0.0.1 >nul", true);
        assert_eq!((game.why.as_deref(), game.ready), (Some(BY_A_GAME), None));
        // It could not go on, and ended before all were there.
        let failed = runs(&control, &config, &[half], "echo the disk is gone 1>&2& exit 1", false);
        assert_eq!(failed.why.as_deref().map(str::trim), Some("the disk is gone"));
        assert!(runs(&control, &config, &[half], "exit 0", false).why.is_some_and(|why| why.contains("full")));
        assert_eq!(ready(&store), None);
        let through = runs(&control, &config, &[half, "@progress textures 9 9 0"], "exit 0", false);
        assert_eq!((through.why, through.ready.as_deref()), (None, Some(LARGE)));
    }
}
