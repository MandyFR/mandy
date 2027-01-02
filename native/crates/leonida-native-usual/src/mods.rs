//! The player's mods with this engine: the same folders as with the usual one (`apps/leonida/src/mod_files.rs`, `crates/leonida-lua`).
//!
//! - **Files** (`.dll`, `.asi`) are loaded once everything of this engine is in place and nothing of the game has run, so that what they change in the game's
//!   code lies over it, as it does with any program. What a mod changes inside a function this engine does itself is never reached, and that is said in the
//!   log ([`watch`]): the mod is without effect there, and nothing ends for it.
//! - **Lua mods** have all the usual engine gives them: the trainer's pages, the drawing over the picture, keys, the game's memory.
//! - **Loaders beside `leonida.exe`** (`winmm.dll`, and the one that puts its mods' rows into the pause menu) are loaded by their full path, as the game is
//!   another program elsewhere here. `LEONIDA_HOST_NAME` is the name that program goes by meanwhile.
//! - **Where the program is**: mods ask Windows for it to find their files, and those lie beside `leonida.exe`. While they load, that is the answer.
//!   A loader that wants to know where the game is in memory is told (`mod_files::start_the_menu_host`). (origin: NOTICE.md)
//! - **Mods made for a host that loads the game** wait for that call of the host's, which nobody makes here: it is made once for whoever stands in its place
//!   ([`Awaited`]).
//! - Left out, and said: MFG Unlocker and OptiScaler, which stand in for libraries of NVIDIA's that this engine has its own way with. So are the other files beside `leonida.exe` that go by a name of Windows' (`dxgi.dll`,
//!   `version.dll`, `dinput8.dll`...): they act with the usual engine only, and the log names them ([`under_windows_names`]).
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HANDLE, HMODULE};
use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};

use crate::mod_files;
pub(crate) use crate::mod_files::{adds_to_the_pause_menu, fills_the_pause_menu};
use crate::player::mem;

mod tools {
    use std::path::Path;
    include!(concat!(env!("OUT_DIR"), "/tools.rs"));
}

fn off(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v.trim() == "1")
}

/// Loads the mods' files and begins the Lua mods. Where there are files, `rests` is called before them, and what it returns is let go behind them: for what must not be at work
/// while one of them stops all threads to change the game's code.
///
/// # Safety
/// The game's program, of `size` bytes and begun at `entry` as its maker made it, is mapped at `base` for good, with all of this engine's changes, and none
/// of its code has run.
pub unsafe fn begin<R>(base: usize, size: u32, entry: u32, rests: impl FnOnce() -> R) {
    leonida_lua::set_image(base, size as usize);
    leonida_lua::set_memory_host(leonida_lua::MemoryHost { read: mem::read, write: mem::write });
    // (Said with `LEONIDA_NO_MODS`, too: with the usual engine Windows takes them all the same.)
    if let Some(dir) = std::env::var_os("LEONIDA_PROGRAM_DIR") {
        let left = under_windows_names(Path::new(&dir));
        if !left.is_empty() {
            tracing::warn!("mods: beside leonida.exe, under names of Windows', and not loaded by this engine: {}", left.join(", "));
        }
    }
    if off("LEONIDA_NO_MODS") {
        tracing::info!("mods: none are loaded (LEONIDA_NO_MODS)");
    } else {
        files(base, size, entry, rests);
    }
    leonida_lua::start();
}

/// The file of a mod that brings its own keyboard and mouse, if there is one that [`begin`] will load. To ask before this engine's own controls are put
/// in place: the mods come after them here, and such a mod takes places in the game's code which ours have by then.
pub fn with_its_own_controls() -> Option<PathBuf> {
    (!off("LEONIDA_NO_MODS")).then(|| mod_files::dirs().iter().find_map(|dir| its_own_controls(dir)))?
}

/// The one that is known, by its file's name and by what it calls itself in it.
fn its_own_controls(dir: &Path) -> Option<PathBuf> {
    const ITSELF: &[u8] = b"JF PC Native Controls";
    let file = dir.join("native_input.dll");
    let is_it = std::fs::read(&file).is_ok_and(|bytes| bytes.windows(ITSELF.len()).any(|at| at == ITSELF));
    // (With this one setting of its own it only has the phone's screen, and wants the keyboard and mouse of whoever it is loaded by.)
    let only_the_phone = || {
        let set = std::fs::read_to_string(dir.join("native-input").join("native-input.ini")).unwrap_or_default();
        set.lines().filter_map(|line| line.split_once('=')).any(|(name, is)| name.trim().eq_ignore_ascii_case("PhoneOnly") && is.trim() == "1")
    };
    (is_it && !only_the_phone()).then_some(file)
}

/// The files of the mods that were loaded, which may change what the game shows: the name, the length and the date of each.
pub fn files_of_mods() -> &'static [String] {
    MARKS.get().map_or(&[], Vec::as_slice)
}

static MARKS: OnceLock<Vec<String>> = OnceLock::new();

/// A picture was made: the Lua mods have their turn. (One look at a number while there are none.)
pub fn tick() {
    leonida_lua::tick();
}

fn files<R>(base: usize, size: u32, entry: u32, rests: impl FnOnce() -> R) {
    let dirs = mod_files::dirs();
    let beside = std::env::var_os("LEONIDA_PROGRAM_DIR").map(std::path::PathBuf::from);
    let mut loaders = Vec::new();
    if let Some(proxy) = beside.as_ref().map(|dir| dir.join("winmm.dll")).filter(|file| file.is_file()) {
        match tools::identify(&proxy) {
            None => loaders.push(proxy),
            Some(is) => tracing::warn!("mods: {} is {:?}, which works with the usual engine only: it is not loaded", proxy.display(), is.tool),
        }
    }
    let Some(all) = what_is_loaded(beside.as_deref(), &dirs, &loaders, mod_files::fills_the_pause_menu()) else { return };
    let menus = beside.iter().chain(&dirs).map(|dir| dir.join("plugins"));
    let _ = MARKS.set(loaders.iter().cloned().chain(dirs.iter().cloned().chain(menus).flat_map(|dir| files_in(&dir, WITH_CONTENT))).filter_map(|file| marked(&file)).collect());
    // (Before them: one that ends the program as it is loaded is then the last thing the log has.)
    tracing::info!("mods: loading {all}");
    let _rest = rests();
    let before = ours(base);
    let awaited = Awaited::before_the_mods(base);
    let host = crate::host_name::apply();
    // (The name the player gave it goes before.)
    let program = beside.as_ref().map(|dir| dir.join("leonida.exe")).filter(|_| host.shown_as().is_none());
    let shown = program.and_then(|path| crate::host_name::apply_path(&path));
    if let Some(dir) = &beside {
        mod_files::also_look_in(dir);
    }
    for loader in loaders {
        match mod_files::load_library(&loader) {
            Ok(()) => tracing::info!("mods: {} is loaded", loader.display()),
            Err(code) => tracing::warn!("mods: {} does not load (Windows error {code})", loader.display()),
        }
    }
    mod_files::start_the_menu_host(beside.as_deref(), &dirs, base, size as usize);
    // (That loader was given the size as it is.)
    if !mod_files::is_loaded("vise_core.dll") {
        as_its_maker_made_it(base, size, entry);
    }
    mod_files::load_dirs(&dirs, |_| true);
    drop(shown);
    drop(host);
    // (By its own name again: under another one Windows would map the program a second time. And once the header has its maker's numbers.)
    if let Some(awaited) = awaited {
        awaited.comes(base);
    }
    let watches = move || {
        // (Threads they began change it right away.)
        std::thread::sleep(CHANGES_COME);
        watch(base, &before)
    };
    if let Err(e) = std::thread::Builder::new().name("mods' changes".into()).stack_size(256 << 10).spawn(watches) {
        tracing::warn!("mods: what they change in vain is not said: {e}");
    }
}

/// The files in `dir` under a name by which a tool stands in for a library of Windows' beside a program (OptiScaler, ReShade, a loader of `.asi` files),
/// each with what it is where that is known. `winmm.dll` is not among them: [`files`] loads it or says why not.
fn under_windows_names(dir: &Path) -> Vec<String> {
    // (OptiScaler's two files by its own name are no names of Windows'.)
    let names = tools::OPTISCALER_NAMES.into_iter().filter(|name| *name != "winmm.dll" && !name.starts_with("OptiScaler.")).chain(["dinput8.dll"]);
    let there = names.map(|name| (name, dir.join(name))).filter(|(_, file)| file.is_file());
    there.map(|(name, file)| tools::identify(&file).map_or_else(|| name.to_owned(), |is| format!("{name} ({:?})", is.tool))).collect()
}

/// The mods there are, for the log; `None` for none: the loaders beside `leonida.exe`, the one with a menu, and the files of the mods folders `dirs`.
fn what_is_loaded(beside: Option<&Path>, dirs: &[PathBuf], loaders: &[PathBuf], menu: Option<&str>) -> Option<String> {
    let menu = menu.map(|menu| match plugins(beside, dirs).join(", ") {
        none if none.is_empty() => menu.to_owned(),
        plugins => format!("{menu} (its plugins: {plugins})"),
    });
    let names = dirs.iter().flat_map(|dir| mods_in(dir, &["dll", "asi"]));
    let all: Vec<String> = loaders.iter().map(|file| file.display().to_string()).chain(menu).chain(names).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

/// The plugins of the loader with a menu, which loads them itself: the `.asi` files in `plugins` of its folder, and that is no folder with mods. It is started
/// from beside `leonida.exe` where both its files are there, or else from the first of `dirs` that has it (`mod_files::start_the_menu_host`).
fn plugins(beside: Option<&Path>, dirs: &[PathBuf]) -> Vec<String> {
    let is_there = |dir: &&Path| ["vise_core.dll", "xinput1_4.dll"].iter().all(|file| dir.join(file).is_file());
    let home = beside.filter(is_there).map(Path::to_owned).or_else(|| mod_files::menu_hosts(dirs).next());
    home.map_or_else(Vec::new, |home| mods_in(&home.join("plugins"), &["asi"]))
}

/// The names of the files of these `kinds` that lie right in `dir`.
fn mods_in(dir: &Path, kinds: &[&str]) -> Vec<String> {
    files_in(dir, kinds).iter().map(|file| mod_files::file_stem(file)).collect()
}

fn files_in(dir: &Path, kinds: &[&str]) -> Vec<PathBuf> {
    let is_mod = |file: &PathBuf| file.is_file() && kinds.iter().any(|kind| mod_files::has_ext(file, kind));
    let files = std::fs::read_dir(dir).into_iter().flat_map(|files| files.flatten().map(|file| file.path()));
    files.filter(is_mod).collect()
}

/// What a mod is made of but for what it writes itself (its settings, its log).
const WITH_CONTENT: &[&str] = &["dll", "asi", "lua", "rpf", "ytd"];

fn marked(file: &Path) -> Option<String> {
    let is = file.metadata().ok()?;
    let date = is.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some(format!("{} {} {date}", file.display().to_string().to_lowercase(), is.len()))
}

/// The call by which a host loads the game, `LoadLibraryExW`: where the main program has that function's address, what stood there before the mods came, and
/// the program's file as it was called then. A mod made for such a host puts a function of its own there as it is loaded, and begins with the module that
/// comes back from it.
struct Awaited {
    slot: usize,
    was: u64,
    path: Vec<u16>,
}

impl Awaited {
    /// Before any of them is loaded, and while the program goes by its own name: what Windows is asked later may be answered by a mod.
    fn before_the_mods(base: usize) -> Option<Awaited> {
        let slot = slot_of(base, "LoadLibraryExW")?;
        let mut path = vec![0u16; 1 << 15];
        // SAFETY: our own room.
        let n = unsafe { GetModuleFileNameW(std::ptr::null_mut(), path.as_mut_ptr(), path.len() as u32) } as usize;
        // (As long as its room: it was cut short.)
        if n == 0 || n == path.len() {
            return None;
        }
        path.truncate(n + 1);
        Some(Awaited { slot, was: mem::read_u64(slot)?, path })
    }

    /// Makes that call, where another function stands in that place now: whether it was made. The game is the program itself here: Windows gives it back as
    /// it is, and loads nothing.
    fn comes(self, base: usize) -> bool {
        let Some(is) = mem::read_u64(self.slot).filter(|is| *is != self.was) else {
            tracing::debug!("mods: the program's LoadLibraryExW is as it was before them");
            return false;
        };
        if !is_code(is as usize) {
            tracing::warn!("mods: the program's LoadLibraryExW was changed to {is:#x}, where no code is: it is not called");
            return false;
        }
        let who = module_of(is as usize).unwrap_or_else(|| "code of no library".into());
        // SAFETY: code in the place of that function, which has its form, for the program would call it; the path has an end.
        let came = unsafe {
            let load: unsafe extern "system" fn(*const u16, HANDLE, u32) -> HMODULE = std::mem::transmute(is as usize);
            load(self.path.as_ptr(), std::ptr::null_mut(), 0)
        };
        if came as usize == base {
            tracing::info!("mods: {who} holds the program's LoadLibraryExW, by which a host loads the game: it was called once, with the program itself");
        } else {
            tracing::warn!("mods: {who} holds the program's LoadLibraryExW: called with the program itself, it gave back {came:?} instead");
        }
        true
    }
}

/// Whether there is code at an address: memory that is there and may be run.
fn is_code(at: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, VirtualQuery,
    };
    let mut is = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: a question about an address, and our own place for the answer.
    let known = unsafe { VirtualQuery(at as *const _, &mut is, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
    let runs = PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    known && is.State == MEM_COMMIT && is.Protect & runs != 0 && is.Protect & PAGE_GUARD == 0
}

/// Where the program at `base` has the address of a function it asks Windows for, by the function's name.
fn slot_of(base: usize, function: &str) -> Option<usize> {
    let rva = |at: usize| mem::read_u32(at).map(|rva| rva as usize);
    let table = rva(base + rva(base + 0x3c)? + 0x90).filter(|table| *table != 0)?;
    let is_it = |name: u64| {
        // (The highest bit: it is asked for by a number. Else its name is two bytes further on.)
        name >> 63 == 0 && mem::read_vec(base + name as usize + 2, function.len() + 1).is_some_and(|is| is.strip_suffix(&[0]) == Some(function.as_bytes()))
    };
    // A row for each library: where the names are, two words, the library's name, and where the addresses are.
    for row in (base + table..).step_by(20) {
        let (names, slots) = (rva(row)?, rva(row + 16)?);
        if slots == 0 {
            return None;
        }
        // (A library may be asked for without names.)
        if names == 0 {
            continue;
        }
        let names = (0..).step_by(8).map_while(|i| mem::read_u64(base + names + i).filter(|name| *name != 0));
        if let Some(n) = names.into_iter().position(is_it) {
            return Some(base + slots + 8 * n);
        }
    }
    None
}

/// How long the mods' own threads have to change the game's code before it is looked at.
const CHANGES_COME: Duration = Duration::from_secs(3);

/// The header of the game's program in memory says its size and where it begins as its maker made them. Ours is larger, with a part of our own at its end, and
/// begins elsewhere; mods that know the game's build by those two numbers would take it for another. It stays so: some look only once the world is there.
/// (Windows goes by the size it read when it mapped the program, and we by the file's.) `false` where the header is not such a one.
fn as_its_maker_made_it(base: usize, size: u32, entry: u32) -> bool {
    const BEGINS: usize = 0x28;
    const SIZE: usize = 0x50;
    let u32_at = |at: usize| Some(u32::from_le_bytes(mem::read_vec(at, 4)?.try_into().ok()?));
    let place = || {
        let head = base + usize::try_from(u32_at(base + 0x3c)?).ok().filter(|at| *at < 0xf00)?;
        let was = u32_at(head + SIZE)?;
        (u32_at(head)? == u32::from_le_bytes(*b"PE\0\0") && size != 0 && was > size).then_some((head, was))
    };
    let Some((head, was)) = place() else { return false };
    let done = put(head + SIZE, size) && put(head + BEGINS, entry);
    if done {
        tracing::info!("mods: the game's program says it has {size:#x} bytes, as it was made, not {was:#x}");
    }
    done
}

/// Writes a number into the program's header, which is for reading otherwise.
fn put(at: usize, number: u32) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    let mut how = 0;
    // SAFETY: the four bytes were read before; they lie in one page, aligned, and are written whole.
    unsafe {
        if VirtualProtect(at as *const _, 4, PAGE_READWRITE, &mut how) == 0 {
            return false;
        }
        (*(at as *const std::sync::atomic::AtomicU32)).store(number, std::sync::atomic::Ordering::Release);
        VirtualProtect(at as *const _, 4, how, &mut how);
    }
    true
}

/// A function of the game's this engine does itself, with its code as we leave it.
struct Replaced {
    at: usize,
    code: Vec<u8>,
}

fn ours(base: usize) -> Vec<Replaced> {
    let read = |at: usize| {
        let mut image = 0;
        // SAFETY: a question about an address; the answer is an entry of the program's own table, or nothing.
        let entry = unsafe { RtlLookupFunctionEntry(at as u64, &mut image, std::ptr::null_mut()).as_ref() }?;
        let len = (entry.EndAddress.checked_sub(entry.BeginAddress)? as usize).min(1 << 20);
        (image as usize + entry.BeginAddress as usize == at).then(|| mem::read_vec(at, len)).flatten()
    };
    // (A function without an entry in that table is a small one: its beginning, which is our jump, will do.)
    let known = |at: usize| Some(Replaced { at, code: read(at).or_else(|| mem::read_vec(at, 16))? });
    leonida_native_loader::replaced().into_iter().filter(|&at| at >= base).filter_map(known).collect()
}

/// How soon mods are looked after: most change the game within its first seconds, some once the world is there.
const LOOKS: [u64; 6] = [10, 20, 30, 60, 180, 300];

/// Says once of each such function that a mod has changed it, and what comes of that.
fn watch(base: usize, before: &[Replaced]) {
    let mut said = vec![false; before.len()];
    for wait in LOOKS {
        std::thread::sleep(Duration::from_secs(wait));
        for (one, said) in before.iter().zip(&mut said).filter(|(_, said)| !**said) {
            let Some(change) = mem::read_vec(one.at, one.code.len()).and_then(|now| changed(&one.code, &now)) else { continue };
            *said = true;
            let rva = one.at - base;
            let who = leads_to(one.at + change).and_then(module_of).unwrap_or_else(|| "a mod".into());
            if change < 5 {
                tracing::warn!("mods: {who} stands before the game's function at +{rva:#x}, which the native engine does itself: the mod is asked first there");
            } else {
                tracing::warn!("mods: {who} changed the game's function at +{rva:#x} inside, which the native engine does itself: that has no effect with this engine, and has with the usual one");
            }
        }
    }
}

/// Where the first byte is that is another one.
fn changed(was: &[u8], is: &[u8]) -> Option<usize> {
    was.iter().zip(is).position(|(was, is)| was != is)
}

/// Where the jumps from `at` come out, a few of them followed: a mod's hook goes by way of a piece of memory near the game.
fn leads_to(mut at: usize) -> Option<usize> {
    for _ in 0..4 {
        let code = mem::read_vec(at, 14)?;
        let near = |from: usize| i32::from_le_bytes([code[from], code[from + 1], code[from + 2], code[from + 3]]) as isize;
        at = match code[..] {
            [0xE9, ..] => at.wrapping_add(5).wrapping_add_signed(near(1)),
            [0xFF, 0x25, ..] => mem::read_u64(at.wrapping_add(6).wrapping_add_signed(near(2)))? as usize,
            [0x48, 0xB8, ..] => u64::from_le_bytes(code[2..10].try_into().ok()?) as usize,
            _ => return Some(at),
        };
    }
    Some(at)
}

/// The file name of the library with this address in it.
fn module_of(address: usize) -> Option<String> {
    let mut module: HMODULE = std::ptr::null_mut();
    let mut path = [0u16; 520];
    // SAFETY: a question about an address, and our own buffer.
    let n = unsafe {
        let how = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(how, address as *const u16, &mut module) == 0 {
            return None;
        }
        GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize
    };
    Path::new(&String::from_utf16_lossy(&path[..n])).file_name().map(|name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header of a page of ours: the maker's two numbers stand in it.
    #[test]
    fn the_header_has_its_makers_numbers() {
        #[repr(align(4096))]
        struct Page([u8; 4096]);
        let mut page = Box::new(Page([0; 4096]));
        page.0[0x3c] = 0x80;
        page.0[0x80..0x84].copy_from_slice(b"PE\0\0");
        page.0[0xa8..0xac].copy_from_slice(&0x9000u32.to_le_bytes());
        page.0[0xd0..0xd4].copy_from_slice(&0xa000u32.to_le_bytes());
        let base = &raw const *page as usize;
        let numbers = || [0xa8, 0xd0].map(|at| u32::from_le_bytes(mem::read_vec(base + at, 4).unwrap().try_into().unwrap()));
        assert!(!as_its_maker_made_it(base, 0xa000, 0x1000), "it is as large");
        assert!(!as_its_maker_made_it(base + 0x10, 0x8000, 0x1000), "no header");
        assert_eq!(numbers(), [0x9000, 0xa000]);
        assert!(as_its_maker_made_it(base, 0x8000, 0x1000), "a larger one");
        assert_eq!(numbers(), [0x1000, 0x8000]);
    }

    #[test]
    fn a_mods_hook_is_followed_to_its_library() {
        // A jump to a piece of memory nearby, and from there anywhere: into a library of Windows'.
        let to = GetModuleFileNameW as *const () as usize;
        let mut code = vec![0xCC_u8; 64];
        code[0] = 0xE9;
        code[1..5].copy_from_slice(&27_i32.to_le_bytes());
        code[32] = 0xFF;
        code[33] = 0x25;
        code[34..38].copy_from_slice(&0_i32.to_le_bytes());
        code[38..46].copy_from_slice(&to.to_le_bytes());
        let end = leads_to(code.as_ptr() as usize).unwrap();
        assert!(module_of(end).is_some_and(|name| name.to_ascii_lowercase().ends_with(".dll")), "{end:#x}");
        assert_eq!((leads_to(8), module_of(8)), (None, None));
        assert!(tools::identify(Path::new(r"C:\Windows\System32\winmm.dll")).is_none(), "Windows' own is no tool");
        assert_eq!((changed(&[1, 2, 3], &[1, 2, 3]), changed(&[1, 2, 3], &[1, 9, 3])), (None, Some(1)));
    }

    /// A folder beside the program: the tools under a name of Windows' are named, and neither `winmm.dll` nor what Mandy puts there.
    #[test]
    fn a_mod_with_its_own_controls_is_known_by_its_file() {
        let dir = std::env::temp_dir().join(format!("leonida-native-own-controls-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("native-input")).unwrap();
        let (file, set) = (dir.join("native_input.dll"), dir.join("native-input").join("native-input.ini"));
        assert_eq!(its_own_controls(&dir), None);
        std::fs::write(&file, b"MZ another mod by the same name").unwrap();
        assert_eq!(its_own_controls(&dir), None);
        std::fs::write(&file, b"MZ .. JF PC Native Controls ..").unwrap();
        assert_eq!(its_own_controls(&dir), Some(file.clone()), "it has written no settings yet");
        std::fs::write(&set, "# PhoneOnly = 1\nPhoneOnly = 0\n").unwrap();
        assert_eq!(its_own_controls(&dir), Some(file));
        std::fs::write(&set, "MenuKey = F2\r\nPhoneOnly = 1\r\n").unwrap();
        assert_eq!(its_own_controls(&dir), None, "only the phone is its own then");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tools_under_windows_names_are_named() {
        let dir = std::env::temp_dir().join(format!("leonida-native-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["dxgi.dll", "dinput8.dll", "winmm.dll", "OptiScaler.dll", "vcruntime140.dll", "msvcp140.dll", "leonida.exe"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let named = under_windows_names(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(named, ["dxgi.dll", "dinput8.dll"]);
    }

    /// What stands in the slot is called where it is code, and with the program's file; anything else is left alone.
    #[test]
    fn only_code_is_called_in_place_of_the_function() {
        use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

        static CALLED_WITH: AtomicU64 = AtomicU64::new(0);
        extern "system" fn takes_the_slot(path: *const u16, _: usize, _: u32) -> usize {
            // SAFETY: a path as the function gets it.
            CALLED_WITH.store(u64::from(unsafe { *path }), SeqCst);
            7
        }
        static DATA: [u64; 2] = [0xC3; 2];
        let came = |stands: usize| {
            let slot = AtomicU64::new(stands as u64);
            Awaited { slot: slot.as_ptr() as usize, was: 1, path: vec![u16::from(b'x'), 0] }.comes(7)
        };
        assert_eq!([0, DATA.as_ptr() as usize, 0x10, usize::MAX].map(came), [false; 4]);
        assert_eq!(CALLED_WITH.load(SeqCst), 0);
        assert!(came(takes_the_slot as *const () as usize));
        assert_eq!(CALLED_WITH.load(SeqCst), u64::from(b'x'));
        assert!(!came(1), "as it was before the mods");
    }

    /// A table of what a program asks for, made by hand: by number, without names, and by name.
    #[test]
    fn a_functions_place_is_found_by_its_name_alone() {
        let mut image = vec![0u64; 0x100];
        let base = image.as_mut_ptr() as usize;
        let put = |at: usize, bytes: &[u8]| assert!(mem::write(base + at, bytes));
        put(0, b"MZ");
        put(0x3c, &0x40u32.to_le_bytes());
        put(0x40 + 0x90, &0x200u32.to_le_bytes());
        // Each row: the names, two words, the library's name, the addresses.
        for (i, (names, slots)) in [(0u32, 0x500u32), (0x300, 0x520), (0x340, 0x560)].into_iter().enumerate() {
            put(0x200 + 20 * i, &names.to_le_bytes());
            put(0x210 + 20 * i, &slots.to_le_bytes());
        }
        put(0x300, &(1u64 << 63 | 0x400).to_le_bytes());
        put(0x340, &[0x400u64, 0x420, 0x440].map(u64::to_le_bytes).concat());
        put(0x402, b"LoadLibraryExA\0");
        put(0x422, b"LoadLibraryExWide\0");
        put(0x442, b"LoadLibraryExW\0");
        assert_eq!(slot_of(base, "LoadLibraryExW"), Some(base + 0x570));
        assert_eq!((slot_of(base, "LoadLibraryEx"), slot_of(base, "GetProcAddress")), (None, None));
        put(0x40 + 0x90, &0u32.to_le_bytes());
        assert_eq!(slot_of(base, "LoadLibraryExW"), None, "it asks for nothing");
    }

    /// The loader with a menu loads what lies in its folder `plugins` by itself, and its name alone does not say which of them a game had.
    #[test]
    fn the_plugins_of_the_loader_with_a_menu_are_named() {
        const CORE: &str = "vise_core.dll";
        let root = std::env::temp_dir().join(format!("leonida-plugins-are-named-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |name: &str| {
            let file = root.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"").unwrap();
        };
        let (beside, dirs) = (root.join("bin"), [root.join("mods"), root.join("bin/mods")]);
        let said = |menu| what_is_loaded(Some(&beside), &dirs, &[], menu);
        assert_eq!(said(None), None, "no mods, and no folder for them");
        put("mods/b.dll");
        put("mods/a.txt");
        put("mods/vise/plugins/alone.asi");
        assert_eq!(said(None).unwrap(), "b", "its plugins without it are nobody's");
        // Without the folder, and with nothing in it that is loaded, all is as it was.
        put("bin/mods/vise/vise_core.dll");
        assert_eq!(said(Some(CORE)).unwrap(), "vise_core.dll, b");
        put("bin/mods/vise/plugins/locales/fr.json");
        put("bin/mods/vise/plugins/folder.asi/x");
        put("bin/mods/vise/plugins/off.asi.disabled");
        assert_eq!(said(Some(CORE)).unwrap(), "vise_core.dll, b");
        for name in ["VImenu.asi", "Jörg's cars, v1.2.ASI", "ä 日本 (2).asi", "helper.dll"] {
            put(&format!("bin/mods/vise/plugins/{name}"));
        }
        let all = said(Some(CORE)).unwrap();
        let (named, rest) = all.strip_prefix("vise_core.dll (its plugins: ").unwrap().split_once("), ").unwrap();
        assert_eq!(rest, "b");
        for name in ["VImenu", "Jörg's cars, v1.2", "ä 日本 (2)"] {
            assert!(format!(", {named}, ").contains(&format!(", {name}, ")), "{name} in {named}");
        }
        assert_eq!(named.matches(", ").count(), 3, "a library a plugin brings along is none: {named}");
        assert!(!all.contains(['\\', '/']), "names alone: {all}");
        // The folder above comes first, as it is started, and the one beside `leonida.exe` before both, where its two files are.
        put("mods/vise/vise_core.dll");
        assert_eq!(said(Some(CORE)).unwrap(), "vise_core.dll (its plugins: alone), b");
        put("bin/vise_core.dll");
        put("bin/plugins/near.asi");
        assert_eq!(said(Some(CORE)).unwrap(), "vise_core.dll (its plugins: alone), b");
        put("bin/xinput1_4.dll");
        assert_eq!(said(Some(CORE)).unwrap(), "vise_core.dll (its plugins: near), b");
        assert_eq!(what_is_loaded(Some(&beside), &[], &[root.join("winmm.dll")], None).unwrap(), root.join("winmm.dll").display().to_string());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// `name` of a library that is loaded, called with one number (functions that take none pass over it).
    fn ask(library: &str, name: &std::ffi::CStr, with: usize) -> usize {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let library: Vec<u16> = library.encode_utf16().chain([0]).collect();
        // SAFETY: a library of these tests' (`fixtures/waits.rs`), whose functions all have this form.
        unsafe {
            let function = GetProcAddress(GetModuleHandleW(library.as_ptr()), name.as_ptr().cast()).expect("the mod is loaded");
            let function: extern "system" fn(usize) -> usize = std::mem::transmute(function);
            function(with)
        }
    }

    /// This program as the game, with mods that wait for their host to load it (`fixtures/waits.rs`), in a process of its own: they stay in it.
    #[test]
    fn mods_that_wait_for_the_game_to_be_loaded_hear_of_it_once() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

        const HOW: &str = "LEONIDA_TEST_WAITS";
        const MODS: [&str; 2] = ["first.dll", "second.dll"];
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        /// Somebody else's function, there before the mods came.
        extern "system" fn counted(_: *const u16, _: usize, _: u32) -> usize {
            ASKED.fetch_add(1, SeqCst);
            0
        }

        if let Ok(how) = std::env::var(HOW) {
            // SAFETY: the handle of this program.
            let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
            let head = base + mem::read_u32(base + 0x3c).unwrap() as usize;
            let (size, entry) = (mem::read_u32(head + 0x50).unwrap(), mem::read_u32(head + 0x28).unwrap());
            // (Its maker's size is the smaller one, as the game's, and it began elsewhere: that is what they are to see. Windows then does not know the
            // program again by its file alone, only by its name.)
            let (made, entry) = (size - 0x1000, entry + 0x10);
            if how == "quiet" {
                let mods = std::env::var_os("LEONIDA_PROGRAM_DIR").map(|dir| Path::new(&dir).with_file_name("mods")).unwrap();
                mod_files::load_library(&mods.join(MODS[0])).unwrap();
                ask(MODS[0], c"put", counted as *const () as usize);
            }
            files(base, made, entry, || ());
            if how == "quiet" {
                assert_eq!(ASKED.load(SeqCst), 0, "nobody waits, and nothing was changed: nothing is called");
            } else {
                let heard = MODS.map(|name| [c"calls", c"given", c"size"].map(|what| ask(name, what, 0)));
                assert_eq!(heard, [[1, base, made as usize]; 2], "each hears once of the program itself, with its maker's size");
            }
            return;
        }

        let root = std::env::temp_dir().join(format!("leonida-mods-that-wait-{}", std::process::id()));
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let rustc = std::env::var_os("RUSTC").map_or_else(|| Path::new(env!("CARGO")).with_file_name("rustc"), Into::into);
        let made = std::process::Command::new(rustc)
            .args(["--edition=2024", "--crate-type=cdylib", "--target"])
            .arg(if cfg!(target_env = "msvc") { "x86_64-pc-windows-msvc" } else { "x86_64-pc-windows-gnu" })
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/waits.rs"))
            .arg("-o")
            .arg(mods.join(MODS[0]))
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        std::fs::copy(mods.join(MODS[0]), mods.join(MODS[1])).unwrap();
        let runs = ["waits", "elsewhere", "quiet"].map(|how| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "mods::tests::mods_that_wait_for_the_game_to_be_loaded_hear_of_it_once", "--nocapture"])
                .env(HOW, how)
                .env("LEONIDA_PROGRAM_DIR", root.join("bin"))
                .env("LOCALAPPDATA", root.join("local"))
                .env_remove("LEONIDA_HOST_NAME")
                .output()
                .unwrap()
        });
        let _ = std::fs::remove_dir_all(&root);
        for run in runs {
            let said = [run.stdout, run.stderr].map(|text| String::from_utf8_lossy(&text).into_owned()).concat();
            assert!(run.status.success() && said.contains("1 passed"), "{said}");
        }
    }
}
