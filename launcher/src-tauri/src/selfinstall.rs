//! Mandy installs itself: a launcher started from where the release was unpacked (most often the Downloads folder), or
//! the standalone `Mandy.exe`, puts its program in a folder of its own, `<place the player chooses>\Mandy` (by default
//! `C:\Mandy`, on the system drive), starts from there and quits, so the updates and the shortcuts no longer depend on
//! the Downloads folder. Only the program goes there (the launcher, leonida.exe, the release files): the saves and the
//! shader cache stay where `config.rs` puts them (the launcher's settings folder under AppData), as before.
//!
//! - **Copy**: `leonida.exe` is beside `mandy-launcher.exe` (the zip was unpacked): the release files beside it, the
//!   names [`allowed_release_entry`] takes and nothing else, are copied and checked (size and SHA-256 of each copy).
//! - **Download**: the standalone exe, without `leonida.exe` beside it: the release of this launcher's own version
//!   (tag `v{CURRENT_VERSION}`) is downloaded and unpacked with the updater's checks, under the updater's rule: every
//!   host that answers, the forge and GitHub, must have it with the same SHA-256 (`updater.rs`). When that release is not
//!   there, a newer one is installed instead, with the same checks, and the box says so. When neither host answers
//!   nothing is installed, and the box says why.
//!
//! The installed launcher then removes, as best it can, what was left behind: the copied release files of the old
//! folder (each one only when the installed copy is the same bytes), and the folder only once empty; or the standalone
//! exe that installed it (its exact path, only while it is the same bytes). Nothing else is ever deleted.
//!
//! `%LOCALAPPDATA%\Programs\Mandy` is refused: the old v1 launcher is installed there with its own uninstaller.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::replace;
use crate::address_book::Known;
use crate::updater::{self, Fallback, Fetch, Log, NoRelease, Offer, Progress, allowed_release_entry};

/// The install folder's name: `<chosen folder>\Mandy`.
pub const FOLDER_NAME: &str = "Mandy";
/// The old Python launcher's folder (v1.5.0, with its Mandy.exe and uninstaller), under `%LOCALAPPDATA%\Programs`.
const LEGACY_FOLDER_NAME: &str = "Mandy";
/// The launcher's name in the release zip.
pub const LAUNCHER_EXE: &str = "mandy-launcher.exe";
#[cfg(not(windows))]
pub const NATIVE_LAUNCHER: &str = "Mandy";
pub(crate) const GAME_RUNTIME: &str = "leonida.exe";
/// The release's folders: what they hold is copied and cleaned with them (still only names the updater takes).
const RELEASE_FOLDERS: [&str; 4] = ["scripts", "licenses", "shader-replace", "native"];
/// Under this much free space on the program's drive the box warns (it does not block): the program takes a few
/// hundred MB (the saves and the shader cache are elsewhere).
pub const LOW_SPACE_BYTES: u64 = 1000 * 1000 * 1000;

/// The arguments the installed launcher is started with: the folder it was copied from, or the standalone exe that
/// downloaded it and that exe's SHA-256.
pub const ARG_FROM_FOLDER: &str = "--self-installed-from";
pub const ARG_FROM_STANDALONE: &str = "--self-installed-standalone";
pub const ARG_STANDALONE_SHA: &str = "--self-installed-sha";

/// What the first start does about the install.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// The exe runs from its install folder (the default `C:\Mandy`, or the one saved in the config) with leonida.exe
    /// beside it.
    Installed,
    /// The install is offered (the box before anything else).
    Offer,
    /// The exe runs from inside a zip (Windows' temporary folder, no leonida.exe beside it): extract it first.
    ExtractZip,
    /// Not a release layout (a developer's build, a portable config beside the exe, an exe of another name beside
    /// leonida.exe), or a package without the release files: nothing is offered.
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// The release files beside the exe are copied.
    Copy,
    /// The release of this version is downloaded (the standalone exe).
    Download,
}

/// A fixed drive of this PC and its space, for the box's quick choices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// `C:\`.
    pub root: PathBuf,
    /// Free bytes this user can use.
    pub free_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: State,
    pub mode: Option<Mode>,
    /// Where Mandy installs itself unless the player picks another place: `Mandy` on the system drive.
    pub default_dir: PathBuf,
    /// The folder the exe runs from now.
    pub current_dir: PathBuf,
    /// The fixed drives and their free space.
    pub drives: Vec<Drive>,
    /// Under this many free bytes the box warns.
    pub low_space_bytes: u64,
    /// The standalone Mandy.exe was saved straight into Mandy's folder, without the program beside it or beside an older
    /// one: the download goes into this same folder, pre-chosen.
    pub in_place: bool,
    /// The version of the Mandy there, when the exe is a newer one saved beside it.
    pub older: Option<String>,
}

/// What the decision reads; [`Places::of_this_process`] for the running launcher, tests give their own.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub exe: PathBuf,
    /// `%SystemDrive%\` (`C:\`): the default install goes there.
    pub system_drive: Option<PathBuf>,
    pub drives: Vec<Drive>,
    pub local_app_data: Option<PathBuf>,
    /// Windows' temporary folders (`%TEMP%`, `%TMP%`): where Explorer runs an exe opened inside a zip.
    pub temp_dirs: Vec<PathBuf>,
    /// Synchronised folders (OneDrive's): no install goes there.
    pub sync_dirs: Vec<PathBuf>,
    /// The install folder saved in launcher-config.json after a first install (`installDir`), if any.
    pub configured: Option<PathBuf>,
    /// launcher-config.json is beside the exe: a portable setup, left where it is.
    pub portable: bool,
    /// The version of the `mandy-launcher.exe` beside the exe, when that is another file.
    pub beside: Option<String>,
    /// The PC's package manager installed the exe ([`is_packaged`]): the folder its package has the release files in.
    pub package: Option<PathBuf>,
    /// The version of the program in the install folder ([`updater::runtime_version`]), when it was noted.
    pub installed: Option<String>,
}

/// Where a Linux package (`scripts/make-release-linux.sh`) has the release files. They are installed from there as from an
/// unpacked zip: the game's program needs a folder it can write in.
const PACKAGE_DIR: &str = "/usr/share/mandy";

/// Whether `exe` is where a Linux distribution's packages (deb, rpm, pacman) put programs. The player cannot write
/// there, and the package manager alone updates what is in it: a copy made elsewhere would stay old for good.
pub fn is_packaged(exe: &Path) -> bool {
    cfg!(target_os = "linux") && exe.starts_with("/usr") && !exe.starts_with("/usr/local")
}

impl Places {
    pub fn of_this_process(configured: &Path) -> Result<Self> {
        let exe = std::env::current_exe().context("Locating the launcher's exe")?;
        let env_dir = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let mut temp_dirs = vec![std::env::temp_dir()];
        temp_dirs.extend(["TEMP", "TMP"].into_iter().filter_map(env_dir));
        let sync_dirs = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].into_iter().filter_map(env_dir).collect();
        let portable = exe.parent().is_some_and(|dir| dir.join("launcher-config.json").is_file());
        #[cfg(windows)]
        let system_drive = env_dir("SystemDrive").map(|drive| {
            let mut root = drive.into_os_string();
            root.push("\\");
            PathBuf::from(root)
        });
        #[cfg(not(windows))]
        let system_drive = env_dir("HOME");
        let beside = exe.with_file_name(LAUNCHER_EXE);
        let beside = if same_dir(&beside, &exe) { None } else { file_version(&beside) };
        Ok(Self {
            beside,
            package: is_packaged(&exe).then(|| PACKAGE_DIR.into()),
            installed: updater::runtime_version(configured),
            exe,
            system_drive,
            drives: fixed_drives(),
            local_app_data: env_dir("LOCALAPPDATA"),
            temp_dirs,
            sync_dirs,
            configured: Some(configured.to_owned()).filter(|dir| !dir.as_os_str().is_empty()),
            portable,
        })
    }
}

fn legacy_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Programs").join(LEGACY_FOLDER_NAME)
}

/// The first start's decision (see [`State`]).
pub fn status(places: &Places) -> Status {
    let current_dir = places.exe.parent().map(Path::to_owned).unwrap_or_default();
    let system = places.system_drive.clone().or_else(|| places.drives.first().map(|d| d.root.clone()));
    let default = system.map(|root| root.join(FOLDER_NAME)).unwrap_or_default();
    let status = |state, mode| Status {
        state,
        mode,
        default_dir: default.clone(),
        current_dir: current_dir.clone(),
        drives: places.drives.clone(),
        low_space_bytes: LOW_SPACE_BYTES,
        in_place: false,
        older: None,
    };
    if default.as_os_str().is_empty() || current_dir.as_os_str().is_empty() || places.portable {
        return status(State::Skip, None);
    }
    if let Some(package) = &places.package {
        let newer = package.join(GAME_RUNTIME);
        if !newer.is_file() {
            return status(State::Skip, None);
        }
        // The package manager replaces its own files only: what was installed from them is offered the newer ones here.
        let installed = places.configured.as_deref().filter(|dir| dir.join(GAME_RUNTIME).is_file());
        let Some(dir) = installed else { return status(State::Offer, Some(Mode::Copy)) };
        // The package's files are this launcher's version. A newer one there is from the launcher's own update: it stays.
        let own_update = places.installed.as_deref().is_some_and(|there| updater::is_newer(updater::CURRENT_VERSION, there));
        if own_update || same_file(&newer, &dir.join(GAME_RUNTIME)) {
            return status(State::Installed, None);
        }
        let offer = status(State::Offer, Some(Mode::Copy));
        return Status { in_place: true, older: places.installed.clone(), current_dir: dir.to_owned(), ..offer };
    }
    // A newer Mandy.exe saved in the folder of an older Mandy: started as it is, it would run the older game for good, as
    // no update is newer than itself.
    let older = places.beside.clone().filter(|version| {
        current_dir.join(GAME_RUNTIME).is_file() && updater::is_newer(version, updater::CURRENT_VERSION)
    });
    if older.is_some() {
        return Status { in_place: true, older, ..status(State::Offer, Some(Mode::Download)) };
    }
    let in_install_dir =
        same_dir(&current_dir, &default) || places.configured.as_deref().is_some_and(|dir| same_dir(&current_dir, dir));
    if in_install_dir {
        // The install folder without leonida.exe (the standalone exe saved there): not installed yet; the program is
        // downloaded into this same folder.
        if !current_dir.join(GAME_RUNTIME).is_file() {
            return Status { in_place: true, ..status(State::Offer, Some(Mode::Download)) };
        }
        return status(State::Installed, None);
    }
    if current_dir.join(GAME_RUNTIME).is_file() {
        let named_as_released = places.exe.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            #[cfg(windows)]
            {
                name.eq_ignore_ascii_case(LAUNCHER_EXE)
            }
            #[cfg(not(windows))]
            {
                name.eq_ignore_ascii_case(LAUNCHER_EXE) || name.eq_ignore_ascii_case(NATIVE_LAUNCHER)
            }
        });
        return if named_as_released { status(State::Offer, Some(Mode::Copy)) } else { status(State::Skip, None) };
    }
    if places.temp_dirs.iter().any(|temp| is_within(&current_dir, temp)) {
        return status(State::ExtractZip, None);
    }
    status(State::Offer, Some(Mode::Download))
}

/// Where Mandy installs itself on this PC unless the player picks another place.
#[cfg(target_os = "linux")]
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|home| !home.is_empty()).map(|home| PathBuf::from(home).join(FOLDER_NAME))
}

/// The version of the program in `folder`, when it is a newer one than `version`: a package's files are not put over it.
/// (One whose version was never noted is from before every install noted it, so from an older launcher.)
pub fn newer_there(folder: &Path, version: &str) -> Option<String> {
    let there = updater::runtime_version(folder).filter(|_| folder.join(GAME_RUNTIME).is_file())?;
    updater::is_newer(version, &there).then_some(there)
}

/// The folder of the program in use before a package's was installed in `target`, which PLAY leaves for that one: `in_use`
/// is the leonida.exe of the settings. None when there is no such folder, or when its program is newer than what
/// `target` has now (it stays in use then).
pub fn left_for_the_package(in_use: &Path, target: &Path) -> Option<PathBuf> {
    let folder = in_use.parent().filter(|folder| !folder.as_os_str().is_empty() && !same_dir(folder, target))?;
    let installed = updater::runtime_version(target).unwrap_or_else(|| updater::CURRENT_VERSION.to_owned());
    newer_there(folder, &installed).is_none().then(|| folder.to_owned())
}

/// Whether two files hold the same bytes; read only when their sizes are the same.
fn same_file(a: &Path, b: &Path) -> bool {
    let size = |file: &Path| fs::metadata(file).ok().map(|meta| meta.len());
    size(a) == size(b) && matches!((file_digest(a), file_digest(b)), (Ok(a), Ok(b)) if a == b)
}

/// A path's comparable form: resolved when it exists, without the `\\?\` prefix, `\` separators, no trailing `\`,
/// lower case (Windows' names are case-insensitive).
fn comparable(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let text = resolved.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\UNC\").map(|rest| format!(r"\\{rest}")).unwrap_or(text);
    let text = text.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(text);
    text.trim_end_matches('\\').to_lowercase()
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    !a.as_os_str().is_empty() && !b.as_os_str().is_empty() && comparable(a) == comparable(b)
}

/// `path` is `dir` or inside it.
pub fn is_within(path: &Path, dir: &Path) -> bool {
    if path.as_os_str().is_empty() || dir.as_os_str().is_empty() {
        return false;
    }
    let (path, dir) = (comparable(path), comparable(dir));
    path == dir || path.starts_with(&format!("{dir}\\"))
}

/// The folders no install goes in: Program Files (they need administrator rights) and Windows'.
pub fn forbidden_of_this_pc() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "SystemRoot", "windir"]
        .into_iter()
        .filter_map(|key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from))
        .collect()
}

/// A folder a sync client keeps (OneDrive's, under its own name or "OneDrive - Company", or Dropbox's).
fn is_synced(path: &Path, sync_dirs: &[PathBuf]) -> bool {
    sync_dirs.iter().any(|dir| is_within(path, dir))
        || path.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_lowercase();
            name.starts_with("onedrive") || name == "dropbox"
        })
}

/// The version Windows shows for an exe (`2.1.4`); none for a file without one.
pub(crate) fn file_version(file: &Path) -> Option<String> {
    file_numbers(file).map(|[major, minor, patch, _]| format!("{major}.{minor}.{patch}"))
}

/// The four numbers of the version of an exe or a DLL.
#[cfg(windows)]
pub(crate) fn file_numbers(file: &Path) -> Option<[u32; 4]> {
    use windows::{
        Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW},
        core::{HSTRING, w},
    };
    let name = HSTRING::from(file.as_os_str());
    // SAFETY: the buffer has the size Windows asked for, and outlives the pointer into it, which is read once.
    let info = unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        let mut bytes = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, bytes.as_mut_ptr().cast()).ok()?;
        let (mut at, mut length) = (std::ptr::null_mut(), 0);
        let found = VerQueryValueW(bytes.as_ptr().cast(), w!("\\"), &mut at, &mut length).as_bool();
        (found && !at.is_null() && length as usize >= size_of::<VS_FIXEDFILEINFO>())
            .then(|| at.cast::<VS_FIXEDFILEINFO>().read_unaligned())?
    };
    let (high, low) = (info.dwFileVersionMS, info.dwFileVersionLS);
    Some([high >> 16, high & 0xffff, low >> 16, low & 0xffff])
}

/// The same numbers, without Windows.
#[cfg(not(windows))]
pub(crate) fn file_numbers(file: &Path) -> Option<[u32; 4]> {
    numbers_in(&fs::read(file).ok()?)
}

/// The same numbers, read from the file's own version resource: a block named `VS_VERSION_INFO` (UTF-16), then, on a
/// multiple of four bytes, the VS_FIXEDFILEINFO that Windows reads.
pub(crate) fn numbers_in(bytes: &[u8]) -> Option<[u32; 4]> {
    if !bytes.starts_with(b"MZ") {
        return None;
    }
    let name: Vec<u8> = "VS_VERSION_INFO\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let after = bytes.windows(name.len()).position(|part| part == name)? + name.len();
    let fixed = after + bytes.get(after..after + 8)?.windows(4).position(|part| part == 0xfeef_04bd_u32.to_le_bytes())?;
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(fixed + at..fixed + at + 4)?.try_into().ok()?));
    let (high, low) = (word(8)?, word(12)?);
    Some([high >> 16, high & 0xffff, low >> 16, low & 0xffff])
}

/// The install folder for a place the player chose: `<chosen>\Mandy` (a drive's root gives `X:\Mandy`), or the
/// chosen folder itself when it is already called `Mandy` or holds the Mandy this exe was saved beside; or why not there.
pub fn resolve_target(chosen: &Path, places: &Places, mode: Mode, forbidden: &[PathBuf]) -> Result<PathBuf> {
    ensure!(chosen.is_absolute(), "Choose a full folder path ({} is not one)", chosen.display());
    let named_ours = chosen.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(FOLDER_NAME));
    let holds_ours = places.beside.is_some() && places.exe.parent().is_some_and(|dir| same_dir(dir, chosen));
    let target = if named_ours || holds_ours { chosen.to_owned() } else { chosen.join(FOLDER_NAME) };
    for dir in forbidden {
        ensure!(
            !is_within(&target, dir),
            "Mandy cannot be installed in {}: Program Files and Windows' folders need administrator rights. Choose a folder of your own.",
            target.display()
        );
    }
    ensure!(
        !is_synced(&target, &places.sync_dirs),
        "{} is in a synchronised folder (OneDrive): the 15 GB shader cache and the saves would be uploaded. Choose a folder outside it.",
        target.display()
    );
    if let Some(local) = places.local_app_data.as_deref() {
        ensure!(
            !is_within(&target, &legacy_dir(local)),
            "{} is the old Mandy launcher's folder (v1.5, with its own uninstaller): choose another folder.",
            target.display()
        );
    }
    let current = places.exe.parent().unwrap_or(Path::new(""));
    if mode == Mode::Copy && !same_dir(&target, current) {
        ensure!(
            !is_within(&target, current),
            "{} is inside the folder Mandy runs from now: choose another folder.",
            target.display()
        );
    }
    Ok(target)
}

/// Free bytes this user can use on the drive of `path` (its nearest existing folder).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|dir| dir.is_dir())?;
    drive_space(existing).map(|(free, _)| free)
}

/// The free bytes of a drive, and its size.
#[cfg(windows)]
pub fn drive_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::PCWSTR};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: the wide string outlives the call; the two outputs are this frame's.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

#[cfg(target_os = "linux")]
pub fn drive_space(path: &Path) -> Option<(u64, u64)> {
    crate::linux::statvfs_space(path)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn drive_space(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// This PC's fixed drives (no removable, network or optical ones), with their space.
#[cfg(windows)]
pub fn fixed_drives() -> Vec<Drive> {
    use windows::{
        Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        core::PCWSTR,
    };
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let root = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain(Some(0)).collect();
            // SAFETY: the wide string outlives the call.
            let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            if kind != DRIVE_FIXED {
                return None;
            }
            let (free_bytes, total_bytes) = drive_space(&root)?;
            Some(Drive { root, free_bytes, total_bytes })
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub fn fixed_drives() -> Vec<Drive> {
    crate::linux::mounted_drives()
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn fixed_drives() -> Vec<Drive> {
    Vec::new()
}

/// The folder can be made and written by this user (no administrator rights): a temporary file is made and removed.
pub fn ensure_writable(dir: &Path) -> Result<()> {
    let check = || -> Result<()> {
        fs::create_dir_all(dir)?;
        NamedTempFile::new_in(dir)?;
        Ok(())
    };
    check().map_err(|error| {
        anyhow::anyhow!("Mandy cannot write in {} ({error:#}): choose a folder of your own.", dir.display())
    })
}

/// The release files in `dir`, relative to it: the names [`allowed_release_entry`] takes at its root and in the
/// release's folders, no link followed. Sorted.
pub fn release_files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    fn walk(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let folder = root.join(rel);
        let entries = fs::read_dir(&folder).with_context(|| format!("Reading {}", folder.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("Reading {}", folder.display()))?;
            let kind = entry.file_type()?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            let child = rel.join(&name);
            if kind.is_file() {
                let text = child.to_string_lossy().replace('\\', "/");
                if allowed_release_entry(&text).is_some() {
                    out.push(child);
                }
            } else if kind.is_dir() && (!rel.as_os_str().is_empty() || RELEASE_FOLDERS.contains(&name.as_str())) {
                walk(root, &child, out)?;
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, Path::new(""), &mut files)?;
    files.sort();
    Ok(files)
}

/// Size and SHA-256 of a file.
pub fn file_digest(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buffer).with_context(|| format!("Reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hasher.update(&buffer[..n]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

/// Copies the release files beside the exe (`from`) into `to` ([`put`]). `leonida.exe` and `mandy-launcher.exe` must be
/// among them.
/// Returns the files copied (relative).
pub fn copy_release(from: &Path, to: &Path, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
    let files = release_files_in(from)?;
    #[cfg(windows)]
    let required_files = [LAUNCHER_EXE, GAME_RUNTIME];
    #[cfg(not(windows))]
    let required_files = [GAME_RUNTIME];
    for required in required_files {
        ensure!(
            files.iter().any(|f| f == Path::new(required)),
            "{required} is missing beside the launcher: extract the whole zip again."
        );
    }
    let read = |rel: &PathBuf| {
        fs::read(from.join(rel)).map(|bytes| (rel.clone(), bytes)).with_context(|| format!("Reading {}", rel.display()))
    };
    put(to, files.iter().map(read).collect::<Result<_>>()?, progress)
}

/// Puts the program's files in `to`, all of them or none ([`replace`]), the launcher last. Returns their names.
fn put(to: &Path, mut files: Vec<(PathBuf, Vec<u8>)>, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
    updater::ensure_game_closed(to)?;
    files.sort_by_key(|(rel, _)| rel == Path::new(LAUNCHER_EXE));
    let total: u64 = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
    let mut done = 0;
    replace::replace_all(to, &files, |rel, bytes| {
        done += bytes;
        progress("installing", format!("Installing Mandy… {}", rel.display()), done, Some(total));
    })?;
    files.sort();
    Ok(files.into_iter().map(|(rel, _)| rel).collect())
}

/// The release a standalone exe installs, and the version it asked for.
pub struct Release {
    pub offer: Offer,
    pub wanted: String,
    /// Its own was looked for and is not there.
    missing: bool,
}

impl Release {
    /// Its own release was not there: another version is installed instead.
    pub fn fallback(&self) -> Option<Fallback> {
        (self.missing && self.offer.version != self.wanted)
            .then(|| Fallback { wanted: self.wanted.clone(), latest: self.offer.version.clone() })
    }
}

/// The release the standalone exe of `version` installs ([`updater::find_own`]): what the places of the address book agree
/// on now, when it is not older; else the one of its own tag (`v{version}`), or, when that one is not there, the newest one,
/// as long as it is newer than `version` (never a downgrade).
pub fn resolve_release(fetch: &dyn Fetch, version: &str, book: &Known, log: Log<'_>) -> Result<Release> {
    let (offer, missing) = updater::find_own(fetch, version, book, log)?
        .with_context(|| format!("no release v{version} of Mandy, nor a newer one, on every host that answers"))
        .context(NoRelease::NotAvailable)?;
    Ok(Release { offer, wanted: version.to_owned(), missing })
}

/// Downloads `release` through `fetch` ([`updater::download_verified_zip_with`]), checks it (its SHA-256, the size
/// limits, the allowed hosts, the names the updater takes) and unpacks it into `to`; each file written is read back and
/// checked. Nothing is kept when a check fails. The launcher installed is the release's own mandy-launcher.exe
/// (required), so its version is the release's and the updater does not offer that same release again.
pub fn install_release(fetch: &dyn Fetch, release: &Release, to: &Path, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
    let zip = updater::download_verified_zip_with(fetch, &release.offer, None, progress)?;
    let archive = zip.reopen().context("Reopening the downloaded release")?;
    let release = updater::read_release_archive(archive)?;
    drop(zip);
    let launcher = release.launcher.context("The release has no mandy-launcher.exe")?;
    ensure!(
        release.entries.iter().any(|(rel, _)| rel == Path::new(GAME_RUNTIME)),
        "The release has no {GAME_RUNTIME}"
    );
    let mut files: Vec<(PathBuf, Vec<u8>)> = release.entries;
    files.push((PathBuf::from(LAUNCHER_EXE), launcher));
    put(to, files, progress)
}

/// What the installed launcher has to remove of the place it was installed from, from its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leftover {
    /// The folder the release was copied from.
    Folder(PathBuf),
    /// The standalone exe that downloaded the release, and its SHA-256 then.
    Standalone { exe: PathBuf, sha256: String },
}

impl Leftover {
    pub fn args(&self) -> Vec<OsString> {
        match self {
            Leftover::Folder(dir) => vec![ARG_FROM_FOLDER.into(), dir.into()],
            Leftover::Standalone { exe, sha256 } => {
                vec![ARG_FROM_STANDALONE.into(), exe.into(), ARG_STANDALONE_SHA.into(), sha256.into()]
            }
        }
    }

    pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let args: Vec<OsString> = args.into_iter().collect();
        let value = |flag: &str| {
            args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).filter(|v| !v.is_empty()).cloned()
        };
        if let Some(dir) = value(ARG_FROM_FOLDER) {
            return Some(Leftover::Folder(PathBuf::from(dir)));
        }
        let exe = value(ARG_FROM_STANDALONE)?;
        let sha256 = value(ARG_STANDALONE_SHA)?.into_string().ok()?;
        Some(Leftover::Standalone { exe: PathBuf::from(exe), sha256 })
    }

    /// The path a notice names when it could not all be removed.
    pub fn path(&self) -> &Path {
        match self {
            Leftover::Folder(dir) => dir,
            Leftover::Standalone { exe, .. } => exe,
        }
    }
}

/// Removes one file, trying again while it is held (the old launcher still closing) until `deadline`.
fn remove_with_retries(file: &Path, deadline: Instant) -> Result<()> {
    loop {
        match fs::remove_file(file) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                if Instant::now() >= deadline {
                    return Err(error).with_context(|| format!("Removing {}", file.display()));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// The installed launcher (in `installed`) removes what it was installed from, as best it can, waiting up to `wait`
/// for a file still held: see [`remove_old_folder`] and [`remove_standalone`].
pub fn clean_up(leftover: &Leftover, installed: &Path, wait: Duration) -> Result<()> {
    match leftover {
        Leftover::Folder(old) => remove_old_folder(old, installed, wait),
        Leftover::Standalone { exe, sha256 } => remove_standalone(exe, sha256, installed, wait),
    }
}

/// Removes from `old` only the release files ([`release_files_in`]) whose installed copy in `installed` is the same
/// bytes, then the release's folders and `old` itself only when they are empty. Never anything else: a file of
/// another name, a changed file and the zip stay. An error says what stayed.
pub fn remove_old_folder(old: &Path, installed: &Path, wait: Duration) -> Result<()> {
    ensure!(
        !is_within(installed, old) && !is_within(old, installed),
        "The old copy {} and the installed one are the same folder",
        old.display()
    );
    if !old.is_dir() {
        return Ok(());
    }
    let deadline = Instant::now() + wait;
    let mut kept = Vec::new();
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut files = release_files_in(old)?;
    // Linux's launcher and the noted version have no name of the Windows release, which is what the updater takes.
    #[cfg(target_os = "linux")]
    let linuxs = [NATIVE_LAUNCHER, updater::RUNTIME_VERSION_FILE].map(PathBuf::from);
    #[cfg(target_os = "linux")]
    files.extend(linuxs.into_iter().filter(|name| old.join(name).is_file()));
    for rel in files {
        let (file, copy) = (old.join(&rel), installed.join(&rel));
        let same = copy.is_file() && matches!((file_digest(&file), file_digest(&copy)), (Ok(a), Ok(b)) if a == b);
        if !same || remove_with_retries(&file, deadline).is_err() {
            kept.push(rel);
        }
    }
    // The release's folders, deepest first, then the folder itself: each only when empty (remove_dir refuses others).
    let mut dirs = Vec::new();
    for name in RELEASE_FOLDERS {
        collect_dirs(&old.join(name), &mut dirs);
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in dirs {
        let _ = fs::remove_dir(dir);
    }
    let _ = fs::remove_dir(old);
    if !kept.is_empty() {
        bail!("{} file(s) of the old copy in {} could not be removed", kept.len(), old.display());
    }
    Ok(())
}

fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(meta) = fs::symlink_metadata(dir) else { return };
    if !meta.is_dir() {
        return;
    }
    out.push(dir.to_owned());
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                collect_dirs(&entry.path(), out);
            }
        }
    }
}

/// Removes the standalone exe that installed this launcher: that exact file, only while it is an `.exe` with the
/// SHA-256 it had when it started the install, and never the installed launcher (the same path: nothing to remove).
pub fn remove_standalone(exe: &Path, sha256: &str, installed: &Path, wait: Duration) -> Result<()> {
    ensure!(
        exe.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe")),
        "{} is not an exe",
        exe.display()
    );
    if same_dir(exe, &installed.join(LAUNCHER_EXE)) {
        return Ok(());
    }
    if !exe.exists() {
        return Ok(());
    }
    ensure!(fs::symlink_metadata(exe)?.is_file(), "{} is not a file", exe.display());
    let (_, actual) = file_digest(exe)?;
    ensure!(actual.eq_ignore_ascii_case(sha256), "{} changed since the install: it stays", exe.display());
    remove_with_retries(exe, Instant::now() + wait)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use crate::updater::{Host, tests::{Table, api}};

    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// An unpacked release: the zip's names, two shader files and a script, and things that are not the release's.
    fn unpacked(dir: &Path) {
        for name in [
            LAUNCHER_EXE,
            GAME_RUNTIME,
            "pipeline-recipes.bin",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "msvcp140.dll",
            "LICENSE",
        ] {
            write(&dir.join(name), format!("bytes of {name}").as_bytes());
        }
        write(&dir.join("shader-replace").join("0011.compute.dxil"), b"dxil");
        write(&dir.join("shader-replace").join("0011.compute.views"), b"views");
        write(&dir.join("scripts").join("play.ps1"), b"script");
    }

    /// A PC whose system drive is `<root>\C` and second drive `<root>\D` (folders standing for drives).
    fn places(exe: &Path, root: &Path) -> Places {
        let drive = |name: &str, free: u64| Drive { root: root.join(name), free_bytes: free, total_bytes: free * 2 };
        Places {
            exe: exe.to_owned(),
            system_drive: Some(root.join("C")),
            drives: vec![drive("C", 10_000_000_000), drive("D", 900_000_000_000)],
            local_app_data: Some(root.join("C").join("Users").join("Player").join("AppData").join("Local")),
            temp_dirs: vec![],
            sync_dirs: vec![root.join("C").join("Users").join("Player").join("OneDrive")],
            configured: None,
            portable: false,
            beside: None,
            package: None,
            installed: None,
        }
    }

    fn no_progress() -> impl Fn(&str, String, u64, Option<u64>) {
        |_, _, _, _| {}
    }

    /// What the launcher does for the standalone exe of `version`: the release resolved, then installed.
    fn download_release(fetch: &dyn Fetch, version: &str, to: &Path, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
        install_release(fetch, &resolve_release(fetch, version, &Known::default(), &|_| {})?, to, progress)
    }

    /// The default is `Mandy` on the system drive, even when another drive has more room; every fixed drive is listed.
    #[test]
    fn the_default_is_mandy_on_the_system_drive_with_the_drives_listed() {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("Downloads").join("mandy-win64");
        unpacked(&downloads);
        let status = status(&places(&downloads.join(LAUNCHER_EXE), root.path()));
        assert_eq!((status.state, status.mode), (State::Offer, Some(Mode::Copy)));
        assert_eq!(status.default_dir, root.path().join("C").join("Mandy"));
        assert_eq!(status.current_dir, downloads);
        assert_eq!(status.drives.len(), 2);
        assert_eq!(status.low_space_bytes, 1_000_000_000);
    }

    #[test]
    fn already_installed_in_the_default_folder_or_the_configured_one() {
        let root = tempfile::tempdir().unwrap();
        let default = root.path().join("C").join("Mandy");
        unpacked(&default);
        assert_eq!(status(&places(&default.join(LAUNCHER_EXE), root.path())).state, State::Installed);
        // The same folder written another way (case) is the same folder on Windows.
        #[cfg(windows)]
        {
            let upper = PathBuf::from(default.to_string_lossy().to_uppercase()).join(LAUNCHER_EXE);
            assert_eq!(status(&places(&upper, root.path())).state, State::Installed);
        }

        let chosen = root.path().join("D").join("Games").join("Mandy");
        unpacked(&chosen);
        let mut there = places(&chosen.join(LAUNCHER_EXE), root.path());
        assert_eq!(status(&there).state, State::Offer, "not the saved folder yet");
        there.configured = Some(chosen.clone());
        assert_eq!(status(&there).state, State::Installed);
    }

    /// A Linux package: its files are installed as those of an unpacked zip, and offered again once the package manager
    /// brought others; never over a newer one.
    #[cfg(not(windows))]
    #[test]
    fn a_package_installs_its_files_and_offers_the_next_ones() {
        let root = tempfile::tempdir().unwrap();
        let (package, home) = (root.path().join("usr/share/mandy"), root.path().join("C").join("Mandy"));
        let mut here = places(Path::new("/usr/bin/Mandy"), root.path());
        here.package = Some(package.clone());
        assert_eq!(status(&here).state, State::Skip, "a package of the launcher alone");

        unpacked(&package);
        let first = status(&here);
        assert_eq!((first.state, first.mode, first.in_place), (State::Offer, Some(Mode::Copy), false));
        assert_eq!(first.default_dir, home);
        copy_release(&package, &home, &no_progress()).unwrap();
        here.configured = Some(home.clone());
        assert_eq!(status(&here).state, State::Installed);

        // The next package, another build of the same version, and one installed before versions were noted.
        write(&package.join(GAME_RUNTIME), b"the next game");
        for installed in [Some("0.9.0"), Some(updater::CURRENT_VERSION), None] {
            here.installed = installed.map(str::to_owned);
            let next = status(&here);
            assert_eq!((next.state, next.mode, next.in_place), (State::Offer, Some(Mode::Copy), true));
            assert_eq!((next.older.as_deref(), &next.current_dir), (installed, &home));
        }
        // The launcher's own update was faster than the package.
        here.installed = Some("999.0.0".into());
        assert_eq!(status(&here).state, State::Installed);
    }

    /// An older package never goes over a newer program, wherever the player has it.
    #[test]
    fn a_newer_program_in_the_chosen_folder_is_seen() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("Mandy");
        assert_eq!(newer_there(&home, "2.2.2"), None, "no folder");
        write(&home.join(GAME_RUNTIME), b"the game");
        assert_eq!(newer_there(&home, "2.2.2"), None, "a version never noted");
        for (there, newer) in [("2.2.1", false), ("2.2.2", false), ("2.2.3", true), ("2.10.0", true)] {
            updater::note_runtime_version(&home, there).unwrap();
            assert_eq!(newer_there(&home, "2.2.2").as_deref(), newer.then_some(there), "{there}");
        }
        fs::remove_file(home.join(GAME_RUNTIME)).unwrap();
        assert_eq!(newer_there(&home, "2.2.2"), None, "a note without its program");
    }

    /// PLAY starts what the package just installed, not the program used before it, unless that one is newer.
    #[test]
    fn play_leaves_the_older_program_for_the_packages() {
        let root = tempfile::tempdir().unwrap();
        let (old, home) = (root.path().join("unpacked"), root.path().join("Mandy"));
        write(&old.join(GAME_RUNTIME), b"the old game");
        write(&home.join(GAME_RUNTIME), b"the game");
        updater::note_runtime_version(&home, "2.2.2").unwrap();
        let in_use = old.join(GAME_RUNTIME);
        assert_eq!(left_for_the_package(&in_use, &home), Some(old.clone()), "a version never noted");
        updater::note_runtime_version(&old, "2.2.1").unwrap();
        assert_eq!(left_for_the_package(&in_use, &home), Some(old.clone()));
        updater::note_runtime_version(&old, "2.2.3").unwrap();
        assert_eq!(left_for_the_package(&in_use, &home), None, "newer than the package's: it stays in use");
        assert_eq!(left_for_the_package(&home.join(GAME_RUNTIME), &home), None, "the same one");
        assert_eq!(left_for_the_package(Path::new(""), &home), None, "none in use");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_folders_of_the_package_manager_are_packaged() {
        assert!(is_packaged(Path::new("/usr/bin/Mandy")));
        assert!(is_packaged(Path::new("/usr/lib/mandy/Mandy")));
        for own in ["/usr/local/bin/Mandy", "/home/player/Mandy/Mandy", "/home/player/usr/bin/Mandy", "/usrdata/Mandy"] {
            assert!(!is_packaged(Path::new(own)), "{own}");
        }
    }

    /// The standalone Mandy.exe saved straight into C:\Mandy (or the saved install folder): no leonida.exe beside it,
    /// so it is not installed; the download goes into that same folder.
    #[test]
    fn the_install_folder_without_leonida_exe_downloads_into_itself() {
        let root = tempfile::tempdir().unwrap();
        let default = root.path().join("C").join("Mandy");
        write(&default.join("Mandy.exe"), b"standalone");
        let alone = status(&places(&default.join("Mandy.exe"), root.path()));
        assert_eq!((alone.state, alone.mode, alone.in_place), (State::Offer, Some(Mode::Download), true));
        assert_eq!(alone.current_dir, default);
        // The download's target is that folder itself.
        let here = places(&default.join("Mandy.exe"), root.path());
        assert_eq!(resolve_target(&alone.current_dir, &here, Mode::Download, &[]).unwrap(), default);
        // The configured folder too.
        let chosen = root.path().join("D").join("Games").join("Mandy");
        write(&chosen.join(LAUNCHER_EXE), b"launcher");
        let mut there = places(&chosen.join(LAUNCHER_EXE), root.path());
        there.configured = Some(chosen.clone());
        let configured = status(&there);
        assert_eq!((configured.state, configured.in_place), (State::Offer, true));
        // Once the program is there, it is installed.
        write(&default.join(GAME_RUNTIME), b"game");
        let installed = status(&places(&default.join(LAUNCHER_EXE), root.path()));
        assert_eq!((installed.state, installed.in_place), (State::Installed, false));
        // Elsewhere, nothing is pre-chosen.
        let downloads = root.path().join("Downloads");
        write(&downloads.join("Mandy.exe"), b"standalone");
        assert!(!status(&places(&downloads.join("Mandy.exe"), root.path())).in_place);
    }

    /// The download into the folder the standalone exe runs from, then the clean-up: Mandy.exe goes, the installed
    /// mandy-launcher.exe stays even when it is the very path the clean-up was given.
    #[test]
    fn the_clean_up_never_removes_the_installed_launcher() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("C").join("Mandy");
        write(&folder.join("Mandy.exe"), b"standalone");
        let (_, sha) = file_digest(&folder.join("Mandy.exe")).unwrap();
        download_release(&published("2.0.0", &release_zip()), "2.0.0", &folder, &no_progress()).unwrap();
        assert_eq!(fs::read(folder.join(LAUNCHER_EXE)).unwrap(), b"launcher");
        remove_standalone(&folder.join("Mandy.exe"), &sha, &folder, Duration::ZERO).unwrap();
        assert!(!folder.join("Mandy.exe").exists());
        let (_, installed_sha) = file_digest(&folder.join(LAUNCHER_EXE)).unwrap();
        remove_standalone(&folder.join(LAUNCHER_EXE), &installed_sha, &folder, Duration::ZERO).unwrap();
        let upper = PathBuf::from(folder.to_string_lossy().to_uppercase()).join("MANDY-LAUNCHER.EXE");
        remove_standalone(&upper, &installed_sha, &folder, Duration::ZERO).unwrap();
        assert!(folder.join(LAUNCHER_EXE).is_file(), "the installed launcher is never the standalone to remove");
        assert!(folder.join(GAME_RUNTIME).is_file());
    }

    #[test]
    fn an_exe_run_inside_a_zip_says_extract_it_first() {
        let root = tempfile::tempdir().unwrap();
        let temp = root.path().join("Temp");
        let inside = temp.join("Temp1_mandy-win64.zip");
        write(&inside.join(LAUNCHER_EXE), b"exe");
        let mut zip = places(&inside.join(LAUNCHER_EXE), root.path());
        zip.temp_dirs = vec![temp.clone()];
        assert_eq!(status(&zip).state, State::ExtractZip);
        // The whole zip extracted in a temporary folder (leonida.exe beside) is an unpacked release.
        write(&inside.join(GAME_RUNTIME), b"game");
        assert_eq!(status(&zip).state, State::Offer);
    }

    #[test]
    fn the_standalone_exe_downloads_and_other_layouts_are_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("Downloads");
        write(&downloads.join("Mandy.exe"), b"exe");
        let alone = status(&places(&downloads.join("Mandy.exe"), root.path()));
        assert_eq!((alone.state, alone.mode), (State::Offer, Some(Mode::Download)));
        // An exe of another name beside leonida.exe (a package's bin\Mandy.exe) is not a release folder.
        let bin = root.path().join("Leonida").join("bin");
        write(&bin.join("Mandy.exe"), b"exe");
        write(&bin.join(GAME_RUNTIME), b"game");
        assert_eq!(status(&places(&bin.join("Mandy.exe"), root.path())).state, State::Skip);
        // A portable config beside the exe.
        let mut portable = places(&downloads.join("Mandy.exe"), root.path());
        portable.portable = true;
        assert_eq!(status(&portable).state, State::Skip);
    }

    #[test]
    fn program_files_windows_onedrive_and_the_v1_folder_are_refused_with_a_clear_message() {
        let root = tempfile::tempdir().unwrap();
        let program_files = root.path().join("C").join("Program Files");
        let windows = root.path().join("C").join("Windows");
        let forbidden = vec![program_files.clone(), windows.clone()];
        let here = places(&root.path().join("Downloads").join(LAUNCHER_EXE), root.path());
        for chosen in [program_files.join("Mandy"), program_files.clone(), windows.join("System32")] {
            let error = resolve_target(&chosen, &here, Mode::Copy, &forbidden).unwrap_err().to_string();
            assert!(error.contains("Program Files") && error.contains("administrator"), "{error}");
        }
        for synced in [
            root.path().join("C").join("Users").join("Player").join("OneDrive").join("Games"),
            root.path().join("C").join("Users").join("Player").join("OneDrive - Contoso"),
        ] {
            let error = resolve_target(&synced, &here, Mode::Copy, &forbidden).unwrap_err().to_string();
            assert!(error.contains("OneDrive"), "{error}");
        }
        let legacy = legacy_dir(here.local_app_data.as_deref().unwrap());
        let error = resolve_target(&legacy, &here, Mode::Copy, &forbidden).unwrap_err().to_string();
        assert!(error.contains("old Mandy launcher"), "{error}");
    }

    #[test]
    fn the_install_is_a_mandy_folder_in_the_chosen_place_and_never_inside_the_running_folder() {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("Downloads").join("mandy-win64");
        unpacked(&downloads);
        let here = places(&downloads.join(LAUNCHER_EXE), root.path());
        // A drive's root, a folder of the player's: a Mandy folder in it.
        let drive = root.path().join("D");
        assert_eq!(resolve_target(&drive, &here, Mode::Copy, &[]).unwrap(), drive.join("Mandy"));
        let games = root.path().join("D").join("Games");
        assert_eq!(resolve_target(&games, &here, Mode::Copy, &[]).unwrap(), games.join("Mandy"));
        // A folder already called Mandy is the install folder.
        assert_eq!(resolve_target(&games.join("mandy"), &here, Mode::Copy, &[]).unwrap(), games.join("mandy"));
        assert!(resolve_target(&downloads, &here, Mode::Copy, &[]).is_err());
        assert!(resolve_target(Path::new("relative"), &here, Mode::Copy, &[]).is_err());
        // The zip unpacked in a folder called Mandy: installed where it is (in place, nothing copied).
        let unpacked_in_mandy = root.path().join("D").join("Mandy");
        unpacked(&unpacked_in_mandy);
        let in_place = places(&unpacked_in_mandy.join(LAUNCHER_EXE), root.path());
        assert_eq!(resolve_target(&unpacked_in_mandy, &in_place, Mode::Copy, &[]).unwrap(), unpacked_in_mandy);
        assert_eq!(resolve_target(&root.path().join("D"), &in_place, Mode::Copy, &[]).unwrap(), unpacked_in_mandy);
    }

    #[test]
    fn the_copy_takes_exactly_the_release_list_and_checks_each_copy() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("Downloads").join("mandy-win64");
        unpacked(&from);
        // Not the release's: never copied.
        write(&from.join("mandy-win64.zip"), b"zip");
        write(&from.join("notes.txt"), b"mine");
        write(&from.join("data").join("7952987A").join("save.bin"), b"mine");
        write(&from.join("cache").join("pipelines").join("p.bin"), b"mine");
        write(&from.join("shader-replace").join("..").join("other").join("x.bin"), b"mine");
        let to = root.path().join("Install");
        let copied = copy_release(&from, &to, &no_progress()).unwrap();
        let mut expected: Vec<PathBuf> = [
            "LICENSE",
            "leonida.exe",
            "mandy-launcher.exe",
            "msvcp140.dll",
            "pipeline-recipes.bin",
            "scripts/play.ps1",
            "shader-replace/0011.compute.dxil",
            "shader-replace/0011.compute.views",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        expected.sort();
        assert_eq!(copied, expected);
        assert_eq!(release_files_in(&to).unwrap(), expected);
        for rel in &copied {
            assert_eq!(file_digest(&from.join(rel)).unwrap(), file_digest(&to.join(rel)).unwrap());
        }
        // The saves and the cache are never copied (they stay where config.rs puts them), nor made.
        for stranger in ["mandy-win64.zip", "notes.txt", "data", "cache", "other"] {
            assert!(!to.join(stranger).exists(), "{stranger}");
        }
    }

    #[test]
    fn a_copy_without_leonida_exe_is_refused_and_leaves_nothing() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("half");
        write(&from.join(LAUNCHER_EXE), b"exe");
        let to = root.path().join("Install");
        let error = copy_release(&from, &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("leonida.exe"), "{error}");
        assert!(!to.exists());
    }

    #[test]
    fn the_clean_up_removes_only_the_list_and_never_an_unknown_file() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("Downloads").join("mandy-win64");
        unpacked(&old);
        let to = root.path().join("Install");
        copy_release(&old, &to, &no_progress()).unwrap();
        write(&old.join("mandy-win64.zip"), b"zip");
        write(&old.join("shader-replace").join("mine.txt"), b"mine");
        // A release name whose installed copy differs: it stays.
        fs::write(old.join("LICENSE"), b"edited").unwrap();
        // The edited LICENSE and shader-replace/mine.txt (a name the release's folder allows, with no installed copy)
        // stay and are counted; the zip is not a release name at all.
        let error = remove_old_folder(&old, &to, Duration::ZERO).unwrap_err().to_string();
        assert!(error.contains("2 file"), "{error}");
        let left: Vec<PathBuf> = {
            let mut all = Vec::new();
            collect_files(&old, &old, &mut all);
            all.sort();
            all
        };
        assert_eq!(
            left,
            [PathBuf::from("LICENSE"), PathBuf::from("mandy-win64.zip"), PathBuf::from("shader-replace/mine.txt")]
        );
        assert!(!old.join("scripts").exists(), "an emptied release folder goes");
        // The installed copy is whole.
        assert_eq!(release_files_in(&to).unwrap().len(), 10);
    }

    #[test]
    fn the_clean_up_removes_an_emptied_folder_and_waits_for_a_held_file() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("Downloads").join("mandy-win64");
        unpacked(&old);
        let to = root.path().join("Install");
        copy_release(&old, &to, &no_progress()).unwrap();
        remove_old_folder(&old, &to, Duration::from_secs(5)).unwrap();
        assert!(!old.exists());
        assert!(root.path().join("Downloads").is_dir(), "the folder above stays");
        // The installed folder itself is never cleaned as an old copy.
        assert!(remove_old_folder(&to, &to, Duration::ZERO).is_err());
        assert_eq!(release_files_in(&to).unwrap().len(), 10);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_clean_up_removes_linuxs_launcher_too() {
        let root = tempfile::tempdir().unwrap();
        let (old, to) = (root.path().join("Downloads").join("mandy-linux64"), root.path().join("Mandy"));
        for (installed, gone) in [(b"launcher", true), (b"another!", false)] {
            unpacked(&old);
            write(&old.join(NATIVE_LAUNCHER), b"launcher");
            write(&old.join(updater::RUNTIME_VERSION_FILE), b"2.2.2");
            copy_release(&old, &to, &no_progress()).unwrap();
            write(&to.join(NATIVE_LAUNCHER), installed);
            updater::note_runtime_version(&to, "2.2.2").unwrap();
            assert_eq!(remove_old_folder(&old, &to, Duration::ZERO).is_ok(), gone);
            assert_eq!(!old.exists(), gone);
            assert!(to.join(NATIVE_LAUNCHER).is_file());
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_held_file_is_tried_again_until_it_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("held.exe");
        write(&file, b"exe");
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        remove_with_retries(&file, Instant::now() + Duration::from_secs(5)).unwrap();
        release.join().unwrap();
        assert!(!file.exists());
    }

    fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_files(root, &path, out);
            } else {
                out.push(PathBuf::from(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")));
            }
        }
    }

    #[test]
    fn only_the_standalone_exe_that_installed_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("Downloads");
        let exe = downloads.join("Mandy.exe");
        write(&exe, b"the standalone launcher");
        write(&downloads.join("other.exe"), b"another program");
        write(&downloads.join("mandy-win64.zip"), b"zip");
        let installed = root.path().join("Install");
        let (_, sha) = file_digest(&exe).unwrap();
        // Changed since: it stays.
        let wrong = "0".repeat(64);
        assert!(remove_standalone(&exe, &wrong, &installed, Duration::ZERO).is_err());
        assert!(exe.exists());
        remove_standalone(&exe, &sha, &installed, Duration::ZERO).unwrap();
        assert!(!exe.exists());
        assert!(downloads.join("other.exe").exists() && downloads.join("mandy-win64.zip").exists());
        // Never a folder, nor a file that is not an exe.
        assert!(remove_standalone(&downloads, &sha, &installed, Duration::ZERO).is_err());
        assert!(remove_standalone(&downloads.join("mandy-win64.zip"), &sha, &installed, Duration::ZERO).is_err());
        assert!(downloads.is_dir());
    }

    #[test]
    fn the_leftover_goes_to_the_installed_launcher_in_its_arguments() {
        let folder = Leftover::Folder(PathBuf::from(r"C:\Users\Player\Downloads\mandy-win64"));
        let standalone =
            Leftover::Standalone { exe: PathBuf::from(r"C:\Users\Player\Downloads\Mandy.exe"), sha256: "ab".repeat(32) };
        for leftover in [folder, standalone] {
            let args = std::iter::once(OsString::from("mandy-launcher.exe")).chain(leftover.args());
            assert_eq!(Leftover::from_args(args), Some(leftover));
        }
        assert_eq!(Leftover::from_args([OsString::from("mandy-launcher.exe")]), None);
    }

    fn release_zip() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [
                (LAUNCHER_EXE, b"launcher".as_slice()),
                (GAME_RUNTIME, b"game runtime".as_slice()),
                ("pipeline-recipes.bin", b"recipes".as_slice()),
                ("shader-replace/0011.compute.dxil", b"dxil".as_slice()),
                ("data/settings.ini", b"never".as_slice()),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    /// The forge and GitHub, both with the release v`version` as their latest.
    fn published(version: &str, zip: &[u8]) -> Table {
        Table::new().publishes(Host::Forge, version, zip).publishes(Host::GitHub, version, zip)
    }

    #[test]
    fn the_standalone_reads_the_release_of_its_own_tag() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Install");
        let hosts = published("2.0.0", &release_zip());
        let written = download_release(&hosts, "2.0.0", &to, &no_progress()).unwrap();
        assert_eq!(written.len(), 4);
        assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher");
        assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"game runtime");
        assert_eq!(fs::read(to.join("shader-replace").join("0011.compute.dxil")).unwrap(), b"dxil");
        assert!(!to.join("data").exists(), "only the names the updater takes");
        assert_eq!(
            *hosts.asked.borrow(),
            [
                api(Host::Forge),
                api(Host::GitHub),
                Host::Forge.file("2.0.0", updater::CHECKSUMS_NAME),
                Host::GitHub.file("2.0.0", updater::CHECKSUMS_NAME),
                Host::Forge.file("2.0.0", updater::ASSET_NAME),
            ]
        );
    }

    /// A release whose launcher and runtime say `version`.
    fn zip_of(version: &str) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [(LAUNCHER_EXE, format!("launcher {version}")), (GAME_RUNTIME, format!("runtime {version}"))] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(bytes.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    fn resolve(hosts: &Table, version: &str) -> Result<Release> {
        resolve_release(hosts, version, &Known::default(), &|_| {})
    }

    /// With neither host, the address book gives its own release or a newer one, never an older one.
    #[test]
    fn the_address_book_gives_a_release_when_no_host_answers() {
        let sha256 = "ab".repeat(32);
        let hosts = Table::new().without(Host::Forge, "down").without(Host::GitHub, "down");
        let with = |version: &str, wanted: &str| {
            let book = crate::address_book::tests::known(version, &sha256, &["https://new.example/mandy-win64.zip"], true);
            resolve_release(&hosts, wanted, &book, &|_| {})
        };
        for wanted in ["2.3.0", "2.2.0"] {
            let release = with("2.3.0", wanted).unwrap();
            assert_eq!((release.offer.version.as_str(), &release.offer.sha256), ("2.3.0", &sha256), "{wanted}");
        }
        // An older one is never installed: the places agree that this version is not out.
        assert!(format!("{:#}", with("2.2.0", "2.3.0").err().unwrap()).starts_with("[not-available] "));
        let nobody = resolve_release(&hosts, "2.3.0", &Known::default(), &|_| {});
        assert!(format!("{:#}", nobody.err().unwrap()).starts_with("[unreachable] "));
    }

    /// Its own release there: it is the one installed, whatever the latest is.
    #[test]
    fn its_own_release_is_installed_when_it_is_there() {
        let root = tempfile::tempdir().unwrap();
        let hosts = published("2.0.5", &release_zip()).publishes(Host::Forge, "2.0.6", &zip_of("2.0.6"));
        let hosts = hosts.publishes(Host::GitHub, "2.0.6", &zip_of("2.0.6"));
        let release = resolve(&hosts, "2.0.5").unwrap();
        assert_eq!((release.offer.version.as_str(), release.fallback()), ("2.0.5", None));
        install_release(&hosts, &release, &root.path().join("Mandy"), &no_progress()).unwrap();
        assert_eq!(fs::read(root.path().join("Mandy").join(LAUNCHER_EXE)).unwrap(), b"launcher");
    }

    /// Its own release gone, from both hosts or from one: the latest is installed, with its own launcher, and the box is
    /// told.
    #[test]
    fn a_release_gone_installs_the_latest() {
        for still_on in [None, Some(Host::Forge), Some(Host::GitHub)] {
            let root = tempfile::tempdir().unwrap();
            let to = root.path().join("Mandy");
            let mut hosts = published("2.0.6", &zip_of("2.0.6"));
            if let Some(host) = still_on {
                hosts = hosts.has(host, "2.0.5", &release_zip());
            }
            let release = resolve(&hosts, "2.0.5").unwrap();
            assert_eq!(release.fallback(), Some(Fallback { wanted: "2.0.5".to_owned(), latest: "2.0.6".to_owned() }));
            install_release(&hosts, &release, &to, &no_progress()).unwrap();
            // The installed launcher is the latest's (version 2.0.6): the updater then has nothing newer to offer.
            assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher 2.0.6");
            assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"runtime 2.0.6");
            assert!(!updater::is_newer(&release.offer.version, "2.0.6"));
        }
    }

    /// The latest installed instead goes through the same checks: a wrong SHA-256 keeps nothing, the addresses an answer
    /// gives are not asked, and a latest release without its files is a clear error.
    #[test]
    fn the_latest_installed_instead_is_checked_the_same() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let mut wrong = published("2.0.6", b"another zip");
        for host in [Host::Forge, Host::GitHub] {
            wrong = wrong.with(&host.file("2.0.6", updater::ASSET_NAME), &zip_of("2.0.6"));
        }
        let error = format!("{:#}", download_release(&wrong, "2.0.5", &to, &no_progress()).unwrap_err());
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        assert!(!to.exists());

        let elsewhere = serde_json::json!({
            "tag_name": "v2.0.6",
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": "https://evil.example.com/mandy-win64.zip"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://evil.example.com/SHA256SUMS.txt"},
            ],
        })
        .to_string();
        let mut foreign = published("2.0.6", &zip_of("2.0.6"));
        for host in [Host::Forge, Host::GitHub] {
            foreign = foreign.with(&api(host), elsewhere.as_bytes());
        }
        download_release(&foreign, "2.0.5", &to, &no_progress()).unwrap();
        assert!(!foreign.asked.borrow().iter().any(|url| url.contains("evil")), "{:?}", foreign.asked.borrow());

        let bare = br#"{"tag_name": "v2.0.6", "assets": []}"#;
        let bare = Table::new().with(&api(Host::Forge), bare).with(&api(Host::GitHub), bare);
        let error = format!("{:#}", resolve(&bare, "2.0.5").err().unwrap());
        assert!(error.starts_with("[not-available] ") && error.contains("v2.0.5"), "{error}");
    }

    /// Its own release gone and the latest older than the launcher: refused (no downgrade), nothing downloaded.
    #[test]
    fn an_older_latest_is_never_installed() {
        let hosts = published("2.0.4", &zip_of("2.0.4"));
        let error = format!("{:#}", resolve(&hosts, "2.0.5").err().unwrap());
        assert!(error.starts_with("[not-available] ") && error.contains("no release v2.0.5 of Mandy, nor a newer one"), "{error}");
        assert!(!hosts.asked.borrow().iter().any(|url| url.contains("v2.0.4")), "{:?}", hosts.asked.borrow());
        // A newer one stands in.
        assert_eq!(resolve(&published("2.1.0", &zip_of("2.1.0")), "2.0.5").unwrap().offer.version, "2.1.0");
    }

    /// One host is enough when the other cannot be reached, refuses requests or lost the repository, whichever it is.
    /// With neither, nothing is installed, and the front end has a sentence for it.
    #[test]
    fn one_host_is_enough_when_the_other_is_out() {
        for how in ["down", "503", "403", "gone"] {
            for out in [Host::Forge, Host::GitHub] {
                let root = tempfile::tempdir().unwrap();
                let to = root.path().join("Mandy");
                let hosts = published("2.0.5", &release_zip()).without(out, how);
                download_release(&hosts, "2.0.5", &to, &no_progress()).unwrap();
                assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher", "{how}");
            }
            let root = tempfile::tempdir().unwrap();
            let to = root.path().join("Mandy");
            let hosts = published("2.0.5", &release_zip()).without(Host::Forge, "down").without(Host::GitHub, how);
            let error = format!("{:#}", download_release(&hosts, "2.0.5", &to, &no_progress()).unwrap_err());
            let code = if how == "403" { "[rate-limited] " } else { "[unreachable] " };
            assert!(error.starts_with(code) && error.contains("ry again later"), "{how}: {error}");
            assert!(!to.exists());
        }
    }

    /// The release is on one host alone while the other answers (its own, just published, or a newer one): not
    /// installed, and the log says which host lacks it.
    #[test]
    fn a_release_one_host_alone_has_is_not_installed() {
        for (host, other) in [(Host::Forge, Host::GitHub), (Host::GitHub, Host::Forge)] {
            for alone in ["2.0.5", "2.0.6"] {
                let root = tempfile::tempdir().unwrap();
                let to = root.path().join("Mandy");
                let hosts = Table::new().publishes(host, alone, &release_zip()).publishes(other, "2.0.4", &zip_of("2.0.4"));
                let lines = std::cell::RefCell::new(Vec::new());
                let error = resolve_release(&hosts, "2.0.5", &Known::default(), &|line| lines.borrow_mut().push(line.to_owned())).err().unwrap();
                assert!(format!("{error:#}").starts_with("[not-available] "), "{error:#}");
                let lacks = format!("{} does not have it", other.name());
                assert!(lines.borrow().iter().any(|l| l.starts_with(&format!("v{alone}: ")) && l.contains(&lacks)), "{lines:?}");
                assert!(!to.exists());
            }
        }
    }

    /// Each host has another file as its own release: refused, nothing downloaded, and no other release instead.
    #[test]
    fn a_release_that_differs_between_the_hosts_is_not_installed() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        for changed in [Host::Forge, Host::GitHub] {
            let hosts = published("2.0.6", &zip_of("2.0.6")).has(Host::Forge, "2.0.5", &release_zip());
            let hosts = hosts.has(Host::GitHub, "2.0.5", &release_zip()).has(changed, "2.0.5", b"another program");
            let error = format!("{:#}", download_release(&hosts, "2.0.5", &to, &no_progress()).unwrap_err());
            assert!(error.starts_with("[files-differ] "), "{error}");
            assert!(!hosts.asked.borrow().iter().any(|url| url.ends_with(updater::ASSET_NAME)));
            assert!(!to.exists());
        }
    }

    /// The forge does not give the zip: GitHub's is installed when it is the one the checksums name, and refused, with
    /// nothing kept, when it is another one.
    #[test]
    fn the_other_hosts_zip_is_checked_the_same() {
        for (zip, taken) in [(release_zip(), true), (zip_of("2.0.5"), false)] {
            let root = tempfile::tempdir().unwrap();
            let to = root.path().join("Mandy");
            let mut hosts = published("2.0.5", &release_zip()).with(&Host::GitHub.file("2.0.5", updater::ASSET_NAME), &zip);
            hosts.down.push(Host::Forge.file("2.0.5", updater::ASSET_NAME));
            let result = download_release(&hosts, "2.0.5", &to, &no_progress());
            if taken {
                result.unwrap();
                assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher");
            } else {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("SHA-256 mismatch for mandy-win64.zip from GitHub"), "{error}");
                assert!(!to.exists());
            }
        }
    }

    #[test]
    fn a_wrong_sha256_keeps_nothing() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Install");
        let mut hosts = published("2.0.0", b"another zip");
        for host in [Host::Forge, Host::GitHub] {
            hosts = hosts.with(&host.file("2.0.0", updater::ASSET_NAME), &release_zip());
        }
        let error = download_release(&hosts, "2.0.0", &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        assert!(!to.exists());
    }

    /// The connection drops in the middle of the zip, on both hosts.
    #[test]
    fn a_download_cut_in_the_middle_keeps_nothing() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let mut hosts = published("2.0.0", &release_zip());
        hosts.cut.extend([Host::Forge, Host::GitHub].map(|host| host.file("2.0.0", updater::ASSET_NAME)));
        let error = format!("{:#}", download_release(&hosts, "2.0.0", &to, &no_progress()).unwrap_err());
        assert!(error.contains("Reading update archive") && error.contains("connection reset"), "{error}");
        assert!(!to.exists());
    }

    /// An install over an earlier one (or into a folder holding the player's things): only the release files are
    /// written; the saves, the cache, the launcher's and the game's settings (neural_rendering included) stay as they
    /// were, byte for byte.
    #[test]
    fn an_install_over_an_existing_one_keeps_the_players_files() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("D").join("Mandy");
        let theirs: [(&str, &[u8]); 5] = [
            ("data/7952987A/SaveGame0.sav", b"save"),
            ("data/settings.ini", b"neural_rendering=on\nupscaler_mode=quality\n"),
            ("cache/pipelines/blob.bin", b"pipelines"),
            ("launcher-config.json", b"{\"language\": \"fr\"}"),
            ("mandy-launcher.exe", b"older launcher"),
        ];
        for (rel, bytes) in theirs {
            write(&to.join(rel), bytes);
        }
        // From an unpacked zip.
        let from = root.path().join("Downloads").join("mandy-win64");
        unpacked(&from);
        copy_release(&from, &to, &no_progress()).unwrap();
        // And from the standalone exe's download.
        download_release(&published("2.0.0", &release_zip()), "2.0.0", &to, &no_progress()).unwrap();
        for (rel, bytes) in &theirs[..4] {
            assert_eq!(fs::read(to.join(rel)).unwrap(), *bytes, "{rel}");
        }
        assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher", "the release's launcher replaced the old one");
        // Into an empty folder that already exists.
        let empty = root.path().join("E").join("Mandy");
        fs::create_dir_all(&empty).unwrap();
        assert_eq!(copy_release(&from, &empty, &no_progress()).unwrap().len(), 10);
    }

    /// A copy installed this way updates as any other: the updater, with a fake server, puts the next release's files
    /// in the install folder and keeps the player's.
    #[test]
    fn an_installed_copy_takes_the_next_update() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("C").join("Mandy");
        download_release(&published("2.0.0", &release_zip()), "2.0.0", &to, &no_progress()).unwrap();
        write(&to.join("data").join("settings.ini"), b"neural_rendering=on\n");

        let mut next = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut next);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [(LAUNCHER_EXE, b"launcher 2.0.1".as_slice()), (GAME_RUNTIME, b"runtime 2.0.1".as_slice())] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        let hosts = published("2.0.1", &next.into_inner());
        let sides = updater::Sides::ask(&hosts, &Known::default());
        let offer = updater::decide(&hosts, &sides, "2.0.0", &Known::default(), &|_| {}).unwrap().unwrap();
        assert_eq!(offer.version, "2.0.1");
        let zip = updater::download_verified_zip_with(&hosts, &offer, Some(&to), &no_progress()).unwrap();
        let (launcher, _) = updater::apply_archive(zip.reopen().unwrap(), &to).unwrap();
        assert_eq!(launcher.as_deref(), Some(b"launcher 2.0.1".as_slice()), "the launcher is self-replaced after");
        assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"runtime 2.0.1");
        assert_eq!(fs::read(to.join("pipeline-recipes.bin")).unwrap(), b"recipes", "a file the update lacks stays");
        assert_eq!(fs::read(to.join("data").join("settings.ini")).unwrap(), b"neural_rendering=on\n");
    }

    #[test]
    fn no_release_at_all_is_a_clear_error() {
        let root = tempfile::tempdir().unwrap();
        let error = format!("{:#}", download_release(&Table::new(), "2.0.0", &root.path().join("i"), &no_progress()).unwrap_err());
        assert!(error.starts_with("[unreachable] ") && error.contains("no release of Mandy there"), "{error}");
    }

    /// The standalone exe of this version saved in the folder of an older Mandy: the program is offered there, whatever the
    /// folder's name. Beside one of the same version, a newer one or none, it starts as it is.
    #[test]
    fn a_newer_mandy_exe_saved_beside_an_older_mandy_offers_the_program_there() {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("Local");
        for name in ["Mandy", "My game"] {
            let dir = root.path().join("D").join(name);
            write(&dir.join(GAME_RUNTIME), b"older game");
            let at = |beside: Option<&str>| {
                Places { beside: beside.map(str::to_owned), ..places(&dir.join("Mandy.exe"), &local) }
            };
            let old = at(Some("2.1.4"));
            let offered = status(&old);
            assert_eq!((offered.state, offered.mode, offered.in_place), (State::Offer, Some(Mode::Download), true), "{name}");
            assert_eq!(offered.older.as_deref(), Some("2.1.4"));
            assert_eq!(resolve_target(&dir, &old, Mode::Download, &[]).unwrap(), dir);
            assert_eq!(resolve_target(root.path(), &old, Mode::Download, &[]).unwrap(), root.path().join("Mandy"));
            for beside in [Some(updater::CURRENT_VERSION), Some("99.0.0"), Some("?"), None] {
                assert_eq!(status(&at(beside)).state, State::Skip, "{beside:?}");
            }
        }
    }

    /// Windows' own programs have a version, a text file has none.
    #[cfg(windows)]
    #[test]
    fn the_version_of_an_exe_is_read() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let version = file_version(&system.join("cmd.exe")).unwrap();
        assert!(updater::is_newer("6.1.0", &version), "{version}");
        assert_eq!(file_version(&system.join("drivers/etc/hosts")), None);
        assert_eq!(file_version(&system.join("not there.exe")), None);
    }

    #[test]
    fn the_choice_between_copy_and_download_is_leonida_exe_beside() {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("Local");
        let dir = root.path().join("Downloads").join("x");
        write(&dir.join(LAUNCHER_EXE), b"exe");
        assert_eq!(status(&places(&dir.join(LAUNCHER_EXE), &local)).mode, Some(Mode::Download));
        write(&dir.join(GAME_RUNTIME), b"game");
        assert_eq!(status(&places(&dir.join(LAUNCHER_EXE), &local)).mode, Some(Mode::Copy));
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a-file");
        write(&file, b"x");
        let error = ensure_writable(&file.join("Mandy Launcher")).unwrap_err().to_string();
        assert!(error.contains("cannot write"), "{error}");
        ensure_writable(&root.path().join("ok").join("Mandy Launcher")).unwrap();
    }

    /// The version of a zip's launcher is read on Linux too, from the bytes Windows reads.
    #[cfg(not(windows))]
    #[test]
    fn the_version_of_an_exe_is_read_without_windows() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("mandy-launcher.exe");
        let mut bytes = b"MZ some code".to_vec();
        bytes.extend("VS_VERSION_INFO\0".encode_utf16().flat_map(u16::to_le_bytes));
        bytes.extend([0, 0]);
        for word in [0xfeef_04bd_u32, 0x0001_0000, 0x0002_0002, 0x0001_0000] {
            bytes.extend(word.to_le_bytes());
        }
        write(&exe, &bytes);
        assert_eq!(file_version(&exe).as_deref(), Some("2.2.1"));
        write(&exe, &bytes[..bytes.len() - 6]);
        assert_eq!(file_version(&exe), None, "cut short");
        write(&exe, &bytes[2..]);
        assert_eq!(file_version(&exe), None, "no exe");
        assert_eq!(file_version(&root.path().join("not there.exe")), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_places_without_leonida_exe_offers_download_into_home_mandy() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home").join("user");
        let bin = home.join("Downloads").join(NATIVE_LAUNCHER);
        write(&bin, b"elf");
        let places = Places {
            package: None,
            installed: None,
            beside: None,
            exe: bin,
            system_drive: Some(home.clone()),
            drives: vec![Drive { root: home.clone(), free_bytes: 50 * 1024 * 1024 * 1024, total_bytes: 100 * 1024 * 1024 * 1024 }],
            local_app_data: None,
            temp_dirs: vec![root.path().join("tmp")],
            sync_dirs: Vec::new(),
            configured: None,
            portable: false,
        };
        let s = status(&places);
        assert_eq!(s.state, State::Offer);
        assert_eq!(s.mode, Some(Mode::Download));
        assert_eq!(s.default_dir, home.join(FOLDER_NAME));
    }
}
