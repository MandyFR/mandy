//! The mods folders: which files are mods, who loads each, and what is said of it. Of both engines: the native one takes this file as it stands
//! (`native/crates/leonida-native-usual/build.rs`), so it names nothing of this program's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The folder of `leonida.exe`. (The native engine's game is another program elsewhere, and is told.)
pub(crate) fn program_folder() -> Option<PathBuf> {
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
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW, LoadLibraryW,
    };

    /// `ERROR_MOD_NOT_FOUND`: a library it needs was not found, and none of its code has run.
    const NEEDS_ANOTHER: u32 = 126;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated UTF-16 path; plain questions for this thread's last error.
    unsafe {
        if !LoadLibraryW(wide.as_ptr()).is_null() {
            return Ok(());
        }
        let code = GetLastError();
        // What it needs may lie beside it or in a folder of the mods' ([`also_look_in`]), where Windows does not look by itself.
        let folders = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        if code == NEEDS_ANOTHER && !LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), folders).is_null() {
            return Ok(());
        }
        Err(code)
    }
}

/// The libraries mods need are looked for in this folder too.
#[cfg(windows)]
pub(crate) fn also_look_in(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::AddDllDirectory;

    if dir.is_absolute() && dir.is_dir() {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: a NUL-terminated path; the folder stays in the list for the process.
        unsafe { AddDllDirectory(wide.as_ptr()) };
    }
}

#[cfg(not(windows))]
pub(crate) fn also_look_in(_dir: &Path) {}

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

/// The folder of the mods folder that loader may have to itself, with its plugins, scripts and settings: nothing of it lies beside `leonida.exe`
/// then, and it is started from there ([`start_the_menu_host`]).
const MENU_HOST_FOLDER: &str = "vise";

/// A mod with rows of its own for that menu, by its file: right in a mods folder or beside `leonida.exe`. It looks at the title's lookup of a text
/// before it begins, and does not begin where that one is changed already.
const MENU_MOD: &str = "bbc_mods.dll";

/// That mod's file, where it will be loaded: its rows and one of ours have room beside each other, but the lookup is left to it.
pub(crate) fn adds_to_the_pause_menu() -> Option<&'static str> {
    let is_there = || program_folder().into_iter().chain(dirs()).any(|dir| dir.join(MENU_MOD).is_file());
    (!no_mods() && is_there()).then_some(MENU_MOD)
}

/// The file of the loader with a menu, where it is loaded or will be (it looks for the title once it runs).
pub(crate) fn fills_the_pause_menu() -> Option<&'static str> {
    let beside = || program_folder().is_some_and(|dir| MENU_HOST.iter().all(|file| dir.join(file).is_file()));
    let of_ours = || !no_mods() && menu_hosts(&dirs()).next().is_some();
    (beside() || is_loaded(MENU_HOST[0]) || of_ours()).then_some(MENU_HOST[0])
}

/// The player wants none of the mods folders' mods.
fn no_mods() -> bool {
    std::env::var("LEONIDA_NO_MODS").is_ok_and(|v| v.trim() == "1")
}

/// Those of the mods folders `dirs` that have the loader in its folder: that one.
pub(crate) fn menu_hosts(dirs: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    dirs.iter().map(|dir| dir.join(MENU_HOST_FOLDER)).filter(|dir| dir.join(MENU_HOST[0]).is_file())
}

/// Starts that loader from `beside`, where its files are there, or else from its folder of the mods folders `dirs`, and tells it where the title is in
/// memory: `size` bytes at `base`. By itself it looks for the title in all of the memory. One that Windows loaded with its `xinput1_4.dll` is asked the
/// same from where it lies: it answers that it runs already, or begins, and the log has it either way.
#[cfg(windows)]
pub(crate) fn start_the_menu_host(beside: Option<&Path>, dirs: &[PathBuf], base: usize, size: usize) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    let core = MENU_HOST[0];
    let there = folder_of_loaded(core);
    let beside = || beside.filter(|dir| MENU_HOST.iter().all(|file| dir.join(file).is_file())).map(Path::to_owned);
    let Some(home) = there.clone().or_else(beside).or_else(|| menu_hosts(dirs).next()) else { return };
    also_look_in(&home);
    if there.is_none()
        && let Err(code) = load_library(&home.join(core))
    {
        tracing::warn!(path = %home.join(core).display(), error = code, "mod failed to load");
        eprintln!("Mod {core} did not load (Windows error {code}): running without it.");
        return;
    }
    let name: Vec<u16> = core.encode_utf16().chain([0]).collect();
    let path: Vec<u16> = home.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a library that is there for good; its two functions have these forms (what it exports for programs that load it themselves). The title's
    // memory stays mapped, and `path` outlives the call.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        let set = GetProcAddress(module, c"vise_core_set_game_image".as_ptr().cast());
        let Some(start) = GetProcAddress(module, c"vise_core_bootstrap".as_ptr().cast()) else {
            tracing::warn!(path = %home.display(), "mods: {core} is of a version that cannot be started from here");
            return;
        };
        if let Some(set) = set {
            let set: unsafe extern "C" fn(*const c_void, u64) = std::mem::transmute(set);
            set(base as *const c_void, size as u64);
        }
        let start: unsafe extern "C" fn(*const u16) -> i32 = std::mem::transmute(start);
        let answer = start(path.as_ptr());
        let by_itself = there.is_some();
        if answer == 0 {
            tracing::warn!(path = %home.display(), told = set.is_some(), by_itself, "mods: {core} does not start: its own log, vise.log, may say why");
            eprintln!("Mod {core} did not start ({}): its own log may say why.", home.display());
            return;
        }
        tracing::info!(path = %home.display(), told = set.is_some(), answer, by_itself, "mod loaded: {core}, with what is in its folder");
        eprintln!("Mod {core} started ({}).", home.display());
    }
}

#[cfg(not(windows))]
pub(crate) fn start_the_menu_host(_beside: Option<&Path>, _dirs: &[PathBuf], _base: usize, _size: usize) {}

/// The folder of a library that is loaded.
#[cfg(windows)]
pub(crate) fn folder_of_loaded(file: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};

    let name: Vec<u16> = file.encode_utf16().chain([0]).collect();
    let mut path = vec![0u16; 1 << 15];
    // SAFETY: a NUL-terminated name, and our own room for the path.
    let n = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize
    };
    // (As long as its room: it was cut short.)
    let path = path.get(..n).filter(|path| !path.is_empty() && path.len() < 1 << 15)?;
    PathBuf::from(std::ffi::OsString::from_wide(path)).parent().map(Path::to_owned)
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

/// Whether a mod's file goes by the name of a library of Windows' or of the card's maker, which programs find by that name: it has to be there before
/// whoever asks for it. Any other changes the game, and is loaded once the game is in memory.
pub(crate) fn stands_in(path: &Path) -> bool {
    const NAMES: &[&str] = &[
        "d3d11", "d3d12", "d3d9", "dinput8", "dsound", "dxgi", "mfgunlocker", "nvngx", "nvngx_dlss", "nvngx_dlssd", "nvngx_dlssg", "version", "winhttp",
        "winmm", "xinput1_1", "xinput1_2", "xinput1_3", "xinput1_4", "xinput9_1_0", "xinputuap",
    ];
    has_ext(path, "dll") && NAMES.contains(&file_stem(path).to_ascii_lowercase().as_str())
}

/// The player's order, in a mods folder: one file name to a line, `#` before what is not one. The launcher's Mods page writes it.
const ORDER: &str = "mods-order.txt";
/// A longer one is no list of files.
const ORDER_MOST: u64 = 64 * 1024;

/// The file names `dir`'s list has, in small letters; none without a list.
pub(crate) fn order_of(dir: &Path) -> Vec<String> {
    let path = dir.join(ORDER);
    let short = std::fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= ORDER_MOST);
    let text = short.then(|| std::fs::read(&path).ok()).flatten().unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let names = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#'));
    names.map(str::to_ascii_lowercase).collect()
}

/// Puts the files of a mods folder in the order they are loaded in: by name, or, where the player made a list (`order`), those others look for
/// by name ([`stands_in`]), then the listed ones as they are listed, then the rest by name.
fn in_order(files: &mut [PathBuf], order: &[String]) {
    files.sort();
    if order.is_empty() {
        return;
    }
    let listed = |path: &Path| {
        let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        order.iter().position(|listed| *listed == name)
    };
    files.sort_by_key(|path| if stands_in(path) { (0, 0) } else { listed(path).map_or((2, 0), |place| (1, place)) });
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

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files with the
/// player's list for it, the folders in search order) with `load`, within a
/// folder by file name or as the player listed them ([`in_order`]), a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host leonida loads (one that is
/// not a duplicate of a host in an earlier folder), the `.asi` files wait for
/// the host's result: left to the host once it has loaded, else loaded by
/// leonida after it, as without a host.
pub(crate) fn load_folders(
    folders: Vec<(Vec<PathBuf>, Vec<String>)>,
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
    for (mut files, order) in folders {
        in_order(&mut files, &order);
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

/// Loads those of the `.dll` and `.asi` files of `dirs` that `now` says ([`load_folders`]).
pub(crate) fn load_dirs(dirs: &[PathBuf], now: impl Fn(&Path) -> bool) {
    let folders: Vec<(Vec<PathBuf>, Vec<String>)> = dirs
        .iter()
        .filter_map(|dir| Some((dir, std::fs::read_dir(dir).ok()?)))
        .map(|(dir, entries)| {
            let files = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (has_ext(p, "dll") || has_ext(p, "asi")) && now(p))
                .collect();
            (files, order_of(dir))
        })
        .collect();

    dirs.iter().for_each(|dir| also_look_in(dir));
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
