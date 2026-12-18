//! Mandy installs itself: a launcher started from where the release was unpacked (most often the Downloads folder), or
//! the standalone `Mandy.exe`, puts its program in a folder of its own, `<place the player chooses>\Mandy` (by default
//! `C:\Mandy`, on the system drive), starts from there and quits, so the updates and the shortcuts no longer depend on
//! the Downloads folder. Only the program goes there (the launcher, leonida.exe, the release files): the saves and the
//! shader cache stay where `config.rs` puts them (the launcher's settings folder under AppData), as before.
//!
//! - **Copy**: `leonida.exe` is beside `mandy-launcher.exe` (the zip was unpacked): the release files beside it, the
//!   names [`allowed_release_entry`] takes and nothing else, are copied and checked (size and SHA-256 of each copy).
//! - **Download**: the standalone exe, without `leonida.exe` beside it: the release of this launcher's own version
//!   (tag `v{CURRENT_VERSION}`) is downloaded from Mandy's Forgejo, checked against SHA256SUMS.txt and unpacked with
//!   the updater's checks. When that release is gone (or lacks its files), the latest release is installed instead,
//!   with the same checks, and the box says so. When the Forgejo cannot be reached at all (no connection, a timeout,
//!   an HTTP 5xx), the same is done on Mandy's GitHub repository, with the same checks (`updater::Source`). Whichever
//!   host chose the release, its zip is downloaded from GitHub's release of the same tag first and from the Forgejo's
//!   second (`updater::FILE_SOURCES`), checked against the SHA256SUMS.txt of the host that chose it.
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

use crate::updater::{self, Fallback, Fetch, Progress, Source, UpdateInfo, allowed_release_entry};

/// The install folder's name: `<chosen folder>\Mandy`.
pub const FOLDER_NAME: &str = "Mandy";
/// The old Python launcher's folder (v1.5.0, with its Mandy.exe and uninstaller), under `%LOCALAPPDATA%\Programs`.
const LEGACY_FOLDER_NAME: &str = "Mandy";
/// The launcher's name in the release zip.
pub const LAUNCHER_EXE: &str = "mandy-launcher.exe";
#[cfg(not(windows))]
pub const NATIVE_LAUNCHER: &str = "Mandy";
const GAME_RUNTIME: &str = "leonida.exe";
/// The release's folders: what they hold is copied and cleaned with them (still only names the updater takes).
const RELEASE_FOLDERS: [&str; 3] = ["scripts", "licenses", "shader-replace"];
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
    /// leonida.exe): nothing is offered.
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
    /// The exe already runs from its install folder, but without the program beside it (the standalone Mandy.exe saved
    /// straight into `C:\Mandy`): the download goes into this same folder, pre-chosen.
    pub in_place: bool,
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
        Ok(Self {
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
    };
    if default.as_os_str().is_empty() || current_dir.as_os_str().is_empty() || places.portable {
        return status(State::Skip, None);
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

/// The install folder for a place the player chose: `<chosen>\Mandy` (a drive's root gives `X:\Mandy`), or the
/// chosen folder itself when it is already called `Mandy`; or why not there.
pub fn resolve_target(chosen: &Path, places: &Places, mode: Mode, forbidden: &[PathBuf]) -> Result<PathBuf> {
    ensure!(chosen.is_absolute(), "Choose a full folder path ({} is not one)", chosen.display());
    let named_ours = chosen.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(FOLDER_NAME));
    let target = if named_ours { chosen.to_owned() } else { chosen.join(FOLDER_NAME) };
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

#[cfg(windows)]
fn drive_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::PCWSTR};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: the wide string outlives the call; the two outputs are this frame's.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

#[cfg(target_os = "linux")]
fn drive_space(path: &Path) -> Option<(u64, u64)> {
    crate::linux::statvfs_space(path)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn drive_space(_path: &Path) -> Option<(u64, u64)> {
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

/// The files an install wrote that were not there before: removed again when a later step fails.
#[derive(Default)]
struct Written {
    created: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Written {
    fn before_write(&mut self, root: &Path, dest: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut dir = dest.parent();
        while let Some(d) = dir {
            if d.exists() || !is_within(d, root) {
                break;
            }
            missing.push(d.to_owned());
            dir = d.parent();
        }
        let parent = dest.parent().context("A release file has no folder")?;
        fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
        self.dirs.extend(missing);
        if !dest.exists() {
            self.created.push(dest.to_owned());
        }
        Ok(())
    }

    fn roll_back(&self) {
        for file in self.created.iter().rev() {
            let _ = fs::remove_file(file);
        }
        // Deepest first; a folder that still holds anything stays.
        let mut dirs = self.dirs.clone();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for dir in dirs {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// Copies the release files beside the exe (`from`) into `to`, each copy checked (same size and SHA-256 as the
/// original). `leonida.exe` and `mandy-launcher.exe` must be among them. On a failure the files this made are removed.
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
    let total: u64 = files.iter().filter_map(|f| fs::metadata(from.join(f)).ok()).map(|m| m.len()).sum();
    let mut written = Written::default();
    let mut done = 0u64;
    let result = (|| -> Result<()> {
        for rel in &files {
            let (source, dest) = (from.join(rel), to.join(rel));
            written.before_write(to, &dest)?;
            fs::copy(&source, &dest).with_context(|| format!("Copying {} to {}", rel.display(), to.display()))?;
            let original = file_digest(&source)?;
            let copy = file_digest(&dest)?;
            ensure!(original == copy, "The copy of {} is not the same as the original", rel.display());
            done += original.0;
            progress("installing", format!("Installing Mandy… {}", rel.display()), done, Some(total));
        }
        Ok(())
    })();
    if let Err(error) = result {
        written.roll_back();
        return Err(error);
    }
    Ok(files)
}

/// The release a standalone exe installs, and the version it asked for.
pub struct Release {
    pub info: UpdateInfo,
    pub wanted: String,
}

impl Release {
    /// Its own release was not there: the latest one (another version) is installed instead.
    pub fn fallback(&self) -> Option<Fallback> {
        (self.info.latest_version != self.wanted)
            .then(|| Fallback { wanted: self.wanted.clone(), latest: self.info.latest_version.clone() })
    }
}

/// The release carries the zip and its checksums.
fn has_release_files(info: &UpdateInfo) -> bool {
    info.asset_url.is_some() && info.checksums_url.is_some()
}

/// The release the standalone exe of `version` installs from Mandy's Forgejo: the one of its own tag (`v{version}`),
/// or, when that release is gone (HTTP 404) or lacks mandy-win64.zip or SHA256SUMS.txt, the latest release, as long as
/// it is not older than `version` (the same version or a newer one: never a downgrade). A
/// connection that fails is not a missing release: the latest is not asked for, and a release of another tag at its
/// own tag's address is an error. Only when the Forgejo cannot be reached (a connection that fails or times out, an
/// HTTP 5xx) is the same done on GitHub ([`updater::with_fallback`]). [`install_release`] then applies every check,
/// whichever release and host it is.
pub fn resolve_release(fetch: &dyn Fetch, version: &str) -> Result<Release> {
    updater::with_fallback(|source| resolve_release_on(fetch, source, version)).map_err(|error| {
        if updater::is_unreachable(&error) {
            error.context(format!(
                "Mandy's Forgejo cannot be reached, nor GitHub, or neither has release v{version}. \
                 Check your connection and try again."
            ))
        } else {
            error
        }
    })
}

/// [`resolve_release`] on one host.
fn resolve_release_on(fetch: &dyn Fetch, source: Source, version: &str) -> Result<Release> {
    let name = source.name();
    let unreachable =
        || format!("{name} cannot be reached, or has no release v{version}. Check your connection and try again.");
    match updater::release_info(fetch, source, &source.tag_api(version)) {
        Ok(info) => {
            ensure!(
                info.latest_version == version,
                "{name} answered with release v{} instead of v{version}",
                info.latest_version
            );
            if has_release_files(&info) {
                return Ok(Release { info, wanted: version.to_owned() });
            }
        }
        Err(error) if updater::is_not_found(&error) => {}
        Err(error) => return Err(error).with_context(unreachable),
    }
    let info = updater::release_info(fetch, source, &source.latest_api()).with_context(unreachable)?;
    ensure!(
        has_release_files(&info),
        "{name} has no usable release v{version}, and its latest release v{} lacks {} or {}",
        info.latest_version,
        updater::ASSET_NAME,
        updater::CHECKSUMS_NAME
    );
    // Never an older Mandy than this launcher: the latest may only stand in for a release of the same version or newer.
    ensure!(
        !updater::is_newer(&info.latest_version, version),
        "{name} has no release v{version}, and its latest release, v{}, is older than this launcher (v{version}): \
         Mandy is not installed from an older release. Download Mandy v{version} or newer from its release page.",
        info.latest_version
    );
    Ok(Release { info, wanted: version.to_owned() })
}

/// Downloads `release` through `fetch` (its zip from GitHub first, then from Mandy's Forgejo:
/// [`updater::download_verified_zip_with`]), checks it (SHA256SUMS.txt, the size limits, the allowed hosts, the names
/// the updater takes) and unpacks it into `to`; each file written is read back and checked. Nothing is kept when a check fails. The launcher installed is the release's own mandy-launcher.exe (required), so its version
/// is the release's and the updater does not offer that same release again.
pub fn install_release(fetch: &dyn Fetch, release: &Release, to: &Path, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
    let info = &release.info;
    let zip = updater::download_verified_zip_with(fetch, info, None, progress)?;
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
    let total: u64 = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
    let mut written = Written::default();
    let mut done = 0u64;
    let result = (|| -> Result<()> {
        for (rel, bytes) in &files {
            let dest = to.join(rel);
            written.before_write(to, &dest)?;
            updater::write_atomic_file(&dest, bytes)?;
            let expected = (bytes.len() as u64, format!("{:x}", Sha256::digest(bytes)));
            ensure!(file_digest(&dest)? == expected, "{} was not written whole", rel.display());
            done += expected.0;
            progress("installing", format!("Installing Mandy… {}", rel.display()), done, Some(total));
        }
        Ok(())
    })();
    if let Err(error) = result {
        written.roll_back();
        return Err(error);
    }
    Ok(files.into_iter().map(|(rel, _)| rel).collect())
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
    for rel in release_files_in(old)? {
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
    use std::{collections::HashMap, io::Write};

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
        }
    }

    fn no_progress() -> impl Fn(&str, String, u64, Option<u64>) {
        |_, _, _, _| {}
    }

    /// What the launcher does for the standalone exe of `version`: the release resolved, then installed.
    fn download_release(fetch: &dyn Fetch, version: &str, to: &Path, progress: Progress<'_>) -> Result<Vec<PathBuf>> {
        install_release(fetch, &resolve_release(fetch, version)?, to, progress)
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
        download_release(&forge("2.0.0", "2.0.0", &release_zip()), "2.0.0", &folder, &no_progress()).unwrap();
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

    /// Answers from a table, as Mandy's Forgejo would; no network.
    struct FakeForge {
        answers: HashMap<String, Vec<u8>>,
    }

    impl Fetch for FakeForge {
        fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
            let bytes = self.answers.get(url).ok_or_else(|| updater::NotFound(url.to_owned()))?.clone();
            let len = bytes.len() as u64;
            Ok((Box::new(std::io::Cursor::new(bytes)), Some(len)))
        }
    }

    const ZIP_URL: &str = "https://clearfieldswimming.com/attachments/zip";
    const SUMS_URL: &str = "https://clearfieldswimming.com/attachments/sums";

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

    fn forge(version: &str, tag: &str, sums_for: &[u8]) -> FakeForge {
        let release = serde_json::json!({
            "tag_name": format!("v{tag}"),
            "name": format!("Mandy v{tag}"),
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": ZIP_URL, "size": 0},
                {"name": "SHA256SUMS.txt", "browser_download_url": SUMS_URL, "size": 0},
            ],
        });
        let sums = format!("{:x}  mandy-win64.zip\n", Sha256::digest(sums_for));
        FakeForge {
            answers: HashMap::from([
                (Source::Mirror.tag_api(version), release.to_string().into_bytes()),
                (ZIP_URL.to_owned(), release_zip()),
                (SUMS_URL.to_owned(), sums.into_bytes()),
            ]),
        }
    }

    #[test]
    fn the_standalone_reads_the_release_of_its_own_tag() {
        assert_eq!(
            Source::Mirror.tag_api("2.0.0"),
            "https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/tags/v2.0.0"
        );
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Install");
        let written = download_release(&forge("2.0.0", "2.0.0", &release_zip()), "2.0.0", &to, &no_progress()).unwrap();
        assert_eq!(written.len(), 4);
        assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher");
        assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"game runtime");
        assert_eq!(fs::read(to.join("shader-replace").join("0011.compute.dxil")).unwrap(), b"dxil");
        assert!(!to.join("data").exists(), "only the names the updater takes");
        // Another version's tag is not asked for, and a release of another tag is refused.
        let error = download_release(&forge("2.0.0", "2.0.0", &release_zip()), "2.0.1", &root.path().join("b"), &no_progress());
        assert!(error.is_err());
        let error = download_release(&forge("2.0.0", "1.9.0", &release_zip()), "2.0.0", &root.path().join("c"), &no_progress())
            .unwrap_err()
            .to_string();
        assert!(error.contains("v1.9.0"), "{error}");
        assert!(!root.path().join("c").exists());
    }

    const LATEST_ZIP_URL: &str = "https://clearfieldswimming.com/attachments/latest-zip";
    const LATEST_SUMS_URL: &str = "https://clearfieldswimming.com/attachments/latest-sums";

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

    /// The forge's latest release, v`latest`: its zip and SHA256SUMS.txt (for `sums_for`), at their own addresses.
    fn with_latest(mut forge: FakeForge, latest: &str, sums_for: &[u8]) -> FakeForge {
        let release = serde_json::json!({
            "tag_name": format!("v{latest}"),
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": LATEST_ZIP_URL, "size": 0},
                {"name": "SHA256SUMS.txt", "browser_download_url": LATEST_SUMS_URL, "size": 0},
            ],
        });
        forge.answers.insert(Source::Mirror.latest_api(), release.to_string().into_bytes());
        forge.answers.insert(LATEST_ZIP_URL.to_owned(), zip_of(latest));
        forge.answers.insert(LATEST_SUMS_URL.to_owned(), format!("{:x}  mandy-win64.zip\n", Sha256::digest(sums_for)).into_bytes());
        forge
    }

    /// Its own release there: it is the one installed, the latest is not looked at.
    #[test]
    fn its_own_release_is_installed_when_it_is_there() {
        let root = tempfile::tempdir().unwrap();
        let forge = with_latest(forge("2.0.5", "2.0.5", &release_zip()), "2.0.6", &zip_of("2.0.6"));
        let release = resolve_release(&forge, "2.0.5").unwrap();
        assert_eq!((release.info.latest_version.as_str(), release.fallback()), ("2.0.5", None));
        install_release(&forge, &release, &root.path().join("Mandy"), &no_progress()).unwrap();
        assert_eq!(fs::read(root.path().join("Mandy").join(LAUNCHER_EXE)).unwrap(), b"launcher");
    }

    /// Its own release gone (HTTP 404): the latest is installed, with its own launcher, and the box is told.
    #[test]
    fn a_release_gone_installs_the_latest() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let forge = with_latest(FakeForge { answers: HashMap::new() }, "2.0.6", &zip_of("2.0.6"));
        let release = resolve_release(&forge, "2.0.5").unwrap();
        assert_eq!(release.fallback(), Some(Fallback { wanted: "2.0.5".to_owned(), latest: "2.0.6".to_owned() }));
        install_release(&forge, &release, &to, &no_progress()).unwrap();
        // The installed launcher is the latest's (version 2.0.6): the updater then has nothing newer to offer.
        assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher 2.0.6");
        assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"runtime 2.0.6");
        assert!(!updater::is_newer(&release.info.latest_version, "2.0.6"));
    }

    /// Its own release there but without mandy-win64.zip or SHA256SUMS.txt: the latest is installed.
    #[test]
    fn a_release_without_its_files_installs_the_latest() {
        for missing in ["mandy-win64.zip", "SHA256SUMS.txt"] {
            let root = tempfile::tempdir().unwrap();
            let to = root.path().join("Mandy");
            let mut forge = with_latest(forge("2.0.5", "2.0.5", &release_zip()), "2.0.6", &zip_of("2.0.6"));
            let assets: Vec<_> = [("mandy-win64.zip", ZIP_URL), ("SHA256SUMS.txt", SUMS_URL)]
                .into_iter()
                .filter(|(name, _)| *name != missing)
                .map(|(name, url)| serde_json::json!({"name": name, "browser_download_url": url, "size": 0}))
                .collect();
            let own = serde_json::json!({"tag_name": "v2.0.5", "assets": assets});
            forge.answers.insert(Source::Mirror.tag_api("2.0.5"), own.to_string().into_bytes());
            let release = resolve_release(&forge, "2.0.5").unwrap();
            assert_eq!(release.fallback().map(|f| f.latest), Some("2.0.6".to_owned()), "{missing}");
            install_release(&forge, &release, &to, &no_progress()).unwrap();
            assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher 2.0.6", "{missing}");
        }
    }

    /// The latest installed instead goes through the same checks: a wrong SHA-256 keeps nothing, a zip from an
    /// unknown host is refused, and a latest release without its files is a clear error.
    #[test]
    fn the_latest_installed_instead_is_checked_the_same() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let wrong = with_latest(FakeForge { answers: HashMap::new() }, "2.0.6", b"another zip");
        let release = resolve_release(&wrong, "2.0.5").unwrap();
        let error = install_release(&wrong, &release, &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        assert!(!to.exists());

        let mut foreign = with_latest(FakeForge { answers: HashMap::new() }, "2.0.6", &zip_of("2.0.6"));
        let elsewhere = serde_json::json!({
            "tag_name": "v2.0.6",
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": "https://evil.example.com/mandy-win64.zip"},
                {"name": "SHA256SUMS.txt", "browser_download_url": LATEST_SUMS_URL},
            ],
        });
        foreign.answers.insert(Source::Mirror.latest_api(), elsewhere.to_string().into_bytes());
        let release = resolve_release(&foreign, "2.0.5").unwrap();
        let error = install_release(&foreign, &release, &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("unknown host"), "{error}");
        assert!(!to.exists());

        let mut bare = FakeForge { answers: HashMap::new() };
        bare.answers.insert(Source::Mirror.latest_api(), br#"{"tag_name": "v2.0.6", "assets": []}"#.to_vec());
        let error = resolve_release(&bare, "2.0.5").err().unwrap().to_string();
        assert!(error.contains("v2.0.5") && error.contains("v2.0.6") && error.contains("mandy-win64.zip"), "{error}");
    }

    /// Its own release gone and the latest older than the launcher: refused (no downgrade), on the Forgejo and on GitHub
    /// alike, and nothing is written.
    #[test]
    fn an_older_latest_is_never_installed() {
        // The Forgejo: no v2.0.5, its latest is v2.0.4.
        let forgejo = with_latest(FakeForge { answers: HashMap::new() }, "2.0.4", &zip_of("2.0.4"));
        let fetch = Watched::new(forgejo, Outage::None);
        let error = format!("{:#}", resolve_release(&fetch, "2.0.5").err().unwrap());
        assert!(error.contains("Mandy's Forgejo") && error.contains("v2.0.4, is older than this launcher (v2.0.5)"), "{error}");
        assert!(!fetch.asked_github());
        // GitHub (the Forgejo cannot be reached): no v2.0.5, its latest is v2.0.4.
        let mut github = FakeForge { answers: HashMap::new() };
        let latest = serde_json::json!({
            "tag_name": "v2.0.4",
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": github_zip_url("2.0.4")},
                {"name": "SHA256SUMS.txt", "browser_download_url": github_sums_url("2.0.4")},
            ],
        });
        github.answers.insert(Source::GitHub.latest_api(), latest.to_string().into_bytes());
        let fetch = Watched::new(github, Outage::Timeout);
        let error = format!("{:#}", resolve_release(&fetch, "2.0.5").err().unwrap());
        assert!(error.contains("GitHub (fallback)") && error.contains("v2.0.4, is older than this launcher (v2.0.5)"), "{error}");
        assert!(!fetch.asked(&github_zip_url("2.0.4")), "nothing downloaded");
        // The same version or a newer one stands in.
        for latest in ["2.0.5", "2.1.0"] {
            let forgejo = with_latest(FakeForge { answers: HashMap::new() }, latest, &zip_of(latest));
            assert_eq!(resolve_release(&forgejo, "2.0.5").unwrap().info.latest_version, latest);
        }
    }

    /// A connection that fails is not a missing release: the Forgejo's latest is never asked for. GitHub is (it has
    /// nothing here), and the error says neither could give the release.
    #[test]
    fn a_failed_connection_does_not_fall_back_to_the_latest() {
        let down = Watched::new(with_latest(FakeForge { answers: HashMap::new() }, "2.0.6", &zip_of("2.0.6")), Outage::Timeout);
        let error = format!("{:#}", resolve_release(&down, "2.0.5").err().unwrap());
        assert!(error.contains("cannot be reached") && error.contains("timed out") && error.contains("v2.0.5"), "{error}");
        assert!(!down.asked(&Source::Mirror.latest_api()), "{:?}", down.asked.borrow());
        assert!(down.asked(&Source::GitHub.tag_api("2.0.5")), "{:?}", down.asked.borrow());
    }

    /// How Mandy's Forgejo fails in [`Watched`].
    #[derive(Clone, Copy, PartialEq)]
    enum Outage {
        /// It answers.
        None,
        /// Its connection times out.
        Timeout,
        /// It answers HTTP 503.
        Http503,
    }

    /// `forge`'s answers, Mandy's Forgejo failing as `outage` says; every address asked is noted. No network.
    struct Watched {
        forge: FakeForge,
        outage: Outage,
        asked: std::cell::RefCell<Vec<String>>,
    }

    impl Watched {
        fn new(forge: FakeForge, outage: Outage) -> Self {
            Self { forge, outage, asked: Default::default() }
        }

        fn asked(&self, url: &str) -> bool {
            self.asked.borrow().iter().any(|asked| asked == url)
        }

        fn asked_github(&self) -> bool {
            self.asked.borrow().iter().any(|asked| asked.contains("github"))
        }
    }

    impl Fetch for Watched {
        fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
            self.asked.borrow_mut().push(url.to_owned());
            ensure!(updater::allowed_update_url(url), "Refusing to connect to an unknown host: {url}");
            let forgejo = url.starts_with("https://clearfieldswimming.com/");
            let host = || updater::Unreachable("clearfieldswimming.com".to_owned());
            match self.outage {
                Outage::Timeout if forgejo => Err(anyhow::anyhow!("operation timed out").context(host()).context(format!("Connecting to {url}"))),
                Outage::Http503 if forgejo => Err(anyhow::anyhow!("{url} returned HTTP 503 Service Unavailable").context(host())),
                _ => self.forge.open(url),
            }
        }
    }

    fn github_zip_url(tag: &str) -> String {
        format!("https://github.com/MandyFR/mandy/releases/download/v{tag}/mandy-win64.zip")
    }

    fn github_sums_url(tag: &str) -> String {
        format!("https://github.com/MandyFR/mandy/releases/download/v{tag}/SHA256SUMS.txt")
    }

    /// Mandy's GitHub repository with release v`tag` at its tag's address (GitHub's JSON: `null` notes), the zip
    /// `zip` and a SHA256SUMS.txt for `sums_for`.
    fn with_github(mut forge: FakeForge, tag: &str, zip: Vec<u8>, sums_for: &[u8]) -> FakeForge {
        let release = serde_json::json!({
            "tag_name": format!("v{tag}"),
            "name": null,
            "body": null,
            "html_url": format!("https://github.com/MandyFR/mandy/releases/tag/v{tag}"),
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": github_zip_url(tag), "size": zip.len()},
                {"name": "SHA256SUMS.txt", "browser_download_url": github_sums_url(tag), "size": 82},
            ],
        });
        forge.answers.insert(Source::GitHub.tag_api(tag), release.to_string().into_bytes());
        forge.answers.insert(github_zip_url(tag), zip);
        forge.answers.insert(github_sums_url(tag), format!("{:x}  mandy-win64.zip\n", Sha256::digest(sums_for)).into_bytes());
        forge
    }

    /// The Forgejo answers: the release is the Forgejo's (GitHub's metadata are not read), and its zip comes from GitHub's
    /// release of the same tag, checked against the Forgejo's SHA256SUMS.txt; the Forgejo's zip is not downloaded.
    #[test]
    fn the_forgejo_chooses_the_release_and_github_serves_its_zip() {
        let root = tempfile::tempdir().unwrap();
        let both = with_github(forge("2.0.5", "2.0.5", &release_zip()), "2.0.5", release_zip(), &release_zip());
        let fetch = Watched::new(both, Outage::None);
        let release = resolve_release(&fetch, "2.0.5").unwrap();
        assert_eq!((release.info.source.as_str(), release.info.from_fallback), ("Mandy's Forgejo", false));
        assert!(!fetch.asked_github(), "{:?}", fetch.asked.borrow());
        let lines = std::cell::RefCell::new(Vec::new());
        install_release(&fetch, &release, &root.path().join("Mandy"), &|stage, message, _, _| {
            if stage == updater::SOURCE_STAGE {
                lines.borrow_mut().push(message)
            }
        })
        .unwrap();
        assert_eq!(fs::read(root.path().join("Mandy").join(LAUNCHER_EXE)).unwrap(), b"launcher");
        assert!(fetch.asked(&github_zip_url("2.0.5")) && fetch.asked(SUMS_URL), "{:?}", fetch.asked.borrow());
        assert!(!fetch.asked(ZIP_URL) && !fetch.asked(&github_sums_url("2.0.5")), "{:?}", fetch.asked.borrow());
        assert!(!fetch.asked(&Source::GitHub.tag_api("2.0.5")), "GitHub's API is not asked: {:?}", fetch.asked.borrow());
        assert!(lines.borrow().iter().any(|l| l.starts_with("mandy-win64.zip of v2.0.5 from GitHub,")), "{:?}", lines.borrow());
    }

    /// GitHub's zip of the same tag is not the one the Forgejo's SHA256SUMS.txt names: the Forgejo's is installed.
    #[test]
    fn a_github_zip_not_matching_the_forgejos_sums_installs_the_forgejos() {
        let root = tempfile::tempdir().unwrap();
        let both = with_github(forge("2.0.5", "2.0.5", &release_zip()), "2.0.5", zip_of("2.0.5"), &zip_of("2.0.5"));
        let fetch = Watched::new(both, Outage::None);
        let release = resolve_release(&fetch, "2.0.5").unwrap();
        install_release(&fetch, &release, &root.path().join("Mandy"), &no_progress()).unwrap();
        assert_eq!(fs::read(root.path().join("Mandy").join(LAUNCHER_EXE)).unwrap(), b"launcher");
        assert!(fetch.asked(&github_zip_url("2.0.5")) && fetch.asked(ZIP_URL));
    }

    /// The Forgejo cannot be reached (a timeout, an HTTP 5xx): the release comes from GitHub, checked against its
    /// SHA256SUMS.txt, and the progress names GitHub.
    #[test]
    fn the_forgejo_unreachable_installs_from_github_checked() {
        for outage in [Outage::Timeout, Outage::Http503] {
            let root = tempfile::tempdir().unwrap();
            let to = root.path().join("Mandy");
            let github = with_github(FakeForge { answers: HashMap::new() }, "2.0.5", zip_of("2.0.5"), &zip_of("2.0.5"));
            let fetch = Watched::new(github, outage);
            let release = resolve_release(&fetch, "2.0.5").unwrap();
            assert_eq!((release.info.source.as_str(), release.info.from_fallback), ("GitHub (fallback)", true));
            assert_eq!(release.fallback(), None, "its own version, from GitHub");
            let messages = std::cell::RefCell::new(Vec::new());
            install_release(&fetch, &release, &to, &|_, message, _, _| messages.borrow_mut().push(message)).unwrap();
            assert_eq!(fs::read(to.join(LAUNCHER_EXE)).unwrap(), b"launcher 2.0.5");
            assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"runtime 2.0.5");
            assert!(fetch.asked(&github_sums_url("2.0.5")) && fetch.asked(&github_zip_url("2.0.5")));
            assert!(messages.borrow().iter().any(|m| m.contains("from GitHub (fallback)")), "{:?}", messages.borrow());
        }
    }

    /// The Forgejo answers HTTP 404 for the tag: its own latest release is installed, GitHub is not asked.
    #[test]
    fn a_forgejo_404_takes_the_forgejos_latest_not_github() {
        let root = tempfile::tempdir().unwrap();
        let forgejo = with_latest(FakeForge { answers: HashMap::new() }, "2.0.6", &zip_of("2.0.6"));
        let fetch = Watched::new(with_github(forgejo, "2.0.5", zip_of("2.0.5"), &zip_of("2.0.5")), Outage::None);
        let release = resolve_release(&fetch, "2.0.5").unwrap();
        assert_eq!(release.info.source, "Mandy's Forgejo");
        assert_eq!(release.fallback().map(|f| f.latest), Some("2.0.6".to_owned()));
        assert!(!fetch.asked_github(), "{:?}", fetch.asked.borrow());
        install_release(&fetch, &release, &root.path().join("Mandy"), &no_progress()).unwrap();
        assert_eq!(fs::read(root.path().join("Mandy").join(LAUNCHER_EXE)).unwrap(), b"launcher 2.0.6");
        // For the zip, GitHub's release v2.0.6 is tried at its download address (it has none, HTTP 404); its v2.0.5 is
        // never downloaded, and its API never asked.
        assert!(fetch.asked(&github_zip_url("2.0.6")) && !fetch.asked(&github_zip_url("2.0.5")));
        assert!(!fetch.asked(&Source::GitHub.tag_api("2.0.6")));
    }

    /// GitHub serves a zip whose SHA-256 is not SHA256SUMS.txt's: refused, nothing kept.
    #[test]
    fn a_github_zip_with_a_wrong_sum_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let github = with_github(FakeForge { answers: HashMap::new() }, "2.0.5", zip_of("2.0.5"), b"another zip");
        let fetch = Watched::new(github, Outage::Timeout);
        let release = resolve_release(&fetch, "2.0.5").unwrap();
        assert!(release.info.from_fallback);
        let error = install_release(&fetch, &release, &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        assert!(!to.exists());
    }

    /// A GitHub release pointing its files at another host is refused, as on the Forgejo.
    #[test]
    fn a_github_release_on_another_host_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let mut github = with_github(FakeForge { answers: HashMap::new() }, "2.0.5", zip_of("2.0.5"), &zip_of("2.0.5"));
        let elsewhere = serde_json::json!({
            "tag_name": "v2.0.5",
            "assets": [
                {"name": "mandy-win64.zip", "browser_download_url": "https://github.com.evil.example/mandy-win64.zip"},
                {"name": "SHA256SUMS.txt", "browser_download_url": github_sums_url("2.0.5")},
            ],
        });
        github.answers.insert(Source::GitHub.tag_api("2.0.5"), elsewhere.to_string().into_bytes());
        let fetch = Watched::new(github, Outage::Http503);
        let release = resolve_release(&fetch, "2.0.5").unwrap();
        let error = install_release(&fetch, &release, &to, &no_progress()).unwrap_err().to_string();
        assert!(error.contains("unknown host"), "{error}");
        assert!(!to.exists());
    }

    #[test]
    fn a_wrong_sha256_keeps_nothing() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Install");
        let error = download_release(&forge("2.0.0", "2.0.0", b"another zip"), "2.0.0", &to, &no_progress())
            .unwrap_err()
            .to_string();
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        assert!(!to.exists());
    }

    /// The connection drops in the middle of the zip.
    struct CutForge(FakeForge);

    struct CutReader(std::io::Cursor<Vec<u8>>);

    impl Read for CutReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(buf)? {
                0 => Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset")),
                n => Ok(n),
            }
        }
    }

    impl Fetch for CutForge {
        fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
            let (reader, len) = self.0.open(url)?;
            if url != ZIP_URL {
                return Ok((reader, len));
            }
            let mut bytes = Vec::new();
            let mut reader = reader;
            reader.read_to_end(&mut bytes)?;
            bytes.truncate(bytes.len() / 2);
            Ok((Box::new(CutReader(std::io::Cursor::new(bytes))), len))
        }
    }

    #[test]
    fn a_download_cut_in_the_middle_keeps_nothing() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("Mandy");
        let cut = CutForge(forge("2.0.0", "2.0.0", &release_zip()));
        let error = format!("{:#}", download_release(&cut, "2.0.0", &to, &no_progress()).unwrap_err());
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
        download_release(&forge("2.0.0", "2.0.0", &release_zip()), "2.0.0", &to, &no_progress()).unwrap();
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
        download_release(&forge("2.0.0", "2.0.0", &release_zip()), "2.0.0", &to, &no_progress()).unwrap();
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
        let next = next.into_inner();
        let mut server = forge("2.0.1", "2.0.1", &next);
        server.answers.insert(ZIP_URL.to_owned(), next);
        let info = updater::release_info(&server, Source::Mirror, &Source::Mirror.tag_api("2.0.1")).unwrap();
        assert_eq!(info.latest_version, "2.0.1");
        let zip = updater::download_verified_zip_with(&server, &info, Some(&to), &no_progress()).unwrap();
        let (launcher, _) = updater::apply_archive(zip.reopen().unwrap(), &to).unwrap();
        assert_eq!(launcher.as_deref(), Some(b"launcher 2.0.1".as_slice()), "the launcher is self-replaced after");
        assert_eq!(fs::read(to.join(GAME_RUNTIME)).unwrap(), b"runtime 2.0.1");
        assert_eq!(fs::read(to.join("pipeline-recipes.bin")).unwrap(), b"recipes", "a file the update lacks stays");
        assert_eq!(fs::read(to.join("data").join("settings.ini")).unwrap(), b"neural_rendering=on\n");
    }

    #[test]
    fn no_network_is_a_clear_error() {
        let root = tempfile::tempdir().unwrap();
        let offline = FakeForge { answers: HashMap::new() };
        let error = format!("{:#}", download_release(&offline, "2.0.0", &root.path().join("i"), &no_progress()).unwrap_err());
        assert!(error.contains("cannot be reached") && error.contains("v2.0.0"), "{error}");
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

    #[cfg(not(windows))]
    #[test]
    fn linux_places_without_leonida_exe_offers_download_into_home_mandy() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home").join("user");
        let bin = home.join("Downloads").join(NATIVE_LAUNCHER);
        write(&bin, b"elf");
        let places = Places {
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
