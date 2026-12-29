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
//! - Left out, and said: MFG Unlocker and OptiScaler, which stand in for libraries of NVIDIA's that this engine has its own way with.
use std::path::Path;
use std::time::Duration;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};

use crate::mod_files;
pub(crate) use crate::mod_files::fills_the_pause_menu;
use crate::player::mem;

mod tools {
    use std::path::Path;
    include!(concat!(env!("OUT_DIR"), "/tools.rs"));
}

fn off(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v.trim() == "1")
}

/// Loads the mods' files and begins the Lua mods.
///
/// # Safety
/// The game's program, of `size` bytes and begun at `entry` as its maker made it, is mapped at `base` for good, with all of this engine's changes, and none
/// of its code has run.
pub unsafe fn begin(base: usize, size: u32, entry: u32) {
    leonida_lua::set_image(base, size as usize);
    leonida_lua::set_memory_host(leonida_lua::MemoryHost { read: mem::read, write: mem::write });
    if off("LEONIDA_NO_MODS") {
        tracing::info!("mods: none are loaded (LEONIDA_NO_MODS)");
    } else {
        files(base, size, entry);
    }
    leonida_lua::start();
}

/// A picture was made: the Lua mods have their turn. (One look at a number while there are none.)
pub fn tick() {
    leonida_lua::tick();
}

fn files(base: usize, size: u32, entry: u32) {
    let dirs = mod_files::dirs();
    let is_mod = |file: &Path| file.is_file() && (mod_files::has_ext(file, "dll") || mod_files::has_ext(file, "asi"));
    let names: Vec<String> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|files| files.flatten().map(|file| file.path()))
        .filter(|file| is_mod(file))
        .map(|file| mod_files::file_stem(&file))
        .collect();
    let beside = std::env::var_os("LEONIDA_PROGRAM_DIR").map(std::path::PathBuf::from);
    let mut loaders = Vec::new();
    if let Some(proxy) = beside.as_ref().map(|dir| dir.join("winmm.dll")).filter(|file| file.is_file()) {
        match tools::identify(&proxy) {
            None => loaders.push(proxy),
            Some(is) => tracing::warn!("mods: {} is {:?}, which works with the usual engine only: it is not loaded", proxy.display(), is.tool),
        }
    }
    let menu = mod_files::fills_the_pause_menu();
    if names.is_empty() && loaders.is_empty() && menu.is_none() {
        return;
    }
    // (Before them: one that ends the program as it is loaded is then the last thing the log has.)
    tracing::info!("mods: loading {}", loaders.iter().map(|file| file.display().to_string()).chain(menu.map(str::to_owned)).chain(names).collect::<Vec<_>>().join(", "));
    let before = ours(base);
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
    let header = if mod_files::is_loaded("vise_core.dll") { None } else { Header::as_its_maker_made_it(base, size, entry) };
    mod_files::load_dirs(&dirs, |_| true);
    drop(shown);
    drop(host);
    let watches = move || {
        // (Threads they began look at it too, right away.)
        std::thread::sleep(HEADER_STAYS);
        drop(header);
        watch(base, &before)
    };
    if let Err(e) = std::thread::Builder::new().name("mods' changes".into()).stack_size(256 << 10).spawn(watches) {
        tracing::warn!("mods: what they change in vain is not said: {e}");
    }
}

/// How long the mods' own threads have to look at the header.
const HEADER_STAYS: Duration = Duration::from_secs(3);

/// In the header of the game's program in memory: its size and where it begins, as its maker made them. Ours is larger, with a part of our own at its end,
/// and begins elsewhere; mods that know the game's build by those two numbers would take it for another. The size is put back when this is dropped: what
/// lies in that part must count as the program's own again.
struct Header {
    size: usize,
    was: u32,
}

impl Header {
    /// `None` where the header is not such a one.
    fn as_its_maker_made_it(base: usize, size: u32, entry: u32) -> Option<Header> {
        const BEGINS: usize = 0x28;
        const SIZE: usize = 0x50;
        let u32_at = |at: usize| Some(u32::from_le_bytes(mem::read_vec(at, 4)?.try_into().ok()?));
        let head = base + usize::try_from(u32_at(base + 0x3c)?).ok().filter(|at| *at < 0xf00)?;
        let was = u32_at(head + SIZE)?;
        if u32_at(head)? != u32::from_le_bytes(*b"PE\0\0") || size == 0 || was <= size {
            return None;
        }
        let header = Header { size: head + SIZE, was };
        (put(header.size, size) && put(head + BEGINS, entry)).then(|| {
            tracing::info!("mods: for {} s the game's program says it has {size:#x} bytes, as it was made, not {was:#x}", HEADER_STAYS.as_secs());
            header
        })
    }
}

impl Drop for Header {
    fn drop(&mut self) {
        put(self.size, self.was);
    }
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

    /// A header of a page of ours: the maker's two numbers stand in it for a while, then the size is ours again.
    #[test]
    fn the_header_has_its_makers_numbers_for_a_while() {
        #[repr(align(4096))]
        struct Page([u8; 4096]);
        let mut page = Box::new(Page([0; 4096]));
        page.0[0x3c] = 0x80;
        page.0[0x80..0x84].copy_from_slice(b"PE\0\0");
        page.0[0xa8..0xac].copy_from_slice(&0x9000u32.to_le_bytes());
        page.0[0xd0..0xd4].copy_from_slice(&0xa000u32.to_le_bytes());
        let base = &raw const *page as usize;
        let numbers = || [0xa8, 0xd0].map(|at| u32::from_le_bytes(mem::read_vec(base + at, 4).unwrap().try_into().unwrap()));
        assert!(Header::as_its_maker_made_it(base, 0xa000, 0x1000).is_none(), "it is as large");
        let header = Header::as_its_maker_made_it(base, 0x8000, 0x1000).expect("a larger one");
        assert_eq!(numbers(), [0x1000, 0x8000]);
        drop(header);
        assert_eq!(numbers(), [0x1000, 0xa000]);
        assert!(Header::as_its_maker_made_it(base + 0x10, 0x8000, 0x1000).is_none(), "no header");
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
}
