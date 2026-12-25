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
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use tempfile::NamedTempFile;

use crate::{
    config::Config,
    linux::{self, DetectedRunner, RunnerKind},
    runtimes,
};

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
/// Microsoft's file, from the copy in Mozilla's fxc2 repository at one commit (the one winetricks installs, with its
/// SHA-256): Microsoft offers it only inside its SDK's installer.
const D3DCOMPILER_64: Download = Download {
    name: "d3dcompiler_47.dll",
    url: "https://raw.githubusercontent.com/mozilla/fxc2/807d26f4e4e9e9d0d0d6c1e05493b28eafb20e91/dll/d3dcompiler_47.dll",
    sha256: "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3",
    size: 16 << 20,
};

/// One setup at a time: PLAY and a PC Setup fix may ask together, and two would write one prefix.
static SETUP: Mutex<()> = Mutex::new(());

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

/// A file that refuses the next write once the operation is canceled: how Stop ends a download.
struct Stoppable<'a> {
    file: NamedTempFile,
    canceled: &'a dyn Fn() -> bool,
}

impl Write for Stoppable<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if (self.canceled)() {
            return Err(std::io::Error::other("Operation canceled"));
        }
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Stoppable<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

/// Downloads `what` beside its destination and checks it: a file that differs from its pin is never kept.
fn download(
    what: &Download,
    dir: &Path,
    say: &mut dyn FnMut(String),
    canceled: &dyn Fn() -> bool,
) -> Result<NamedTempFile> {
    fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    let target = Stoppable {
        file: NamedTempFile::new_in(dir)?,
        canceled,
    };
    let mut shown = u64::MAX;
    let got = runtimes::fetch_up_to(
        &runtimes::client()?,
        what.url,
        what.name,
        target,
        what.size,
        &mut |bytes, total| {
            let percent = total.filter(|t| *t > 0).map_or(0, |t| bytes * 100 / t);
            if percent != shown {
                shown = percent;
                say(format!("Downloading {} ({percent}%)", what.name));
            }
        },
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
            bail!("Operation canceled");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Unpacks `archive` into `parent`/`name`, by way of a temporary folder: a stopped or failed unpacking leaves nothing
/// that looks like an install.
fn unpack(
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
    say: &mut dyn FnMut(String),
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
        if proton {
            let archive = download(&PROTON, &dir, say, canceled)?;
            say(format!("Unpacking {}", PROTON.name));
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
    say: &mut dyn FnMut(String),
    canceled: &dyn Fn() -> bool,
) -> Result<()> {
    if linux::check_d3dcompiler_47(prefix) == linux::D3dCompilerState::Native {
        return Ok(());
    }
    let system32 = linux::drive_c(prefix)
        .context("The Wine prefix has no drive_c")?
        .join("windows/system32");
    let file = download(&D3DCOMPILER_64, &system32, say, canceled)?;
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o644))?;
    file.persist(system32.join("d3dcompiler_47.dll"))
        .context("Installing d3dcompiler_47.dll")?;
    Ok(())
}

/// Everything leonida.exe needs from Linux, in order. `say` gets a line for the interface at each step that has
/// something to do; `canceled` is asked during the long ones.
pub fn ensure_ready(
    config: &Config,
    base: &Path,
    say: &mut dyn FnMut(String),
    canceled: &dyn Fn() -> bool,
) -> Result<DetectedRunner> {
    let _one = SETUP.lock().unwrap_or_else(|e| e.into_inner());
    let logs = base.join("logs");
    fs::create_dir_all(&logs)?;
    let log = logs.join("proton-setup.log");
    let runner = ensure_runner(config, &log, say, canceled)?;
    let prefix = linux::effective_wine_prefix(config, base);
    fs::create_dir_all(&prefix)
        .with_context(|| format!("Creating Wine prefix {}", prefix.display()))?;
    if linux::prefix_needs_sync(&runner, &prefix) {
        say(if runner.kind == RunnerKind::Umu {
            "Setting up Proton (the first time also downloads the Steam runtime)".to_owned()
        } else {
            "Setting up Proton".to_owned()
        });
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
            canceled: &|| true,
        };
        assert!(target.write_all(b"x").is_err());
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
        let runner = ensure_ready(&config, &base, &mut |s| steps.push(s), &|| false).unwrap();
        eprintln!("{runner:?}\n{steps:#?}");
        let prefix = linux::effective_wine_prefix(&config, &base);
        assert!(linux::prefix_is_ready(&runner, &prefix));
        assert_eq!(
            linux::check_d3dcompiler_47(&prefix),
            linux::D3dCompilerState::Native
        );
        let mut again = Vec::new();
        ensure_ready(&config, &base, &mut |s| again.push(s), &|| false).unwrap();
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
