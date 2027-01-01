//! What Linux and a Mac have alike in running a Windows program with Wine: the names of files on both sides, and the end of
//! all that one started.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

/// Converts a path of this system (`/home/user/game`) to a Wine `Z:` path (`Z:\home\user\game`).
/// Existing Windows drive paths (`C:\...`) are returned as-is.
pub fn to_wine_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return raw.replace('/', "\\");
    }
    if raw == "/" {
        return "Z:\\".to_owned();
    }
    let trimmed = raw.trim_start_matches('/');
    format!("Z:\\{}", trimmed.replace('/', "\\"))
}

/// Converts a Wine path (`X:\...`, `C:\...`, `Z:\...`) back to one of this system using the prefix's
/// `dosdevices` drive symlinks, falling back to `/` for `Z:` when no prefix link is present.
pub fn from_wine_path_in_prefix(prefix: &Path, text: &str) -> PathBuf {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = trimmed[2..].replace('\\', "/");
        let rel = rest.trim_start_matches('/');
        for dos_dir in [prefix.join("dosdevices"), prefix.join("pfx/dosdevices")] {
            let link = dos_dir.join(format!("{drive}:"));
            let target = fs::canonicalize(&link).ok().or_else(|| {
                fs::read_link(&link)
                    .ok()
                    .map(|t| if t.is_absolute() { t } else { dos_dir.join(t) })
            });
            if let Some(root) = target {
                return if rel.is_empty() { root } else { root.join(rel) };
            }
        }
        if drive == 'z' {
            return if rel.is_empty() {
                PathBuf::from("/")
            } else {
                PathBuf::from(format!("/{rel}"))
            };
        }
    }
    PathBuf::from(trimmed.replace('\\', "/"))
}

/// The variables of leonida.exe that name a file or a folder.
const PATH_ENV_VARS: &[&str] = &[
    "LEONIDA_GAME_DIR",
    "LEONIDA_CACHE_DIR",
    "LEONIDA_DATA_DIR",
    "LEONIDA_SHADER_REPLACE",
    "LEONIDA_DLSS_PATH",
    "LEONIDA_FSR_PATH",
    "LEONIDA_STREAMLINE_DIR",
    "LEONIDA_XESS_PATH",
    "LEONIDA_DLSS_NR_DIR",
    "LEONIDA_DLSS_NR_COMPAT_DIR",
    "LEONIDA_PIPELINE_CACHE_DIR",
    // (A benchmark's: benchmark.rs.)
    "LEONIDA_BENCHMARK_DLL",
    "BENCHMARK_RUN_DIR",
    "BENCHMARK_GAME_EXE",
    "BENCHMARK_PORT_MANIFEST",
    "VIRAGE_SERIES_DIR",
];

pub fn should_translate_env_value(key: &str, value: &str) -> bool {
    if PATH_ENV_VARS.contains(&key) {
        return true;
    }
    key == "LEONIDA_MFG_UNLOCKER" && value != "0" && value != "1"
}

/// Puts what `command` starts into a process group of its own, so that all of it can be ended ([`kill_process_group`]).
pub fn in_a_group_of_its_own(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `setpgid(0, 0)` is async-signal-safe and called in the forked child before exec.
    unsafe {
        command.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }
}

/// Terminates `child` and its entire process group (`SIGTERM` followed by `SIGKILL` fallback).
pub fn kill_process_group(child: &mut Child) {
    let pid = child.id() as libc::pid_t;
    if pid > 0 {
        // SAFETY: sends SIGTERM to the child's process group `-pid`.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        // Up to two seconds, as `umu-run` must live to pass the signal on, on a PC that may be busy.
        for _ in 0..40 {
            // Proton's or Wine's own process may end before what it started: the group is gone when nobody is left in it.
            let ended = !matches!(child.try_wait(), Ok(None));
            // SAFETY: signal 0 only asks whether the group still has a process.
            if ended && unsafe { libc::kill(-pid, 0) } != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: escalates to SIGKILL for the process group if still alive.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}
