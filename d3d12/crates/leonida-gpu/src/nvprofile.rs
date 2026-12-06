//! Leonida: `leonida nv-profile`, NVIDIA's shader heap for this game through the driver's own profiles.
//!
//! NVIDIA's driver keeps the compiled code of every pipeline in a heap of 512 MiB unless a profile says
//! otherwise. With ray tracing the game reaches some 2,100-2,700 pipelines before that heap is full, and the
//! device is then lost with `0x887A0005` (no page fault, empty breadcrumbs). Darner's testers stopped those
//! losses with the driver setting `0x001ABC0F` at 1 or 2 GiB for the game's exe, on six PCs (RTX 4090 x3,
//! RTX 3090, Windows 10 and 11). This sets that one setting through NVAPI's driver settings (DRS) in a
//! profile of our own ([`PROFILE`]) for the exe names given, shows what applies, and deletes that profile
//! again. Reading needs nothing; writing needs an administrator prompt. Nothing here runs unless asked: no
//! start of the game touches the driver's settings.
//!
//! Adapted from Darner's `nv-profile` (TrustNo1/Darner, `apps/darner/src/nvprofile.rs`, GPL-3.0). The
//! function ids are `nvapi_interface.h`'s and the structures `nvapi.h`'s (`NVDRS_PROFILE`,
//! `NVDRS_APPLICATION`, `NVDRS_SETTING`, version 1).

use std::ffi::c_void;

use anyhow::{Context, Result, bail};

/// The driver setting: the size of the shader heap, in bytes (a DWORD).
pub const SHADER_HEAP_SETTING: u32 = 0x001A_BC0F;
/// Our profile's name in the driver.
pub const PROFILE: &str = "Mandy (shader heap)";
/// The driver setting "Shader disk cache maximum size" (NVIDIA Control Panel > Shader Cache Size), in the global
/// profile. Read by id on an RTX 4070 Laptop with the panel at Unlimited: 0xFFFFFFFF (2026-12-05).
pub const SHADER_CACHE_SIZE_SETTING: u32 = 0x00AC_8497;
/// That setting's value at Unlimited.
pub const CACHE_UNLIMITED: u32 = u32::MAX;
/// The sizes offered, MiB.
pub const SIZES_MB: [u32; 2] = [1024, 2048];
/// The exe names the game runs under: the runtime, and the copy the launcher starts for Smooth Motion.
pub const GAME_EXES: [&str; 2] = ["leonida.exe", "leonida_sm.exe"];

const TEXT_LEN: usize = 2048;
type Text = [u16; TEXT_LEN];

const OK: i32 = 0;
const SETTING_NOT_FOUND: i32 = -160;
const PROFILE_NOT_FOUND: i32 = -163;
const EXECUTABLE_NOT_FOUND: i32 = -166;
const INVALID_USER_PRIVILEGE: i32 = -137;

/// An NVAPI structure version: its size, and the version in the high word.
const fn version<T>(v: u32) -> u32 {
    size_of::<T>() as u32 | (v << 16)
}

#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    gpu_support: u32,
    is_predefined: u32,
    num_apps: u32,
    num_settings: u32,
}

#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    app_name: Text,
    friendly_name: Text,
    launcher: Text,
}

#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: [u8; 4100],
    current: [u8; 4100],
}

// The sizes nvapi.h gives them (version 1).
const _: () = assert!(size_of::<Profile>() == 4116);
const _: () = assert!(size_of::<Application>() == 12296);
const _: () = assert!(size_of::<Setting>() == 12320);

/// `s` as NVAPI's fixed UTF-16 text, cut so that it stays NUL-terminated.
fn text(s: &str) -> Box<Text> {
    let mut out = Box::new([0u16; TEXT_LEN]);
    for (slot, unit) in out.iter_mut().take(TEXT_LEN - 1).zip(s.encode_utf16()) {
        *slot = unit;
    }
    out
}

fn from_text(s: &Text) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// A zeroed NVAPI structure, on the heap (they are 4-12 KB).
fn zeroed<T>() -> Box<T> {
    // SAFETY: every structure here is integers and arrays of them; all zero is a valid value.
    unsafe { Box::new(std::mem::zeroed()) }
}

/// The setting's value for `mb` MiB.
pub fn bytes_of(mb: u32) -> u32 {
    mb << 20
}

/// The exe names a profile is made for: [`GAME_EXES`] and those given, file names only, each once
/// (case-insensitive), `.exe` added where missing.
pub fn exe_names(extra: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in GAME_EXES.iter().copied().chain(extra.iter().map(String::as_str)) {
        let name = name.rsplit(['\\', '/']).next().unwrap_or(name).trim();
        if name.is_empty() {
            continue;
        }
        let name = if name.to_ascii_lowercase().ends_with(".exe") { name.to_owned() } else { format!("{name}.exe") };
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    names
}

type Session = *mut c_void;
type Handle = *mut c_void;

struct Api {
    create_session: unsafe extern "C" fn(*mut Session) -> i32,
    destroy_session: unsafe extern "C" fn(Session) -> i32,
    load_settings: unsafe extern "C" fn(Session) -> i32,
    save_settings: unsafe extern "C" fn(Session) -> i32,
    find_profile: unsafe extern "C" fn(Session, *const u16, *mut Handle) -> i32,
    create_profile: unsafe extern "C" fn(Session, *mut Profile, *mut Handle) -> i32,
    delete_profile: unsafe extern "C" fn(Session, Handle) -> i32,
    create_application: unsafe extern "C" fn(Session, Handle, *mut Application) -> i32,
    find_application: unsafe extern "C" fn(Session, *const u16, *mut Handle, *mut Application) -> i32,
    set_setting: unsafe extern "C" fn(Session, Handle, *mut Setting) -> i32,
    get_setting: unsafe extern "C" fn(Session, Handle, u32, *mut Setting) -> i32,
    get_profile_info: unsafe extern "C" fn(Session, Handle, *mut Profile) -> i32,
    get_global_profile: unsafe extern "C" fn(Session, *mut Handle) -> i32,
}

impl Api {
    fn load() -> Result<Self> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
        // SAFETY: a system DLL by name, looked for in System32 only.
        let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            bail!("nvapi64.dll is not on this PC: no NVIDIA driver, nothing to do");
        }
        // SAFETY: the exported name, NUL-terminated.
        let query = unsafe { GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()) }
            .context("nvapi64.dll has no nvapi_QueryInterface")?;
        // SAFETY: nvapi_QueryInterface takes an interface id and gives a function pointer or null.
        let query: unsafe extern "C" fn(u32) -> *mut c_void = unsafe { std::mem::transmute(query) };
        let get = |id: u32, what: &str| -> Result<*mut c_void> {
            // SAFETY: an id from nvapi_interface.h.
            let f = unsafe { query(id) };
            if f.is_null() { bail!("this NVIDIA driver does not give {what}") } else { Ok(f) }
        };
        let initialize = get(0x0150_E828, "NvAPI_Initialize")?;
        // SAFETY: NvAPI_Initialize(void).
        let status = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(initialize)() };
        if status != OK {
            bail!("NvAPI_Initialize failed ({status}): no NVIDIA card in use?");
        }
        macro_rules! f {
            ($id:expr, $what:expr, $ty:ty) => {
                // SAFETY: the signature nvapi.h gives the function of that id.
                unsafe { std::mem::transmute::<*mut c_void, $ty>(get($id, $what)?) }
            };
        }
        Ok(Self {
            create_session: f!(0x0694_D52E, "NvAPI_DRS_CreateSession", unsafe extern "C" fn(*mut Session) -> i32),
            destroy_session: f!(0xDAD9_CFF8, "NvAPI_DRS_DestroySession", unsafe extern "C" fn(Session) -> i32),
            load_settings: f!(0x375D_BD6B, "NvAPI_DRS_LoadSettings", unsafe extern "C" fn(Session) -> i32),
            save_settings: f!(0xFCBC_7E14, "NvAPI_DRS_SaveSettings", unsafe extern "C" fn(Session) -> i32),
            find_profile: f!(
                0x7E4A_9A0B,
                "NvAPI_DRS_FindProfileByName",
                unsafe extern "C" fn(Session, *const u16, *mut Handle) -> i32
            ),
            create_profile: f!(
                0xCC17_6068,
                "NvAPI_DRS_CreateProfile",
                unsafe extern "C" fn(Session, *mut Profile, *mut Handle) -> i32
            ),
            delete_profile: f!(0x1709_3206, "NvAPI_DRS_DeleteProfile", unsafe extern "C" fn(Session, Handle) -> i32),
            create_application: f!(
                0x4347_A9DE,
                "NvAPI_DRS_CreateApplication",
                unsafe extern "C" fn(Session, Handle, *mut Application) -> i32
            ),
            find_application: f!(
                0xEEE5_66B2,
                "NvAPI_DRS_FindApplicationByName",
                unsafe extern "C" fn(Session, *const u16, *mut Handle, *mut Application) -> i32
            ),
            set_setting: f!(0x577D_D202, "NvAPI_DRS_SetSetting", unsafe extern "C" fn(Session, Handle, *mut Setting) -> i32),
            get_setting: f!(
                0x73BF_8338,
                "NvAPI_DRS_GetSetting",
                unsafe extern "C" fn(Session, Handle, u32, *mut Setting) -> i32
            ),
            get_profile_info: f!(
                0x61CD_6FD6,
                "NvAPI_DRS_GetProfileInfo",
                unsafe extern "C" fn(Session, Handle, *mut Profile) -> i32
            ),
            get_global_profile: f!(
                0x617B_FF9F,
                "NvAPI_DRS_GetCurrentGlobalProfile",
                unsafe extern "C" fn(Session, *mut Handle) -> i32
            ),
        })
    }
}

/// A DRS session with the driver's settings loaded, destroyed when dropped.
struct Drs {
    api: Api,
    session: Session,
}

impl Drs {
    fn open() -> Result<Self> {
        let api = Api::load()?;
        let mut session: Session = std::ptr::null_mut();
        // SAFETY: an out-parameter.
        let status = unsafe { (api.create_session)(&mut session) };
        if status != OK {
            bail!("NvAPI_DRS_CreateSession failed ({status})");
        }
        let drs = Self { api, session };
        // SAFETY: the session just made.
        let status = unsafe { (drs.api.load_settings)(drs.session) };
        if status != OK {
            bail!("NvAPI_DRS_LoadSettings failed ({status})");
        }
        Ok(drs)
    }

    fn find_profile(&self, name: &str) -> Result<Option<Handle>> {
        let name = text(name);
        let mut handle: Handle = std::ptr::null_mut();
        // SAFETY: a NUL-terminated name and an out-parameter.
        match unsafe { (self.api.find_profile)(self.session, name.as_ptr(), &mut handle) } {
            OK => Ok(Some(handle)),
            PROFILE_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_FindProfileByName failed ({status})"),
        }
    }

    /// The profile the driver applies to `exe`, with its name.
    fn profile_of(&self, exe: &str) -> Result<Option<(Handle, String)>> {
        let name = text(exe);
        let mut handle: Handle = std::ptr::null_mut();
        let mut app = zeroed::<Application>();
        app.version = version::<Application>(1);
        // SAFETY: a NUL-terminated name and out-parameters.
        match unsafe { (self.api.find_application)(self.session, name.as_ptr(), &mut handle, &mut *app) } {
            OK => Ok(Some((handle, self.profile_name(handle)?))),
            EXECUTABLE_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_FindApplicationByName({exe}) failed ({status})"),
        }
    }

    fn profile_name(&self, handle: Handle) -> Result<String> {
        let mut info = zeroed::<Profile>();
        info.version = version::<Profile>(1);
        // SAFETY: a handle of this session and an out-parameter.
        let status = unsafe { (self.api.get_profile_info)(self.session, handle, &mut *info) };
        if status != OK {
            bail!("NvAPI_DRS_GetProfileInfo failed ({status})");
        }
        Ok(from_text(&info.name))
    }

    /// The heap setting in `profile`, `None` where it does not set it.
    fn heap(&self, profile: Handle) -> Result<Option<u32>> {
        self.dword(profile, SHADER_HEAP_SETTING)
    }

    /// The shader cache size the global profile sets (NVIDIA Control Panel's Shader Cache Size), `None` where it
    /// does not set it (the driver's default).
    fn cache_size(&self) -> Result<Option<u32>> {
        let mut global: Handle = std::ptr::null_mut();
        // SAFETY: an out-parameter.
        let status = unsafe { (self.api.get_global_profile)(self.session, &mut global) };
        if status != OK {
            bail!("NvAPI_DRS_GetCurrentGlobalProfile failed ({status})");
        }
        self.dword(global, SHADER_CACHE_SIZE_SETTING)
    }

    /// A DWORD setting `id` in `profile`, `None` where it does not set it.
    fn dword(&self, profile: Handle, id: u32) -> Result<Option<u32>> {
        let mut setting = zeroed::<Setting>();
        setting.version = version::<Setting>(1);
        // SAFETY: a handle of this session and an out-parameter.
        match unsafe { (self.api.get_setting)(self.session, profile, id, &mut *setting) } {
            OK => Ok(Some(u32::from_le_bytes([setting.current[0], setting.current[1], setting.current[2], setting.current[3]]))),
            SETTING_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_GetSetting failed ({status})"),
        }
    }

    fn set_heap(&self, profile: Handle, bytes: u32) -> Result<()> {
        let mut setting = zeroed::<Setting>();
        setting.version = version::<Setting>(1);
        setting.id = SHADER_HEAP_SETTING;
        setting.kind = 0; // NVDRS_DWORD_TYPE
        setting.current[..4].copy_from_slice(&bytes.to_le_bytes());
        // SAFETY: a handle of this session and the setting.
        let status = unsafe { (self.api.set_setting)(self.session, profile, &mut *setting) };
        if status != OK {
            bail!("NvAPI_DRS_SetSetting failed ({status})");
        }
        Ok(())
    }

    fn create_profile(&self, name: &str) -> Result<Handle> {
        let mut profile = zeroed::<Profile>();
        profile.version = version::<Profile>(1);
        profile.name = *text(name);
        let mut handle: Handle = std::ptr::null_mut();
        // SAFETY: the profile's description and an out-parameter.
        let status = unsafe { (self.api.create_profile)(self.session, &mut *profile, &mut handle) };
        if status != OK {
            bail!("NvAPI_DRS_CreateProfile failed ({status})");
        }
        Ok(handle)
    }

    fn add_app(&self, profile: Handle, exe: &str) -> Result<()> {
        let mut app = zeroed::<Application>();
        app.version = version::<Application>(1);
        app.app_name = *text(exe);
        app.friendly_name = *text(exe);
        // SAFETY: a handle of this session and the application.
        let status = unsafe { (self.api.create_application)(self.session, profile, &mut *app) };
        if status != OK {
            bail!("NvAPI_DRS_CreateApplication({exe}) failed ({status})");
        }
        Ok(())
    }

    fn delete_profile(&self, profile: Handle) -> Result<()> {
        // SAFETY: a handle of this session.
        let status = unsafe { (self.api.delete_profile)(self.session, profile) };
        if status != OK {
            bail!("NvAPI_DRS_DeleteProfile failed ({status})");
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        // SAFETY: the session.
        match unsafe { (self.api.save_settings)(self.session) } {
            OK => Ok(()),
            INVALID_USER_PRIVILEGE => bail!(
                "the driver refused to save: run this from an administrator prompt (right-click Terminal or PowerShell, Run as administrator)"
            ),
            status => bail!("NvAPI_DRS_SaveSettings failed ({status})"),
        }
    }
}

impl Drop for Drs {
    fn drop(&mut self) {
        // SAFETY: the session made in `open`.
        unsafe { (self.api.destroy_session)(self.session) };
    }
}

/// What a heap value reads as.
pub fn describe(value: Option<u32>) -> String {
    match value {
        Some(bytes) => format!("{} MiB (0x{bytes:08X})", bytes >> 20),
        None => "not set (the driver's 512 MiB)".to_owned(),
    }
}

/// What a shader cache size value reads as. Only Unlimited's value is known for sure; others are shown as
/// given (the panel's 5, 10 and 100 GB choices are not yet read back).
pub fn describe_cache(value: Option<u32>) -> String {
    match value {
        Some(CACHE_UNLIMITED) => "Unlimited".to_owned(),
        Some(v) => format!("limited (value {v}, 0x{v:08X})"),
        None => "the driver's default (limited)".to_owned(),
    }
}

/// Whether the shader cache size is Unlimited, with a line saying so. Reads only; for the play script, which warns
/// at the start when it is not (`leonida nv-profile --cache`: exit code 0 Unlimited, 1 not, 2 no NVIDIA driver).
pub fn cache(drs_line: bool) -> Result<bool> {
    let drs = Drs::open()?;
    let size = drs.cache_size()?;
    if drs_line {
        println!("NVIDIA shader cache size: {}", describe_cache(size));
    }
    Ok(size == Some(CACHE_UNLIMITED))
}

/// Prints what the driver applies to each of `exes` now. Reads only.
pub fn status(exes: &[String]) -> Result<()> {
    let drs = Drs::open()?;
    println!("NVIDIA shader cache size: {}", describe_cache(drs.cache_size()?));
    for exe in exes {
        match drs.profile_of(exe)? {
            Some((handle, name)) => println!("{exe}: profile \"{name}\", shader heap {}", describe(drs.heap(handle)?)),
            None => println!("{exe}: in no profile, shader heap {}", describe(None)),
        }
    }
    Ok(())
}

/// Whether the driver gives each of `exes` a heap of at least 1 GiB (what [`install`] sets). Reads only; for
/// the launcher, which offers the profile once when ray tracing is turned on (`leonida nv-profile --check`:
/// exit code 0 set, 1 not set, 2 no NVIDIA driver or an error).
pub fn check(exes: &[String]) -> Result<bool> {
    let drs = Drs::open()?;
    for exe in exes {
        let heap = match drs.profile_of(exe)? {
            Some((handle, _)) => drs.heap(handle)?,
            None => None,
        };
        if !is_raised(heap) {
            println!("not set: {exe} has a shader heap {}", describe(heap));
            return Ok(false);
        }
    }
    println!("set: the shader heap is 1 GiB or more for {}", exes.join(", "));
    Ok(true)
}

/// The first of `exes` whose shader heap is not raised, with its heap (`None` where no profile sets it); `None`
/// when all are raised. Reads the driver's settings and writes nothing (the start's advice).
pub fn first_unraised(exes: &[String]) -> Result<Option<(String, Option<u32>)>> {
    let drs = Drs::open()?;
    for exe in exes {
        let heap = match drs.profile_of(exe)? {
            Some((handle, _)) => drs.heap(handle)?,
            None => None,
        };
        if !is_raised(heap) {
            return Ok(Some((exe.clone(), heap)));
        }
    }
    Ok(None)
}

/// Whether a heap value is one [`install`] would leave as it is (1 GiB or more).
pub fn is_raised(heap: Option<u32>) -> bool {
    heap.is_some_and(|bytes| bytes >= bytes_of(SIZES_MB[0]))
}

/// The size offered for a card with `vram_mb` of its own memory: 1 GiB up to 8 GB cards, where the heap's
/// memory is taken from the textures', 2 GiB above.
pub fn size_for(vram_mb: u64) -> u32 {
    if vram_mb <= 8 * 1024 { SIZES_MB[0] } else { SIZES_MB[1] }
}

/// Sets the heap to `mb` MiB for `exes`: in [`PROFILE`] (made if missing), or, for an exe the driver already
/// puts in another profile (one made with NVIDIA Profile Inspector, say), in that one.
pub fn install(mb: u32, exes: &[String]) -> Result<()> {
    if !SIZES_MB.contains(&mb) {
        bail!("--mb {mb}: use 1024 or 2048");
    }
    let bytes = bytes_of(mb);
    let drs = Drs::open()?;
    let ours = match drs.find_profile(PROFILE)? {
        Some(handle) => handle,
        None => drs.create_profile(PROFILE)?,
    };
    drs.set_heap(ours, bytes)?;
    for exe in exes {
        match drs.profile_of(exe)? {
            Some((_, name)) if name == PROFILE => println!("{exe}: already in \"{PROFILE}\""),
            Some((handle, name)) => {
                drs.set_heap(handle, bytes)?;
                println!("{exe}: is in the profile \"{name}\"; the shader heap is set there (--remove does not undo that one)");
            }
            None => {
                drs.add_app(ours, exe)?;
                println!("{exe}: added to \"{PROFILE}\"");
            }
        }
    }
    drs.save()?;
    println!("shader heap set to {mb} MiB: it applies at the next start of the game. `leonida nv-profile --remove` takes it away.");
    Ok(())
}

/// Deletes [`PROFILE`].
pub fn remove() -> Result<()> {
    let drs = Drs::open()?;
    match drs.find_profile(PROFILE)? {
        Some(handle) => {
            drs.delete_profile(handle)?;
            drs.save()?;
            println!("removed the profile \"{PROFILE}\": the driver's own settings apply again");
        }
        None => println!("there is no profile \"{PROFILE}\": nothing to remove"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heap_value_is_the_size_in_bytes() {
        assert_eq!(bytes_of(1024), 0x4000_0000);
        assert_eq!(bytes_of(2048), 0x8000_0000);
        assert_eq!(describe(Some(bytes_of(2048))), "2048 MiB (0x80000000)");
    }

    #[test]
    fn a_heap_of_1_gib_or_more_counts_as_set() {
        assert!(!is_raised(None));
        assert!(!is_raised(Some(512 << 20)));
        assert!(is_raised(Some(bytes_of(1024))));
        assert!(is_raised(Some(bytes_of(2048))));
    }

    #[test]
    fn eight_gb_cards_get_1_gib_bigger_ones_2() {
        assert_eq!(size_for(6 * 1024), 1024);
        assert_eq!(size_for(8 * 1024), 1024);
        assert_eq!(size_for(8188), 1024);
        assert_eq!(size_for(12 * 1024), 2048);
        assert_eq!(size_for(24 * 1024), 2048);
    }

    #[test]
    fn the_cache_size_reads_unlimited_or_limited() {
        assert_eq!(describe_cache(Some(CACHE_UNLIMITED)), "Unlimited");
        assert_eq!(describe_cache(None), "the driver's default (limited)");
        assert!(describe_cache(Some(10240)).starts_with("limited"));
    }

    #[test]
    fn versions_carry_the_structure_size() {
        assert_eq!(version::<Profile>(1), 0x0001_1014);
        assert_eq!(version::<Application>(1), 0x0001_3008);
        assert_eq!(version::<Setting>(1), 0x0001_3020);
    }

    #[test]
    fn exe_names_are_file_names_once_each() {
        let extra = vec![r"C:\Mandy\target\diag\LEONIDA.EXE".to_owned(), "other".to_owned(), " ".to_owned()];
        assert_eq!(exe_names(&extra), ["leonida.exe", "leonida_sm.exe", "other.exe"]);
        assert_eq!(exe_names(&[]), ["leonida.exe", "leonida_sm.exe"]);
    }

    #[test]
    fn texts_round_trip_and_long_ones_stay_terminated() {
        assert_eq!(from_text(&text(PROFILE)), PROFILE);
        let long = "x".repeat(5000);
        let t = text(&long);
        assert_eq!(t[TEXT_LEN - 1], 0);
        assert_eq!(from_text(&t).len(), TEXT_LEN - 1);
    }
}
