//! How WebKitGTK draws the launcher's window on Linux.
//!
//! Its DMA-BUF renderer draws on the card. Without it every frame is copied by the CPU: on an RTX 3060 the Play page
//! took a whole core for 12 frames a second, against a fifth of one for 61. On some PCs it cannot make its buffers
//! (a blank window) or ends the launcher, so the first start with a driver is watched by a parent process
//! ([`supervise`]). When drawing fails, the launcher opens again without it and with a still page, and does so from
//! then on until the driver, WebKitGTK or the session changes.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

/// WebKitGTK's own switch: `1` turns its DMA-BUF renderer off. A value the player sets is kept.
const WEBKIT: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
/// The parent's word to the process it starts; also the player's (`MANDY_RENDER=still`).
const MODE: &str = "MANDY_RENDER";
/// The parent's word alone: [`Mode::Fast`], and whoever says it watches.
const WATCHED: &str = "watched";
/// This process is the watched one: when it cannot open, the launcher opens again.
static IS_WATCHED: AtomicBool = AtomicBool::new(false);
/// A start that drew for this long without a failure is a good one.
const PROVEN_AFTER: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The DMA-BUF renderer, with the page's motion.
    Fast,
    /// Without it, and with a still page.
    Still,
}

/// What WebKitGTK, EGL or GDK print when the window cannot be drawn.
fn is_failure(line: &str) -> bool {
    [
        "Failed to create GBM buffer",
        "Failed to create EGL image",
        "Could not create default EGL display",
        "dispatching to Wayland display",
    ]
    .iter()
    .any(|text| line.contains(text))
}

/// An end that says the window could not be drawn: an error code or a crash, not a close (0) or a stop from outside.
fn is_crash(status: ExitStatus) -> bool {
    match status.signal() {
        Some(signal) => !matches!(signal, libc::SIGTERM | libc::SIGKILL | libc::SIGINT | libc::SIGHUP),
        None => !status.success(),
    }
}

/// What the verdict was found with: another driver, WebKitGTK or session is tried anew.
fn fingerprint() -> String {
    let driver = fs::read_to_string("/proc/driver/nvidia/version")
        .ok()
        .and_then(|text| text.lines().next().map(str::to_owned))
        .unwrap_or_else(|| "mesa".to_owned());
    let webkit = ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu"]
        .iter()
        .find_map(|dir| fs::canonicalize(Path::new(dir).join("libwebkit2gtk-4.1.so.0")).ok())
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let backend = std::env::var("GDK_BACKEND").unwrap_or_default();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    format!("{driver}|{webkit}|{backend}|wayland={wayland}")
}

fn verdict_file() -> Option<PathBuf> {
    let set = |key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let cache = set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|home| home.join(".cache")))?;
    Some(cache.join("mandy/window-drawing"))
}

fn read_verdict(file: &Path, fingerprint: &str) -> Option<Mode> {
    let text = fs::read_to_string(file).ok()?;
    let (mode, seen) = text.trim_end().split_once('\n')?;
    if seen != fingerprint {
        return None;
    }
    match mode {
        "fast" => Some(Mode::Fast),
        "still" => Some(Mode::Still),
        _ => None,
    }
}

fn write_verdict(file: &Path, mode: Mode, fingerprint: &str) {
    let word = if mode == Mode::Fast { "fast" } else { "still" };
    let written = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(file, format!("{word}\n{fingerprint}\n")));
    if let Err(error) = written {
        eprintln!("launcher: the window's drawing mode could not be saved: {error}");
    }
}

/// Whether another start follows when this one fails, which then says why.
pub fn is_watched() -> bool {
    IS_WATCHED.load(Ordering::Relaxed)
}

/// Chooses how the window is drawn, before GTK starts. Does not return when this process only watched another one.
pub fn choose() -> Mode {
    let asked = std::env::var(MODE).ok();
    if asked.is_some() {
        // SAFETY: called first in `main`, no other thread runs yet. Not for the game or a restarted launcher.
        unsafe { std::env::remove_var(MODE) };
    }
    IS_WATCHED.store(asked.as_deref() == Some(WATCHED), Ordering::Relaxed);
    if let Ok(value) = std::env::var(WEBKIT) {
        return if value == "0" { Mode::Fast } else { Mode::Still };
    }
    let mode = match asked.as_deref() {
        Some("fast" | WATCHED) => Mode::Fast,
        Some("still") => Mode::Still,
        _ => {
            let fingerprint = fingerprint();
            let file = verdict_file();
            match file.as_deref().and_then(|file| read_verdict(file, &fingerprint)) {
                Some(mode) => mode,
                None => match std::env::current_exe().context("Locating the launcher").and_then(|exe| supervise(&exe, PROVEN_AFTER)) {
                    Ok((status, verdict)) => {
                        if let (Some(file), Some(mode)) = (&file, verdict) {
                            write_verdict(file, mode, &fingerprint);
                        }
                        if verdict != Some(Mode::Still) {
                            std::process::exit(status.code().unwrap_or(1));
                        }
                        Mode::Still
                    }
                    Err(error) => {
                        eprintln!("launcher: {error:#}");
                        Mode::Still
                    }
                },
            }
        }
    };
    if mode == Mode::Still {
        // SAFETY: as above; `supervise`'s reader thread has ended with its process.
        unsafe { std::env::set_var(WEBKIT, "1") };
    }
    mode
}

/// Runs the launcher with the DMA-BUF renderer and watches it: its end, and whether it drew (`Fast`), could not
/// (`Still`, it is stopped) or was closed too early to tell (`None`).
fn supervise(exe: &Path, proven_after: Duration) -> Result<(ExitStatus, Option<Mode>)> {
    let mut command = Command::new(exe);
    command.args(std::env::args_os().skip(1)).env(MODE, WATCHED).stderr(Stdio::piped());
    // SAFETY: prctl is async-signal-safe. The window goes when this process is stopped.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let mut child = command.spawn().context("Starting the launcher's window")?;
    let stderr = child.stderr.take().context("Reading the launcher's messages")?;
    let (failed, failures) = mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = BufReader::new(stderr);
        let mut line = Vec::new();
        while matches!(lines.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            let _ = std::io::stderr().write_all(&line);
            if is_failure(&String::from_utf8_lossy(&line)) {
                let _ = failed.send(());
            }
            line.clear();
        }
    });
    let started = Instant::now();
    while started.elapsed() < proven_after {
        if let Some(status) = child.try_wait()? {
            // What it printed last may still be on its way.
            let told = failures.recv_timeout(Duration::from_millis(300)).is_ok();
            return Ok((status, (told || is_crash(status)).then_some(Mode::Still)));
        }
        if failures.recv_timeout(Duration::from_millis(100)).is_ok() {
            eprintln!("launcher: the card could not draw the window; opening it again with a still page");
            let _ = child.kill();
            return Ok((child.wait()?, Some(Mode::Still)));
        }
        // The pipe's end answers at once: do not spin until the process itself has ended.
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok((child.wait()?, Some(Mode::Fast)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("launcher.sh");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn verdict(body: &str) -> Option<Mode> {
        let dir = tempfile::tempdir().unwrap();
        supervise(&script(dir.path(), body), Duration::from_millis(1500)).unwrap().1
    }

    #[test]
    fn a_window_that_cannot_be_drawn_is_stopped_and_gets_the_still_page() {
        let started = Instant::now();
        assert_eq!(verdict("echo 'Failed to create GBM buffer of size 1382x864: Invalid argument' >&2; exec sleep 20"), Some(Mode::Still));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_early_crash_gets_the_still_page() {
        assert_eq!(verdict("exit 1"), Some(Mode::Still));
        assert_eq!(verdict("kill -SEGV $$"), Some(Mode::Still));
    }

    #[test]
    fn an_early_close_or_stop_decides_nothing() {
        assert_eq!(verdict("exit 0"), None);
        assert_eq!(verdict("kill -TERM $$"), None);
    }

    #[test]
    fn a_window_that_stays_is_proven() {
        assert_eq!(verdict("echo 'some other warning' >&2; sleep 2"), Some(Mode::Fast));
    }

    #[test]
    fn a_verdict_holds_for_its_own_driver_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/window-drawing");
        assert_eq!(read_verdict(&file, "one"), None);
        write_verdict(&file, Mode::Still, "one");
        assert_eq!(read_verdict(&file, "one"), Some(Mode::Still));
        assert_eq!(read_verdict(&file, "two"), None);
    }
}
