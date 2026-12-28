//! A setting of NVIDIA's driver for this program: more room for programs on the card.
//!
//! The driver keeps settings by program ("profiles", which its control panel shows too). One of them has no name in NVIDIA's own list, [`SETTING`]:
//! the bytes the driver keeps programs in, 512 MiB if nothing is set. It has been seen to crash with that when a program has as many of them as this
//! game. It is read here once at the start, and written if it is less than [`ENOUGH`]. The driver lets only an administrator write it, so the line in
//! the log says what to do if it is too little; it stays when this program is gone.
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

pub(super) const NVIDIA: u32 = 0x10de;

const SETTING: u32 = 0x001a_bc0f;
const ENOUGH: u32 = 1 << 30;
/// Whether the driver keeps on disk what it compiled, and the most MiB of it (NVIDIA's own list has both: PS_SHADERDISKCACHE and its MAX_SIZE).
const ON_DISK: u32 = 0x0019_8fff;
const ON_DISK_MIB: u32 = 0x00ac_8497;
/// The profile a program without one gets: the one `an earlier port nv-profile` makes too (NOTICE.md), whose `--remove` takes it away.
const PROFILE: &str = "Mandy (shader heap)";

/// Answers of the driver's that mean something here.
const NO_SUCH_SETTING: i32 = -160;
const NO_SUCH_PROFILE: i32 = -163;
const NO_SUCH_PROGRAM: i32 = -166;
const ADMINISTRATORS_ONLY: i32 = -137;

type Text = [u16; 2048];
type Handle = *mut c_void;

#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    cards: u32,
    predefined: u32,
    programs: u32,
    settings: u32,
}

#[repr(C)]
struct Program {
    version: u32,
    predefined: u32,
    name: Text,
    friendly: Text,
    launcher: Text,
}

/// (Its values are a number, a text or bytes, whichever is longest.)
#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    kind: u32,
    place: u32,
    predefined_now: u32,
    predefined_valid: u32,
    predefined: [u32; 1025],
    value: [u32; 1025],
}

const _: () = assert!(size_of::<Profile>() == 4116 && size_of::<Program>() == 12296 && size_of::<Setting>() == 12320);

/// A structure of the driver's: numbers throughout, with its version (which has its size in it).
fn empty<T>() -> Box<T> {
    // SAFETY: only the three above are made, for which noughts are fine; each begins with its version.
    unsafe {
        let mut new: Box<T> = Box::new(std::mem::zeroed());
        (&raw mut *new).cast::<u32>().write(size_of::<T>() as u32 | 1 << 16);
        new
    }
}

fn text(from: &str) -> Option<Text> {
    let mut to = [0; 2048];
    let mut n = 0;
    for c in from.encode_utf16() {
        *to[..2047].get_mut(n)? = c;
        n += 1;
    }
    Some(to)
}

/// Why it did not work, with the driver's answer if it gave one.
pub(super) struct Refused(pub(super) String, i32);

impl<T: Into<String>> From<T> for Refused {
    fn from(why: T) -> Refused {
        Refused(why.into(), 0)
    }
}

/// The driver's functions, by their numbers.
pub(super) struct Driver(unsafe extern "C" fn(u32) -> *const c_void);

impl Driver {
    pub(super) fn load() -> Result<Driver, Refused> {
        // SAFETY: the driver's library from Windows' folder, for good; its one export has this signature.
        unsafe {
            let library = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|e| format!("nvapi64.dll: {e}"))?;
            let query = GetProcAddress(library, s!("nvapi_QueryInterface")).ok_or("nvapi64.dll has no nvapi_QueryInterface")?;
            let driver = Driver(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u32) -> *const c_void>(query));
            let begin: unsafe extern "C" fn() -> i32 = driver.get(0x0150_e828)?;
            good(begin(), "NvAPI_Initialize")?;
            Ok(driver)
        }
    }

    /// Function `id`.
    ///
    /// # Safety
    /// `F` is the type of a pointer to it.
    pub(super) unsafe fn get<F: Copy>(&self, id: u32) -> Result<F, Refused> {
        const { assert!(size_of::<F>() == size_of::<*const c_void>()) };
        // SAFETY: the driver's question for its own functions, and the caller's word for the type.
        unsafe {
            let at = (self.0)(id);
            if at.is_null() { Err(format!("the driver has no function {id:#010x}").into()) } else { Ok(std::mem::transmute_copy(&at)) }
        }
    }
}

fn good(answer: i32, what: &str) -> Result<(), Refused> {
    if answer == 0 { Ok(()) } else { Err(Refused(format!("{what}: {answer}"), answer)) }
}

/// How busy the card was in the last moments, in percent: with everything that draws, not only the game.
pub(super) fn busy() -> Option<f32> {
    #[repr(C)]
    struct States {
        version: u32,
        flags: u32,
        /// For the card's parts, the one that draws first: whether there is a number, and the number.
        parts: [[u32; 2]; 8],
    }
    type Ask = unsafe extern "C" fn(Handle, *mut States) -> i32;
    /// (A card of the driver's is a place in memory.)
    static CARD: OnceLock<Option<(Ask, usize)>> = OnceLock::new();
    let card = || -> Result<(Ask, usize), Refused> {
        let driver = Driver::load()?;
        // SAFETY: the driver's functions as its header has them, with room for as many cards as there can be.
        unsafe {
            let cards: unsafe extern "C" fn(*mut [Handle; 64], *mut u32) -> i32 = driver.get(0xe5ac_921f)?;
            let (mut all, mut n) = ([std::ptr::null_mut(); 64], 0);
            good(cards(&mut all, &mut n), "NvAPI_EnumPhysicalGPUs")?;
            if n == 0 { Err("no card of NVIDIA's".into()) } else { Ok((driver.get::<Ask>(0x60de_d2ed)?, all[0] as usize)) }
        }
    };
    let &(ask, of) = CARD.get_or_init(|| card().ok()).as_ref()?;
    let mut states = States { version: size_of::<States>() as u32 | 1 << 16, flags: 0, parts: [[0; 2]; 8] };
    // SAFETY: as above; the structure says its size.
    let answer = unsafe { ask(of as Handle, &mut states) };
    (answer == 0 && states.parts[0][0] & 1 != 0).then_some(states.parts[0][1] as f32)
}

/// A path as the driver knows programs: without the mark (`\\?\`) of one that Windows is to take as it stands.
fn plain(path: &str) -> &str {
    path.strip_prefix(r"\\?\").filter(|rest| rest.as_bytes().get(1) == Some(&b':')).unwrap_or(path)
}

/// Sees to it that this program's profile has [`ENOUGH`], or `exactly` that. The value there was, and the one there is now.
fn set(exactly: Option<u32>) -> Result<(u32, u32), Refused> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut whole = path.to_str().map(plain).and_then(text).ok_or("the program's path is too long for the driver")?;
    let name = path.file_name().and_then(|n| n.to_str()).and_then(text).ok_or("the program's name is too long for the driver")?;
    let driver = Driver::load()?;
    // SAFETY: the driver's functions as its header has them; every pointer is to a value of ours that lives through the call.
    unsafe {
        let open: unsafe extern "C" fn(*mut Handle) -> i32 = driver.get(0x0694_d52e)?;
        let close: unsafe extern "C" fn(Handle) -> i32 = driver.get(0xdad9_cff8)?;
        let mut all: Handle = std::ptr::null_mut();
        good(open(&mut all), "NvAPI_DRS_CreateSession")?;
        let done = in_session(&driver, all, &mut whole, name, exactly);
        close(all);
        done
    }
}

/// # Safety
/// `all` is an open session.
unsafe fn in_session(driver: &Driver, all: Handle, whole: &mut Text, name: Text, exactly: Option<u32>) -> Result<(u32, u32), Refused> {
    // SAFETY: as in `set`.
    unsafe {
        let load: unsafe extern "C" fn(Handle) -> i32 = driver.get(0x375d_bd6b)?;
        let save: unsafe extern "C" fn(Handle) -> i32 = driver.get(0xfcbc_7e14)?;
        let find: unsafe extern "C" fn(Handle, *mut u16, *mut Handle, *mut Program) -> i32 = driver.get(0xeee5_66b2)?;
        let by_name: unsafe extern "C" fn(Handle, *mut u16, *mut Handle) -> i32 = driver.get(0x7e4a_9a0b)?;
        let new_profile: unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32 = driver.get(0xcc17_6068)?;
        let new_program: unsafe extern "C" fn(Handle, Handle, *mut Program) -> i32 = driver.get(0x4347_a9de)?;
        let read: unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32 = driver.get(0x73bf_8338)?;
        let write: unsafe extern "C" fn(Handle, Handle, *mut Setting) -> i32 = driver.get(0x577d_d202)?;
        good(load(all), "NvAPI_DRS_LoadSettings")?;
        let mut profile: Handle = std::ptr::null_mut();
        let found = find(all, whole.as_mut_ptr(), &mut profile, &mut *empty::<Program>());
        let new = found == NO_SUCH_PROGRAM;
        if new {
            let mut ours = text(PROFILE).ok_or("a name")?;
            let there = by_name(all, ours.as_mut_ptr(), &mut profile);
            if there == NO_SUCH_PROFILE {
                let mut made = empty::<Profile>();
                made.name = ours;
                good(new_profile(all, &mut *made, &mut profile), "NvAPI_DRS_CreateProfile")?;
            } else {
                good(there, "NvAPI_DRS_FindProfileByName")?;
            }
            let mut program = empty::<Program>();
            program.name = name;
            good(new_program(all, profile, &mut *program), "NvAPI_DRS_CreateApplication")?;
        } else {
            good(found, "NvAPI_DRS_FindApplicationByName")?;
        }
        let mut setting = empty::<Setting>();
        let before = match read(all, profile, SETTING, &mut *setting) {
            NO_SUCH_SETTING => 0,
            answer => {
                good(answer, "NvAPI_DRS_GetSetting")?;
                setting.value[0]
            }
        };
        // (Said at once: a value that may not be changed was read all the same, and the menu shows it.)
        if exactly.is_none() && !cfg!(test) {
            crate::session::room_for_programs(before);
        }
        tracing::info!("PC renderer: the driver's own files of compiled programs: {}", on_disk(driver, all, profile));
        let now = exactly.unwrap_or_else(|| before.max(ENOUGH));
        if now != before {
            let mut setting = empty::<Setting>();
            (setting.id, setting.value[0]) = (SETTING, now);
            good(write(all, profile, &mut *setting), "NvAPI_DRS_SetSetting")?;
        }
        if new || now != before {
            good(save(all), "NvAPI_DRS_SaveSettings")?;
        }
        Ok((before, now))
    }
}

/// What the driver's settings say about its files, read and never written. (Without them every start compiles everything again, a hundred milliseconds
/// for a program instead of a few, though what Direct3D gave us to keep is there.)
///
/// # Safety
/// `all` is an open session with its settings loaded, `profile` one of its profiles.
unsafe fn on_disk(driver: &Driver, all: Handle, profile: Handle) -> String {
    let read = |id| {
        // SAFETY: as in `set`.
        unsafe {
            let read: unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32 = driver.get(0x73bf_8338).ok()?;
            let mut setting = empty::<Setting>();
            (read(all, profile, id, &mut *setting) == 0).then_some(setting.value[0])
        }
    };
    let on = match read(ON_DISK) {
        Some(0) => {
            tell("notice.driver.no_files");
            "switched OFF, so every start compiles everything again".to_owned()
        }
        Some(1) => "on".to_owned(),
        Some(other) => format!("{other:#x}"),
        None => "nothing set (on)".to_owned(),
    };
    let most = match read(ON_DISK_MIB) {
        Some(u32::MAX) => "no limit".to_owned(),
        Some(mib) => format!("{mib} MiB at the most"),
        None => "the driver's usual size".to_owned(),
    };
    format!("{on}; {most}")
}

/// So much from the next start on, as the player asks.
pub(super) fn keep_room(mib: u32) -> Result<(), String> {
    set(Some(mib << 20)).map(|_| ()).map_err(|Refused(why, _)| why)
}

/// Where the driver keeps its profiles.
fn drs() -> std::path::PathBuf {
    std::env::var_os("ProgramData").map_or_else(|| r"C:\ProgramData".into(), std::path::PathBuf::from).join(r"NVIDIA Corporation\Drs")
}

/// Whether a file is there and Windows does not let this program read it. (Everybody may read the driver's; on some PCs only administrators.)
fn closed(file: &std::path::Path) -> bool {
    std::fs::File::open(file).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Words over the picture on what the driver is set to.
fn tell(key: &'static str) {
    if !cfg!(test) {
        crate::panels::notice(leonida_native_usual::words("notice.driver.title"), leonida_native_usual::words(key));
    }
}

/// Before the device is made: the setting is there from here on. If it cannot be, the game runs all the same, and the log says what to do. (Test
/// programs leave the driver's settings alone.)
pub(super) fn ask_for_room() {
    if cfg!(test) {
        return;
    }
    match set(None) {
        Ok((before, now)) if before == now => tracing::info!("PC renderer: the driver keeps {} MiB for this program's programs", now >> 20),
        Ok((before, now)) => {
            tracing::info!("PC renderer: the driver is to keep {} MiB for this program's programs ({} MiB before); from the next start on for certain", now >> 20, before >> 20);
        }
        // (Then it finds no profile, though there may be a good one, and what it says of one is not so.)
        Err(Refused(why, ADMINISTRATORS_ONLY)) if closed(&drs().join("nvdrsdb0.bin")) => {
            tell("notice.driver.closed");
            tracing::warn!(
                "PC renderer: Windows does not let this program read the driver's profiles ({}), so how much room the driver keeps for its programs is not known \
                 ({why}); started as administrator it can read them",
                drs().display()
            );
        }
        Err(Refused(why, ADMINISTRATORS_ONLY)) => {
            tracing::warn!(
            "PC renderer: the driver should keep more room for this program's programs, and only an administrator may say so ({why}): start it as administrator once, or put \
             {ENOUGH:#010x} into setting {SETTING:#010x} of its profile"
            );
        }
        Err(Refused(why, _)) => tracing::warn!("PC renderer: the driver could not be asked to keep more room for this program's programs: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drivers_structures_say_their_size_and_names_end() {
        assert_eq!((empty::<Profile>().version, empty::<Program>().version, empty::<Setting>().version), (0x1_1014, 0x1_3008, 0x1_3020));
        assert_eq!(text("ab").unwrap()[..3], [97, 98, 0]);
        assert_eq!(text(&"x".repeat(2047)).unwrap()[2045..], [120, 120, 0]);
        assert!(text(&"x".repeat(2048)).is_none());
    }

    #[test]
    fn the_driver_says_what_it_keeps_on_disk() {
        let Ok(driver) = Driver::load() else { return };
        // SAFETY: as in `set`; everything here only reads.
        let said = unsafe {
            let open: unsafe extern "C" fn(*mut Handle) -> i32 = driver.get(0x0694_d52e).ok().unwrap();
            let close: unsafe extern "C" fn(Handle) -> i32 = driver.get(0xdad9_cff8).ok().unwrap();
            let load: unsafe extern "C" fn(Handle) -> i32 = driver.get(0x375d_bd6b).ok().unwrap();
            let everybodys: unsafe extern "C" fn(Handle, *mut Handle) -> i32 = driver.get(0x617b_ff9f).ok().unwrap();
            let (mut all, mut profile): (Handle, Handle) = (std::ptr::null_mut(), std::ptr::null_mut());
            assert_eq!((open(&mut all), load(all), everybodys(all, &mut profile)), (0, 0, 0));
            let said = on_disk(&driver, all, profile);
            close(all);
            said
        };
        println!("{said}");
        assert!(said.contains("; ") && !said.starts_with("0x"), "{said}");
    }

    #[test]
    fn a_file_that_may_not_be_read_is_told_from_one_that_is_not_there() {
        let file = std::env::temp_dir().join(format!("leonida profiles {}.bin", std::process::id()));
        assert!(!closed(&file));
        std::fs::write(&file, b"a profile").unwrap();
        assert!(!closed(&file));
        // (S-1-1-0 is everybody, in every language of Windows.)
        let taken = std::process::Command::new("icacls").arg(&file).args(["/deny", "*S-1-1-0:(RD)"]).output().unwrap();
        let shut = closed(&file);
        std::fs::remove_file(&file).unwrap();
        assert!(taken.status.success() && shut);
    }

    #[test]
    fn the_driver_gets_a_path_as_it_keeps_them() {
        assert_eq!(plain(r"\\?\C:\Games\native\leonida.exe"), r"C:\Games\native\leonida.exe");
        assert_eq!(plain(r"C:\Games\leonida.exe"), r"C:\Games\leonida.exe");
        assert_eq!(plain(r"\\?\UNC\server\share\leonida.exe"), r"\\?\UNC\server\share\leonida.exe");
    }
}
