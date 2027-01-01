//! Makes Linux ready to run leonida.exe, with nothing to install or click first: a Proton build and umu-launcher when
//! the PC has none, the game's own Wine prefix, and Microsoft's `d3dcompiler_47.dll` in it.
//!
//! PLAY and Prepare Shaders call [`ensure_ready`] before leonida.exe starts, and so do PC Setup's fixes. Each step looks
//! first and does nothing when it is already done, so a normal start costs a few file reads. Every download is pinned
//! by SHA-256, like the launcher's other runtime files, and a Proton the player already has is always preferred.

use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use tempfile::NamedTempFile;

use crate::{
    config::Config,
    linux::{self, DetectedRunner, RunnerKind},
    runtimes,
};

#[derive(Clone, Copy)]
struct Download {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
    size: u64,
}

const PROTON_DIR: &str = "GE-Proton11-19-x86_64";
const PROTON: Download = Download {
    name: "GE-Proton11-19",
    url: "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-19/GE-Proton11-19-x86_64.tar.gz",
    sha256: "84f8a906b3bf0597489050ddc709f205ba13668debeb412e26c921675b877f9f",
    size: 599_002_993,
};
const UMU: Download = Download {
    name: "umu-launcher 1.4.4",
    url: "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar",
    sha256: "eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851",
    size: 430_080,
};
/// Microsoft's file, from the copy in Mozilla's fxc2 repository at one commit: Microsoft offers it only inside its SDK's
/// installer (where winetricks takes its own from).
const D3DCOMPILER_64: Download = Download {
    name: "d3dcompiler_47.dll",
    url: "https://raw.githubusercontent.com/mozilla/fxc2/807d26f4e4e9e9d0d0d6c1e05493b28eafb20e91/dll/d3dcompiler_47.dll",
    sha256: "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3",
    size: 16 << 20,
};

/// One setup at a time: PLAY and a PC Setup fix may ask together, and two would write one prefix.
static SETUP: Mutex<()> = Mutex::new(());

/// What a set-up is doing, for the interface: a line, and the share of a download that is done (bytes, and of how many).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub message: String,
    pub bytes: u64,
    pub total: Option<u64>,
}

impl From<String> for Step {
    fn from(message: String) -> Self {
        Self {
            message,
            ..Self::default()
        }
    }
}

const CANCELED: &str = "Operation canceled";

/// Where the launcher keeps the Proton and umu-launcher it downloaded (`~/.local/share/mandy/compat`).
pub fn compat_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|data| data.join("mandy/compat"))
}

/// The umu-launcher the launcher downloaded, when it is there.
pub fn own_umu() -> Option<PathBuf> {
    compat_dir()
        .map(|dir| dir.join("umu/umu-run"))
        .filter(|path| linux::is_executable_file(path))
}

/// A file that refuses the next write once the download it is for was given up ([`stoppable`]).
struct Stoppable {
    file: NamedTempFile,
    given_up: Arc<AtomicBool>,
}

impl Write for Stoppable {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.given_up.load(Ordering::SeqCst) {
            return Err(std::io::Error::other(CANCELED));
        }
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Stoppable {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

/// Runs `fetch` on a thread of its own, passing on the bytes it tells (and of how many), until it ends or the operation
/// is canceled: Stop does not wait for a server that no longer answers, which is given up after minutes only. The fetch
/// left behind then ends at its next write, or with its connection, and takes its unfinished file with it.
pub(crate) fn stoppable<T: Send + 'static>(
    fetch: impl FnOnce(Arc<AtomicBool>, &mut dyn FnMut(u64, Option<u64>)) -> Result<T> + Send + 'static,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
    canceled: &dyn Fn() -> bool,
) -> Result<T> {
    let given_up = Arc::new(AtomicBool::new(false));
    let (tell, told) = mpsc::channel();
    let fetching = std::thread::spawn({
        let given_up = given_up.clone();
        move || {
            fetch(given_up, &mut |bytes, total| {
                let _ = tell.send((bytes, total));
            })
        }
    });
    loop {
        if canceled() {
            given_up.store(true, Ordering::SeqCst);
            bail!(CANCELED);
        }
        match told.recv_timeout(Duration::from_millis(100)) {
            Ok((bytes, total)) => on_progress(bytes, total),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    fetching
        .join()
        .unwrap_or_else(|_| bail!("The download ended unexpectedly"))
}

/// Downloads `what` beside its destination and checks it: a file that differs from its pin is never kept.
fn download(
    what: &Download,
    dir: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<NamedTempFile> {
    fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    let file = NamedTempFile::new_in(dir)?;
    let mut shown = u64::MAX;
    let wanted = *what;
    // Before the server has said anything, which can take minutes: the window shows its Stop from the first step on.
    say(format!("Downloading {}", what.name).into());
    let got = stoppable(
        move |given_up, on_progress| {
            runtimes::fetch_up_to(
                &runtimes::client()?,
                wanted.url,
                wanted.name,
                Stoppable { file, given_up },
                wanted.size,
                on_progress,
            )
        },
        &mut |bytes, total| {
            let percent = total.filter(|t| *t > 0).map_or(0, |t| bytes * 100 / t);
            if percent != shown {
                shown = percent;
                say(Step {
                    message: format!("Downloading {} ({percent}%)", what.name),
                    bytes,
                    total,
                });
            }
        },
        canceled,
    )?;
    runtimes::verify(
        &runtimes::hash_up_to(got.file.as_file(), what.size)?,
        what.sha256,
        what.name,
    )?;
    let mut file = got.file;
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

/// Runs `command` to its end in a process group of its own, stopped as a whole when the operation is canceled. Its
/// output goes to `log`.
fn run_logged(mut command: Command, log: &Path, canceled: &dyn Fn() -> bool) -> Result<bool> {
    let out = fs::OpenOptions::new().create(true).append(true).open(log)?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .process_group(0)
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if canceled() {
            linux::kill_process_group(&mut child);
            let _ = child.wait();
            bail!(CANCELED);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Unpacks `archive` into `parent`/`name`, by way of a temporary folder: a stopped or failed unpacking leaves nothing
/// that looks like an install.
pub(crate) fn unpack(
    archive: &Path,
    parent: &Path,
    name: &str,
    log: &Path,
    canceled: &dyn Fn() -> bool,
) -> Result<()> {
    let staging = tempfile::Builder::new()
        .prefix(".unpacking-")
        .tempdir_in(parent)?;
    let mut tar = Command::new("tar");
    tar.arg("--no-same-owner")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(staging.path());
    ensure!(
        run_logged(tar, log, canceled).context("Starting tar")?,
        "{name} could not be unpacked (see {})",
        log.display()
    );
    let unpacked = staging.path().join(name);
    ensure!(unpacked.is_dir(), "The archive holds no {name} folder");
    let target = parent.join(name);
    if target.exists() {
        // Only a folder this function made: an install that lost files.
        fs::remove_dir_all(&target).with_context(|| format!("Replacing {}", target.display()))?;
    }
    fs::rename(&unpacked, &target).with_context(|| format!("Installing {}", target.display()))
}

/// What a runner setting still needs downloaded: (Proton, umu-launcher).
fn missing(setting: &str, has_proton: bool, has_umu: bool, has_python: bool) -> (bool, bool) {
    match setting {
        "wine" => (false, false),
        "proton" => (!has_proton, false),
        // umu-launcher is a Python program; without Python, Proton runs by itself.
        "umu" => (!has_proton, !has_umu),
        _ => (!has_proton, !has_umu && has_python),
    }
}

fn ensure_runner(
    config: &Config,
    log: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<DetectedRunner> {
    let (proton, umu) = missing(
        &config.launch.linux_runner,
        linux::has_proton(config),
        linux::umu_run().is_some(),
        linux::which("python3").is_some(),
    );
    if proton || umu {
        ensure!(
            cfg!(target_arch = "x86_64"),
            "Mandy sets Proton up on x86-64 PCs only: choose a runner in Settings."
        );
        let dir = compat_dir().context("No home folder to install Proton in")?;
        clean_up(&dir);
        if proton {
            let archive = download(&PROTON, &dir, say, canceled)?;
            say(format!("Unpacking {}", PROTON.name).into());
            unpack(archive.path(), &dir, PROTON_DIR, log, canceled)?;
        }
        if umu {
            let archive = download(&UMU, &dir, say, canceled)?;
            unpack(archive.path(), &dir, "umu", log, canceled)?;
            let run = dir.join("umu/umu-run");
            fs::set_permissions(&run, fs::Permissions::from_mode(0o755))
                .context("umu-launcher has no umu-run")?;
        }
    }
    linux::detect_runner(config)
        .context("No Proton or Wine was found, and the one chosen in Settings is not there.")
}

/// Puts Microsoft's `d3dcompiler_47.dll` in the prefix. The file there may be a link into the Proton build, so it is
/// replaced, never written through.
fn ensure_d3dcompiler(
    prefix: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<()> {
    if linux::check_d3dcompiler_47(prefix) == linux::D3dCompilerState::Native {
        return Ok(());
    }
    let system32 = linux::drive_c(prefix)
        .context("The Wine prefix has no drive_c")?
        .join("windows/system32");
    clean_up(&system32);
    let file = download(&D3DCOMPILER_64, &system32, say, canceled)?;
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o644))?;
    file.persist(system32.join("d3dcompiler_47.dll"))
        .context("Installing d3dcompiler_47.dll")?;
    Ok(())
}

/// Waits for the set-up under way to end, if there is one: it may be a download of ten minutes, and Stop ends the wait too.
pub(crate) fn one_at_a_time(
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<MutexGuard<'static, ()>> {
    let mut told = false;
    loop {
        match SETUP.try_lock() {
            Ok(held) => return Ok(held),
            Err(TryLockError::Poisoned(held)) => return Ok(held.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        ensure!(!canceled(), CANCELED);
        if !std::mem::replace(&mut told, true) {
            say("Setting up Proton".to_owned().into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits for a canceled set-up to have ended what it started, `limit` at most. Nothing to wait for when none is under way.
pub fn wait_for_its_end(limit: Duration) {
    let since = Instant::now();
    while matches!(SETUP.try_lock(), Err(TryLockError::WouldBlock)) && since.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What a set-up that was cut short (the launcher killed, the PC turned off) left in the launcher's own folder (up to
/// 2 GB) or in the prefix. Called while no other runs.
pub(crate) fn clean_up(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let _ = if name.starts_with(".unpacking-") {
            fs::remove_dir_all(entry.path())
        } else if crate::updater::is_unfinished(&name) {
            fs::remove_file(entry.path())
        } else {
            Ok(())
        };
    }
}

/// Whether the runner setting waits for a Proton to be downloaded: before the next start, or from PC Setup.
pub fn wants_proton(config: &Config) -> bool {
    missing(
        &config.launch.linux_runner,
        linux::has_proton(config),
        true,
        true,
    )
    .0
}

/// Everything leonida.exe needs from Linux, in order. `say` gets a line for the interface at each step that has
/// something to do; `canceled` is asked during the long ones.
pub fn ensure_ready(
    config: &Config,
    base: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<DetectedRunner> {
    let _one = one_at_a_time(say, canceled)?;
    let logs = base.join("logs");
    fs::create_dir_all(&logs)?;
    let log = logs.join("proton-setup.log");
    let runner = ensure_runner(config, &log, say, canceled)?;
    let prefix = linux::effective_wine_prefix(config, base);
    fs::create_dir_all(&prefix)
        .with_context(|| format!("Creating Wine prefix {}", prefix.display()))?;
    if linux::prefix_needs_sync(&runner, &prefix) {
        let first = if runner.kind == RunnerKind::Umu {
            " (the first time also downloads the Steam runtime)"
        } else {
            ""
        };
        say(format!("Setting up Proton{first}").into());
        let ended_well = run_logged(linux::prefix_command(&runner, &prefix), &log, canceled)
            .context("Setting up the Wine prefix")?;
        // The prefix itself is what counts: umu-run's exit code is the empty program's, not the set-up's.
        ensure!(
            linux::prefix_is_ready(&runner, &prefix),
            "{} could not set up the Wine prefix {}{} (see {})",
            runner.label,
            prefix.display(),
            if ended_well {
                ""
            } else {
                ": it ended with an error"
            },
            log.display()
        );
        linux::mark_prefix(&runner, &prefix)?;
    }
    ensure_d3dcompiler(&prefix, say, canceled)?;
    Ok(runner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_runner_setting_needs_is_downloaded() {
        assert_eq!(missing("auto", true, true, true), (false, false));
        assert_eq!(missing("auto", false, false, true), (true, true));
        assert_eq!(
            missing("auto", false, false, false),
            (true, false),
            "umu needs Python"
        );
        assert_eq!(missing("proton", false, false, true), (true, false));
        assert_eq!(missing("umu", true, false, true), (false, true));
        assert_eq!(missing("wine", false, false, true), (false, false));
    }

    #[test]
    fn a_canceled_download_stops_at_the_next_write() {
        let mut target = Stoppable {
            file: NamedTempFile::new().unwrap(),
            given_up: Arc::new(AtomicBool::new(true)),
        };
        assert!(target.write_all(b"x").is_err());
    }

    /// The network goes in the middle: Stop ends the wait at once, and what was left behind is told to end.
    #[test]
    fn a_download_that_stalls_can_be_stopped() {
        let (server, silence) = mpsc::channel::<()>();
        let (tell, left_behind) = mpsc::channel();
        let seen = std::cell::Cell::new(0);
        let started = Instant::now();
        let stopped = stoppable(
            move |given_up, on_progress| {
                on_progress(200, Some(600));
                let _ = silence.recv_timeout(Duration::from_secs(20));
                tell.send(given_up.load(Ordering::SeqCst)).unwrap();
                Ok(())
            },
            &mut |bytes, _| seen.set(bytes),
            &|| seen.get() == 200,
        );
        assert_eq!(stopped.unwrap_err().to_string(), CANCELED);
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(server);
        assert!(left_behind.recv_timeout(Duration::from_secs(5)).unwrap());
    }

    /// The server takes the connection and says nothing: the step is told all the same, and Stop ends the wait.
    #[test]
    fn a_download_no_server_answers_is_told_and_can_be_stopped() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/a", server.local_addr().unwrap());
        let what = Download {
            url: Box::leak(url.into_boxed_str()),
            ..PROTON
        };
        let dir = tempfile::tempdir().unwrap();
        let told = std::cell::RefCell::new(Vec::new());
        let started = Instant::now();
        let ended = download(
            &what,
            dir.path(),
            &mut |step| told.borrow_mut().push(step.message),
            &|| started.elapsed() > Duration::from_millis(400),
        );
        assert_eq!(ended.unwrap_err().to_string(), CANCELED);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(told.into_inner(), [format!("Downloading {}", PROTON.name)]);
    }

    /// Taken by the tests that hold [`SETUP`]: they run side by side.
    static HOLDS_SETUP: Mutex<()> = Mutex::new(());

    /// Closing the launcher waits for the set-up it stops, and never for long.
    #[test]
    fn closing_waits_for_a_set_up_to_end() {
        let _alone = HOLDS_SETUP.lock().unwrap_or_else(|held| held.into_inner());
        let held = SETUP.lock().unwrap_or_else(|held| held.into_inner());
        let since = Instant::now();
        wait_for_its_end(Duration::from_millis(200));
        assert!(since.elapsed() >= Duration::from_millis(200));
        let waiting = std::thread::spawn(|| {
            let since = Instant::now();
            wait_for_its_end(Duration::from_secs(20));
            since.elapsed()
        });
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
        assert!(waiting.join().unwrap() < Duration::from_secs(10));
    }

    #[test]
    fn a_download_that_ends_gives_its_file_or_its_error() {
        let mut told = Vec::new();
        let done = stoppable(
            |_, on_progress| {
                on_progress(1, None);
                on_progress(2, Some(2));
                Ok("file")
            },
            &mut |bytes, total| told.push((bytes, total)),
            &|| false,
        );
        assert_eq!(done.unwrap(), "file");
        assert_eq!(told, [(1, None), (2, Some(2))]);
        let failed = stoppable::<()>(|_, _| bail!("no network"), &mut |_, _| {}, &|| false);
        assert_eq!(failed.unwrap_err().to_string(), "no network");
    }

    #[test]
    fn unpacking_replaces_a_broken_install_and_a_bad_archive_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let source = dir.path().join("source");
        fs::create_dir_all(source.join("tool")).unwrap();
        fs::write(source.join("tool/run"), "new").unwrap();
        let archive = dir.path().join("a.tar");
        assert!(
            Command::new("tar")
                .arg("-cf")
                .arg(&archive)
                .arg("-C")
                .arg(&source)
                .arg("tool")
                .status()
                .unwrap()
                .success()
        );
        let parent = dir.path().join("compat");
        fs::create_dir_all(parent.join("tool")).unwrap();
        fs::write(parent.join("tool/old"), "old").unwrap();

        fs::write(dir.path().join("bad.tar"), "not a tar").unwrap();
        assert!(
            unpack(&dir.path().join("bad.tar"), &parent, "tool", &log, &|| {
                false
            })
            .is_err()
        );
        assert!(parent.join("tool/old").is_file());

        unpack(&archive, &parent, "tool", &log, &|| false).unwrap();
        assert_eq!(fs::read_to_string(parent.join("tool/run")).unwrap(), "new");
        assert!(!parent.join("tool/old").exists());
        assert_eq!(
            fs::read_dir(&parent).unwrap().count(),
            1,
            "no staging folder is left"
        );
    }

    /// PC Setup's button while PLAY sets Proton up: it says so, and its Stop does not wait for the other to end.
    #[test]
    fn a_second_setup_waits_and_can_be_stopped() {
        let _alone = HOLDS_SETUP.lock().unwrap_or_else(|held| held.into_inner());
        let first = one_at_a_time(&mut |_| panic!("nothing to wait for"), &|| false).unwrap();
        let asked = std::cell::Cell::new(0);
        let mut told = Vec::new();
        let stopped = one_at_a_time(&mut |step| told.push(step.message), &|| {
            asked.replace(asked.get() + 1) > 1
        });
        assert_eq!(stopped.unwrap_err().to_string(), CANCELED);
        assert_eq!(told, ["Setting up Proton"]);
        drop(first);
        assert!(one_at_a_time(&mut |_| {}, &|| true).is_ok());
    }

    #[test]
    fn what_a_setup_cut_short_left_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for folder in [
            ".unpacking-a1B2c3/GE-Proton11-19-x86_64",
            "GE-Proton11-19-x86_64",
            "umu",
        ] {
            fs::create_dir_all(at(folder)).unwrap();
            fs::write(at(folder).join("file"), "x").unwrap();
        }
        fs::write(at(".tmpQ4t9Zz"), "part of an archive").unwrap();
        fs::write(at("notes.tmp"), "the player's").unwrap();
        clean_up(dir.path());
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["GE-Proton11-19-x86_64", "notes.tmp", "umu"]);
        assert!(at("umu/file").is_file());
    }

    #[test]
    fn a_canceled_command_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let mut sleep = Command::new("sleep");
        sleep.arg("30");
        let start = std::time::Instant::now();
        assert!(run_logged(sleep, &dir.path().join("log"), &|| true).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// The real set-up, start to end: MANDY_TEST_BASE names the launcher folder to set up (its prefix is kept), and
    /// MANDY_TEST_EXE a leonida.exe to ask for its folders through the prefix.
    #[test]
    #[ignore = "makes a real Wine prefix; set MANDY_TEST_BASE"]
    fn a_real_prefix_is_made_and_runs_leonida() {
        let base = PathBuf::from(std::env::var_os("MANDY_TEST_BASE").unwrap());
        let mut config = Config::default();
        let mut steps = Vec::new();
        let runner =
            ensure_ready(&config, &base, &mut |s| steps.push(s.message), &|| false).unwrap();
        eprintln!("{runner:?}\n{steps:#?}");
        let prefix = linux::effective_wine_prefix(&config, &base);
        assert!(linux::prefix_is_ready(&runner, &prefix));
        assert_eq!(
            linux::check_d3dcompiler_47(&prefix),
            linux::D3dCompilerState::Native
        );
        let mut again = Vec::new();
        ensure_ready(&config, &base, &mut |s| again.push(s.message), &|| false).unwrap();
        assert!(
            again.is_empty(),
            "a second set-up has nothing to do: {again:?}"
        );
        if let Some(exe) = std::env::var_os("MANDY_TEST_EXE").map(PathBuf::from) {
            config.paths.leonida_exe = exe.clone();
            let root = exe.parent().unwrap();
            let out = linux::wrap_windows_command(
                &config,
                &base,
                &exe,
                root,
                &["config".into()],
                &[],
                false,
            )
            .unwrap()
            .output()
            .unwrap();
            eprintln!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(out.status.success());
        }
    }

    /// The pinned downloads still are what they were, and unpack to a runner the launcher accepts.
    #[test]
    #[ignore = "downloads about 600 MB"]
    fn the_pinned_proton_and_umu_install() {
        let dir = tempfile::tempdir_in(std::env::var_os("MANDY_TEST_DOWNLOADS").unwrap()).unwrap();
        let log = dir.path().join("log");
        for (what, name) in [(&PROTON, PROTON_DIR), (&UMU, "umu")] {
            let archive = download(what, dir.path(), &mut |_| {}, &|| false).unwrap();
            unpack(archive.path(), dir.path(), name, &log, &|| false).unwrap();
        }
        assert!(linux::is_valid_proton_dir(&dir.path().join(PROTON_DIR)));
        assert!(dir.path().join("umu/umu-run").is_file());
    }
}
