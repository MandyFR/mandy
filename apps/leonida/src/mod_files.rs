//! The mods folders: which files are mods, who loads each, and what is said of it. Of both engines: the native one takes this file as it stands
//! (`native/crates/leonida-native-usual/build.rs`), so it names nothing of this program's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The folder of `leonida.exe`. (The native engine's game is another program elsewhere, and is told.)
fn program_folder() -> Option<PathBuf> {
    let told = std::env::var_os("LEONIDA_PROGRAM_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from);
    told.or_else(|| std::env::current_exe().ok()?.parent().map(Path::to_owned))
}

/// Where mods are, in the order they are looked for: `mods` in the folder above `leonida.exe`'s, in that folder, and in `%LOCALAPPDATA%\\leonida`.
pub(crate) fn dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(bin_dir) = program_folder() {
        if let Some(root) = bin_dir.parent() {
            dirs.push(root.join("mods"));
        }
        dirs.push(bin_dir.join("mods"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("leonida").join("mods"));
    }
    dirs
}

#[cfg(windows)]
pub(crate) fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated UTF-16 path.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub(crate) fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

/// Plugin hosts that load every `.asi` in their own folder themselves (lowercase
/// file names). ViceHook's `loadPlugins` loads each `*.asi` beside `ViceHook.dll`
/// from a copy in `%TEMP%`, so that Insert can reload them.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// A mod loader that puts the rows of its mods into the title's pause menu, and changes the same functions of the title
/// for it: its file beside `leonida.exe`, and the one of Windows' names it is started by.
const MENU_HOST: [&str; 2] = ["vise_core.dll", "xinput1_4.dll"];

/// That loader's file, where it is loaded or will be (it looks for the title once it runs).
pub(crate) fn fills_the_pause_menu() -> Option<&'static str> {
    let is_there = program_folder().is_some_and(|dir| MENU_HOST.iter().all(|file| dir.join(file).is_file()));
    (is_there || is_loaded(MENU_HOST[0])).then_some(MENU_HOST[0])
}

#[cfg(windows)]
pub(crate) fn is_loaded(file: &str) -> bool {
    let name: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated name.
    !unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(name.as_ptr()) }.is_null()
}

#[cfg(not(windows))]
pub(crate) fn is_loaded(_file: &str) -> bool {
    false
}

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ModEvent {
    /// leonida loaded it.
    Loaded(PathBuf),
    /// leonida's `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host ([`ASI_HOSTS`]) that leonida loaded: the
    /// host loads it. Loaded by leonida as well, it would run twice (once from the
    /// mods folder, once from the host's copy), or fail with error 126 when it
    /// sorts before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

pub(crate) fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

pub(crate) fn file_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files, the
/// folders in search order) with `load`, by file name within a folder, a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host leonida loads (one that is
/// not a duplicate of a host in an earlier folder), the `.asi` files wait for
/// the host's result: left to the host once it has loaded, else loaded by
/// leonida after it, as without a host.
pub(crate) fn load_folders(
    folders: Vec<Vec<PathBuf>>,
    mut load: impl FnMut(&Path) -> Result<(), u32>,
    mut event: impl FnMut(ModEvent),
) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name) {
                continue;
            }
            if host.is_some() && has_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

/// Loads the `.dll` and `.asi` files of `dirs` ([`load_folders`]).
pub(crate) fn load_dirs(dirs: &[PathBuf]) {
    let folders: Vec<Vec<PathBuf>> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (has_ext(p, "dll") || has_ext(p, "asi")))
                .collect()
        })
        .collect();

    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            let name = file_stem(&dll);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(
                mod_name = %name,
                path = %asi.display(),
                host = %host.display(),
                "mod left to its plugin host"
            );
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
    });
}
