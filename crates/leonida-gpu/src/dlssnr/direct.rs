//! The direct loader: DLSS 5 Neural Rendering on GeForce RTX 20, 30 and 40
//! cards, through a third-party build of `nvngx_dlssnr.dll` that is not
//! signed by NVIDIA (the compatibility build). NGX loads only
//! a DLL NVIDIA signed, so we load this one ourselves, with `LoadLibraryExW`,
//! from its own folder ([`folder`], never one NGX searches), and start it on
//! the host device with its own `NVSDK_NGX_D3D12_Init_Ext`. Its features are
//! then made, evaluated and released through its own exports, with parameter
//! maps of NGX's core.
//!
//! Before it is loaded, the DLL and every folder above it are opened and kept
//! open, so nothing can rename or replace them while we use them; the DLL is
//! refused on a network or substituted drive, behind a link, or when its
//! SHA-256 is not the one build we know ([`super::digest`]). The module
//! Windows loaded is checked to be that same file. A driver older than
//! 610.88 is refused: without its support of the feature, the direct start
//! may hang the card.
//!
//! One session at a time ([`session`]): turned off and on again while the
//! lists that hold the old feature have not run, the session still alive is
//! taken again; one being shut down is waited for. Opening and shutting down
//! go under one lock.
//!
//! Adapted from skuza-oss/vodka (`dlss/nr/runtime/direct.rs` and
//! `dlss/nr/runtime.rs` @ 926b76cb0, GPL-3.0-or-later); who wrote what is in
//! `docs/credits.md`.

use std::ffi::{OsString, c_void};
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::Interface;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

use super::{caller, digest};
use crate::dlss::{CreateFeature, DestroyParams, EvaluateFeature, Map, Ngx, Params, ReleaseFeature, succeeded};

/// The compatibility DLL's folder beside `leonida.exe`, where the launcher's
/// `dlss-nr-compat` package puts it.
pub(super) const FOLDER: &str = "dlss-nr-compat";
/// The oldest driver the direct start is made on: 610.88, as
/// [`crate::host::Host::nvidia_driver_version`] counts it.
pub(super) const MIN_DRIVER: u32 = 61088;
/// `NVSDK_NGX_Result_FAIL_OutOfDate`: the driver is too old for the feature.
pub(super) const OUT_OF_DATE: u32 = 0xBAD0_000C;
/// The application identifier the compatibility build was started with.
const APP_ID: u64 = 0x2448_0451;

pub(super) const UPDATE: &str = "the NVIDIA driver is older than 610.88";
const ELSEWHERE: &str = "the compatibility DLL is on a network or substituted drive, behind a link, or in a folder \
                         that cannot be checked";
const UNCHECKED: &str = "the compatibility DLL could not be checked";

/// `NVSDK_NGX_D3D12_Init_Ext`.
type InitExt = unsafe extern "C" fn(app: u64, data: *const u16, device: *mut c_void, version: u32, params: *mut Params) -> u32;
/// `NVSDK_NGX_D3D12_Shutdown1`.
type Shutdown = unsafe extern "C" fn(device: *mut c_void) -> u32;

/// The compatibility DLL's folder: `LEONIDA_DLSS_NR_COMPAT_DIR` (the launcher
/// says it), else [`FOLDER`] beside `leonida.exe`.
pub(super) fn folder() -> Option<PathBuf> {
    folder_of(
        std::env::var_os("LEONIDA_DLSS_NR_COMPAT_DIR"),
        std::env::current_exe().ok().as_deref().and_then(Path::parent),
    )
}

fn folder_of(named: Option<OsString>, exe_folder: Option<&Path>) -> Option<PathBuf> {
    named
        .filter(|v| !v.to_string_lossy().trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| exe_folder.map(|f| f.join(FOLDER)))
}

/// The DLL is in its folder (not yet checked).
pub(super) fn present() -> bool {
    folder().is_some_and(|f| f.join(super::DLL).is_file())
}

/// The drive letter of an absolute DOS path, plain or verbatim.
fn drive_letter(path: &Path) -> Option<u8> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive),
            _ => None,
        },
        _ => None,
    }
}

/// `path` is absolute on a local drive (removable, fixed or RAM) that is a
/// device of its own, not a network share or a `SUBST` of another folder,
/// and names no stream and no `..`.
fn local(path: &Path) -> bool {
    let Some(drive) = drive_letter(path) else { return false };
    let plain = path.has_root()
        && path
            .components()
            .skip(2)
            .all(|c| matches!(c, Component::Normal(name) if !name.as_encoded_bytes().contains(&b':')));
    if !plain {
        return false;
    }
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, QueryDosDeviceW};
    let name = [u16::from(drive), u16::from(b':'), 0];
    let mut target = [0u16; 1024];
    // SAFETY: a terminated drive name and a buffer of its length. The first
    // string is the drive's mapping now.
    let len = unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) } as usize;
    let first = target[..len.min(target.len())].split(|&c| c == 0).next().unwrap_or_default();
    let device = String::from_utf16_lossy(first);
    if !device.strip_prefix(r"\Device\").is_some_and(|d| !d.is_empty() && !d.contains('\\')) {
        return false;
    }
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: a terminated root. 2 removable, 3 fixed, 6 RAM disk.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
}

/// A folder or file of the path, opened as it is (a link is not followed):
/// none where it is not there; refused where it is a link or of the other
/// kind. Others may read it, not change, rename or delete it while open.
fn open_part(path: &Path, folder: bool) -> Result<Option<File>, &'static str> {
    const FILE_SHARE_READ: u32 = 1;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    if folder {
        // FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY: access enough that the
        // sharing asked for holds on a folder too.
        options.access_mode(0x81);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNCHECKED),
    };
    let meta = file.metadata().map_err(|_| UNCHECKED)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.is_dir() != folder {
        return Err(ELSEWHERE);
    }
    Ok(Some(file))
}

/// Where an open file really is, as Windows resolves it.
fn resolved(file: &File) -> Result<PathBuf, &'static str> {
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut path = vec![0u16; 32768];
    // SAFETY: a live handle and a buffer of its length; flags 0: the
    // normalised DOS path.
    let len = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), path.as_mut_ptr(), path.len() as u32, 0) }
        as usize;
    if len == 0 || len >= path.len() {
        return Err(UNCHECKED);
    }
    Ok(OsString::from_wide(&path[..len]).into())
}

/// Where a folder really is, its links followed; none where it cannot be
/// opened (not there).
fn final_folder(path: &Path) -> Option<PathBuf> {
    const FILE_SHARE_ALL: u32 = 7;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let open = OpenOptions::new()
        .access_mode(0x80) // FILE_READ_ATTRIBUTES
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    resolved(&open).ok()
}

/// The volume and file identifiers of an open file (`FILE_ID_INFO`).
fn file_id(file: &File) -> Result<[u64; 3], &'static str> {
    use windows_sys::Win32::Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx};
    let mut id = [0u64; 3];
    // SAFETY: a live handle and an aligned buffer of the structure's size.
    let done = unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo, id.as_mut_ptr().cast(), size_of_val(&id) as u32)
    };
    if done != 0 { Ok(id) } else { Err(UNCHECKED) }
}

/// `resolved` (a verbatim path, as Windows gives it) is `path`: the same
/// drive and the same names, case aside.
fn same_place(path: &Path, resolved: &Path) -> bool {
    let name = |c: Component<'_>| c.as_os_str().to_ascii_lowercase();
    local(resolved)
        && drive_letter(resolved).map(|d| d.to_ascii_uppercase()) == drive_letter(path).map(|d| d.to_ascii_uppercase())
        && resolved.components().skip(2).map(name).eq(path.components().skip(2).map(name))
}

/// The compatibility DLL, open with every folder above it for the run.
pub(super) struct Compat {
    _folders: Vec<File>,
    dll: File,
    path: PathBuf,
}

impl Compat {
    /// Opens and checks the DLL in `folder`: local, no link on the way, not
    /// in one of `searched` (the folders NGX looks in), and the build we
    /// know. A fingerprint we do not know is said in the log.
    pub(super) fn open(folder: &Path, searched: &[PathBuf]) -> Result<Compat, String> {
        if !local(folder) {
            return Err(ELSEWHERE.into());
        }
        let searched_here = || {
            format!("the compatibility DLL's folder {} is one NGX looks in; it needs a folder of its own", folder.display())
        };
        let key = |p: &Path| p.components().map(|c| c.as_os_str().to_ascii_lowercase()).collect::<Vec<_>>();
        if searched.iter().any(|s| key(s) == key(folder)) {
            return Err(searched_here());
        }
        // From the drive's root down: a link opened as it is never leads on.
        let mut folders = Vec::new();
        for part in folder.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let Some(open) = open_part(part, true)? else {
                return Err(format!("no folder {}", folder.display()));
            };
            folders.push(open);
        }
        // Where the folder really is, against where NGX's folders really
        // are (links followed): another spelling of the same folder (a
        // `\\?\` prefix, a short name, a link) is refused as well.
        let here = resolved(folders.last().ok_or(UNCHECKED)?)?;
        let same = |a: &Path, b: &Path| a.as_os_str().to_ascii_lowercase() == b.as_os_str().to_ascii_lowercase();
        if searched.iter().filter_map(|s| final_folder(s)).any(|s| same(&s, &here)) {
            return Err(searched_here());
        }
        let path = folder.join(super::DLL);
        let dll = open_part(&path, false)?.ok_or_else(|| format!("no {} in {}", super::DLL, folder.display()))?;
        if !same_place(&path, &resolved(&dll)?) {
            return Err(ELSEWHERE.into());
        }
        // The bytes hashed are the open file's, which nobody can change now.
        let digest = digest::sha256(&dll).ok_or(UNCHECKED)?;
        if !digest::known(&digest) {
            tracing::warn!(
                sha256 = %digest,
                "DLSS NR: the compatibility DLL is not the build we know; it is not loaded (reinstall the \
                 dlss-nr-compat runtime in the launcher)"
            );
            return Err(format!("the compatibility DLL's fingerprint is unknown ({digest})"));
        }
        let compat = Compat { _folders: folders, dll, path };
        compat.same_file(&compat.path)?;
        Ok(compat)
    }

    /// `path` is still the file we checked.
    fn same_file(&self, path: &Path) -> Result<(), &'static str> {
        let again = open_part(path, false)?.ok_or(UNCHECKED)?;
        if file_id(&again)? == file_id(&self.dll)? { Ok(()) } else { Err(UNCHECKED) }
    }
}

/// The feature's calls: NGX's, or the compatibility DLL's.
#[derive(Clone, Copy)]
pub(super) struct Calls {
    pub(super) create: CreateFeature,
    pub(super) evaluate: EvaluateFeature,
    pub(super) release: ReleaseFeature,
}

struct Library(usize);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: our one reference from `LoadLibraryExW`.
        unsafe { FreeLibrary(self.0 as _) };
    }
}

/// A capability map of NGX's core, destroyed by it.
pub(super) struct Caps {
    pub(super) map: Map,
    destroy: DestroyParams,
}

// SAFETY: a map used and destroyed under `crate::dlss::lock` only.
unsafe impl Send for Caps {}
// SAFETY: as above.
unsafe impl Sync for Caps {}

impl Caps {
    pub(super) fn new(ngx: &Ngx) -> Result<Caps, String> {
        let _held = crate::dlss::lock();
        let mut params = std::ptr::null_mut();
        // SAFETY: the core's export; it writes the map's pointer.
        let result = unsafe { (ngx.capability)(&mut params) };
        if result == OUT_OF_DATE {
            return Err(UPDATE.into());
        }
        if !succeeded(result) || params.is_null() {
            return Err(format!("NGX gave no capability parameters ({})", crate::dlss::result_text(result)));
        }
        Ok(Caps { map: Map { params, layout: ngx.layout }, destroy: ngx.destroy })
    }

    /// NGX says the driver is too old for the feature.
    fn needs_update(&self) -> bool {
        let _held = crate::dlss::lock();
        self.map.get_i32(c"DLSSNR.NeedsUpdatedDriver").is_some_and(|v| v != 0)
            || self.map.get_i32(c"DLSSNR.FeatureInitResult").map(|v| v as u32) == Some(OUT_OF_DATE)
    }
}

impl Drop for Caps {
    fn drop(&mut self) {
        let _held = crate::dlss::lock();
        // SAFETY: our map, from the core that destroys it.
        unsafe { (self.destroy)(self.map.params) };
    }
}

/// What a started DLL holds until it is let go ([`Held::unload`]).
struct Held {
    /// The map its start was given.
    caps: Caps,
    imports: caller::Imports,
    library: Library,
}

impl Held {
    /// The map destroyed, the imports put back, then the DLL unloaded; kept
    /// loaded where a page of its imports could not be protected again.
    fn unload(self) {
        let Held { caps, mut imports, library } = self;
        drop(caps);
        if imports.put_back() {
            drop(library);
        } else {
            tracing::error!("DLSS NR: the compatibility DLL stays loaded: a page of its imports stays writable");
            std::mem::forget(library);
        }
    }
}

/// The compatibility DLL started on the host device. Its features hold it
/// (`super::Feature`): it is shut down after the last is released.
pub(super) struct Session {
    pub(super) calls: Calls,
    shutdown: Shutdown,
    device: ID3D12Device,
    held: Option<Held>,
}

/// The session alive, if any; its lock is held while one is opened or shut
/// down, so that two never overlap.
static SLOT: Mutex<Option<Weak<Session>>> = Mutex::new(None);

/// The session alive (turned off and on again before the lists holding the
/// old feature have run), else a new one. One being shut down is waited for
/// first.
pub(super) fn session(compat: &Compat, device: &ID3D12Device, ngx: &Ngx) -> Result<Arc<Session>, String> {
    loop {
        let mut slot = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref().map(Weak::upgrade) {
            Some(Some(alive)) => return Ok(alive),
            // Its last share went: its shutdown is about to take the lock.
            Some(None) => {
                drop(slot);
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            None => {}
        }
        let open = Arc::new(Session::open(compat, device, ngx)?);
        *slot = Some(Arc::downgrade(&open));
        return Ok(open);
    }
}

// SAFETY: function pointers into the DLL, called under `crate::dlss::lock`;
// D3D12 objects are free-threaded.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        // No session opens while this one goes.
        let mut slot = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        let result = {
            let _held = crate::dlss::lock();
            // SAFETY: started on this device; every feature of it was released.
            caller::scoped(|| unsafe { (self.shutdown)(self.device.as_raw()) })
        };
        if !succeeded(result) {
            tracing::warn!(result = %crate::dlss::result_text(result), "DLSS NR: the compatibility DLL's shutdown failed");
        } else {
            tracing::info!("DLSS NR: the compatibility DLL was shut down");
        }
        if let Some(held) = self.held.take() {
            held.unload();
        }
        // (Its own entry: no other session could open meanwhile.)
        *slot = None;
    }
}

impl Session {
    /// Loads the checked DLL and starts it on `device`.
    pub(super) fn open(compat: &Compat, device: &ID3D12Device, ngx: &Ngx) -> Result<Session, String> {
        // NGX may say, at a later start, that the driver is too old: then the
        // direct start is not forced.
        let caps = Caps::new(ngx)?;
        if caps.needs_update() {
            return Err(UPDATE.into());
        }
        compat.same_file(&compat.path)?;
        // Loaded by its path, not by the handle we hold: Windows has no load
        // from a handle. The DLL and every folder above it stay open without
        // write, delete or rename sharing, so the path names the file we
        // hashed; the checks after the load only find out, they could not
        // prevent, a module loaded from elsewhere.
        let path: Vec<u16> = compat.path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: the absolute path of the checked DLL, still open; only the
        // system's folder is searched for what it imports (never its own
        // folder, the current one, PATH or the executable's).
        let module = unsafe { LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err(format!("the compatibility DLL could not be loaded ({})", std::io::Error::last_os_error()));
        }
        let library = Library(module as usize);
        let mut loaded = vec![0u16; 32768];
        // SAFETY: a loaded module and a buffer of its length.
        let len = unsafe { GetModuleFileNameW(module, loaded.as_mut_ptr(), loaded.len() as u32) } as usize;
        if len == 0 || len >= loaded.len() {
            return Err(UNCHECKED.into());
        }
        let actual = PathBuf::from(OsString::from_wide(&loaded[..len]));
        if !same_place(&compat.path, &actual) {
            return Err(UNCHECKED.into());
        }
        compat.same_file(&actual)?;
        let export = |name: &std::ffi::CStr| -> Result<usize, String> {
            // SAFETY: a loaded module and a terminated name.
            unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                .map(|f| f as usize)
                .ok_or_else(|| format!("the compatibility DLL has no {}", name.to_string_lossy()))
        };
        let (init, create, evaluate, release, shutdown) = (
            export(c"NVSDK_NGX_D3D12_Init_Ext")?,
            export(c"NVSDK_NGX_D3D12_CreateFeature")?,
            export(c"NVSDK_NGX_D3D12_EvaluateFeature")?,
            export(c"NVSDK_NGX_D3D12_ReleaseFeature")?,
            export(c"NVSDK_NGX_D3D12_Shutdown1")?,
        );
        // SAFETY: the D3D12 exports of the build we know, of these signatures.
        let (init, calls, shutdown) = unsafe {
            (
                std::mem::transmute::<usize, InitExt>(init),
                Calls {
                    create: std::mem::transmute::<usize, CreateFeature>(create),
                    evaluate: std::mem::transmute::<usize, EvaluateFeature>(evaluate),
                    release: std::mem::transmute::<usize, ReleaseFeature>(release),
                },
                std::mem::transmute::<usize, Shutdown>(shutdown),
            )
        };
        // SAFETY: the checked DLL, which `library` keeps loaded until after
        // the imports are put back (on every way out of here too).
        let imports = match unsafe { caller::Imports::install(module) } {
            Ok(imports) => imports,
            Err(failed) => {
                if failed.keep_loaded {
                    tracing::error!("DLSS NR: the compatibility DLL stays loaded: a page of its imports stays writable");
                    std::mem::forget(library);
                }
                return Err(failed.why.into());
            }
        };
        let held = Held { caps, imports, library };
        // NGX writes its own files (logs) under this folder.
        let data: Vec<u16> = std::env::temp_dir().as_os_str().encode_wide().chain(Some(0)).collect();
        let result = {
            let _held = crate::dlss::lock();
            // SAFETY: the live host device, a terminated folder and a map
            // kept until after the shutdown.
            caller::scoped(|| unsafe {
                init(APP_ID, data.as_ptr(), device.as_raw(), crate::dlss::NGX_VERSION_API, held.caps.map.params)
            })
        };
        if !succeeded(result) {
            held.unload();
            return Err(if result == OUT_OF_DATE {
                UPDATE.into()
            } else {
                format!("the compatibility DLL's start failed ({})", crate::dlss::result_text(result))
            });
        }
        tracing::info!("DLSS NR: the compatibility DLL was started on the device (direct loader)");
        Ok(Session { calls, shutdown, device: device.clone(), held: Some(held) })
    }
}

/// The compatibility DLL checked once for the run (and kept open), or why not.
pub(super) fn compat(searched: &[PathBuf]) -> Result<&'static Compat, String> {
    static CHECKED: OnceLock<Result<Compat, String>> = OnceLock::new();
    CHECKED
        .get_or_init(|| {
            let folder = folder().ok_or("no folder for the compatibility DLL")?;
            Compat::open(&folder, searched)
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_the_variables_else_its_own_beside_the_executable() {
        let exe = Path::new(r"C:\Leonida\bin");
        assert_eq!(folder_of(None, Some(exe)), Some(exe.join(FOLDER)));
        assert_eq!(folder_of(Some("  ".into()), Some(exe)), Some(exe.join(FOLDER)));
        assert_eq!(folder_of(Some(r"E:\nr".into()), Some(exe)), Some(PathBuf::from(r"E:\nr")));
        assert_eq!(folder_of(None, None), None);
    }

    #[test]
    fn shares_streams_and_relative_paths_are_not_local() {
        assert!(!local(Path::new(r"\\server\share\nr")));
        assert!(!local(Path::new("relative")));
        assert!(!local(Path::new(r"C:relative")));
        assert!(!local(Path::new(r"C:\nr\..\other")));
        assert!(!local(Path::new(r"C:\nr\file.dll:stream")));
    }

    #[test]
    fn an_open_file_is_where_its_path_says_and_nowhere_else() {
        let exe = std::env::current_exe().unwrap();
        let open = open_part(&exe, false).unwrap().unwrap();
        let at = resolved(&open).unwrap();
        assert!(same_place(&exe, &at));
        assert!(!same_place(&exe.with_file_name(super::super::DLL), &at));
        assert!(!same_place(&exe, Path::new(r"\\?\UNC\server\share\nvngx_dlssnr.dll")));
        // A folder asked as a file, and the other way round.
        assert_eq!(open_part(exe.parent().unwrap(), false).err(), Some(ELSEWHERE));
        assert_eq!(open_part(&exe, true).err(), Some(ELSEWHERE));
    }

    #[test]
    fn a_missing_misplaced_or_unknown_dll_is_refused_and_a_link_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        // (By its long name: `TEMP` may hold a short one, `RUNNER~1`, which is refused as another spelling.)
        let folder = root.path().canonicalize().unwrap().join(FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let missing = Compat::open(&folder, &[]).err().unwrap();
        assert!(missing.starts_with("no nvngx_dlssnr.dll"), "{missing}");
        let dll = folder.join(super::super::DLL);
        std::fs::write(&dll, b"not the build we know").unwrap();
        let refused = Compat::open(&folder, &[]).err().unwrap();
        assert!(refused.contains("fingerprint is unknown"), "{refused}");
        // One of NGX's folders, whatever the case.
        let upper = PathBuf::from(folder.to_string_lossy().to_uppercase());
        assert!(Compat::open(&folder, &[upper]).err().unwrap().contains("one NGX looks in"));
        // Windows' own junction for old programs, read only.
        if let Some(drive) = std::env::var_os("SystemDrive") {
            let link = PathBuf::from(drive).join(r"\Users\All Users");
            if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_attributes() & 0x400 != 0) {
                assert!(Compat::open(&link.join("missing-nr"), &[]).is_err());
            }
        }
    }

    #[test]
    fn a_checked_file_cannot_be_renamed_and_another_is_told_apart() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("held.dll");
        std::fs::write(&path, b"x").unwrap();
        let open = open_part(&path, false).unwrap().unwrap();
        let compat = Compat { _folders: Vec::new(), dll: open, path: path.clone() };
        assert!(compat.same_file(&path).is_ok());
        let other = root.path().join("other.dll");
        std::fs::write(&other, b"x").unwrap();
        assert_eq!(compat.same_file(&other), Err(UNCHECKED));
        assert!(std::fs::rename(&path, root.path().join("moved.dll")).is_err());
    }
}
