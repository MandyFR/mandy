//! A mod made for a host that loads the game with `LoadLibraryExW` (the tests of `src/mods.rs` build it and load it as one). As it is loaded it puts a
//! function of its own where the main program has that one's address, and waits: what comes back from it is the game. What it was given is asked of it by
//! the functions at the end. With `LEONIDA_TEST_WAITS=quiet` it leaves the program as it is.
use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst};

type Load = unsafe extern "system" fn(*const u16, *mut c_void, u32) -> usize;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> usize;
    fn VirtualProtect(at: *const c_void, len: usize, how: u32, was: *mut u32) -> i32;
}

static SLOT: AtomicUsize = AtomicUsize::new(0);
static REAL: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicU32 = AtomicU32::new(0);
static GIVEN: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicU32 = AtomicU32::new(0);

unsafe fn at<T: Copy>(address: usize) -> T {
    unsafe { (address as *const T).read_unaligned() }
}

/// Where the size stands in the header of what is mapped at `base`.
unsafe fn head(base: usize) -> usize {
    base + unsafe { at::<u32>(base + 0x3c) } as usize
}

unsafe extern "system" fn load(name: *const u16, file: *mut c_void, flags: u32) -> usize {
    let real: Load = unsafe { std::mem::transmute(REAL.load(SeqCst)) };
    let game = unsafe { real(name, file, flags) };
    CALLS.fetch_add(1, SeqCst);
    GIVEN.store(game, SeqCst);
    if game != 0 {
        SIZE.store(unsafe { at(head(game) + 0x50) }, SeqCst);
    }
    game
}

/// Where the main program has the address of `LoadLibraryExW`, by the names of what it asks for.
unsafe fn find() -> Option<usize> {
    unsafe {
        let base = GetModuleHandleW(std::ptr::null());
        let mut row = base + at::<u32>(head(base) + 0x90) as usize;
        loop {
            let [names, _, _, _, slots]: [u32; 5] = at(row);
            if slots == 0 {
                return None;
            }
            for i in (0..).step_by(8) {
                let name: u64 = at(base + names as usize + i);
                if name == 0 {
                    break;
                }
                if name >> 63 == 0
                    && CStr::from_ptr((base + name as usize + 2) as *const _) == c"LoadLibraryExW"
                {
                    return Some(base + slots as usize + i);
                }
            }
            row += 20;
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(_: usize, reason: u32, _: usize) -> i32 {
    if reason == 1 {
        unsafe {
            let slot = find().unwrap_or(0);
            SLOT.store(slot, SeqCst);
            if slot != 0 && !std::env::var("LEONIDA_TEST_WAITS").is_ok_and(|how| how == "quiet") {
                REAL.store(at(slot), SeqCst);
                put(load as *const () as usize);
            }
        }
    }
    1
}

/// Puts a function where the program has that address.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn put(function: usize) {
    let (slot, mut how) = (SLOT.load(SeqCst), 0);
    unsafe {
        VirtualProtect(slot as *const c_void, 8, 4, &mut how);
        (slot as *mut usize).write(function);
        VirtualProtect(slot as *const c_void, 8, how, &mut how);
    }
}

/// Of the waiting: how often it was called, what came back last, and the size that had in its header.
#[unsafe(no_mangle)]
pub extern "system" fn calls() -> usize {
    CALLS.load(SeqCst) as usize
}

#[unsafe(no_mangle)]
pub extern "system" fn given() -> usize {
    GIVEN.load(SeqCst)
}

#[unsafe(no_mangle)]
pub extern "system" fn size() -> usize {
    SIZE.load(SeqCst) as usize
}
