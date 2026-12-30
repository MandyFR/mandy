//! The compatibility DLL asks Windows for the file name of the module that
//! calls it and expects NGX's core (`nvngx.dll`): loaded by us, it would see
//! the module this code is in, `leonida.exe` or, in the Native engine, a
//! library of ours. While one of our calls into it runs ([`scoped`]), on that
//! thread only, its own imports of `GetModuleFileNameW` and `A` answer
//! `nvngx.dll` for that module; every other question goes to Windows as it is. Its imports are put back before it is unloaded
//! ([`Imports`]); where a page of them cannot be protected again, the DLL is
//! left loaded rather than the process stopped.
//!
//! Adapted from skuza-oss/vodka (`dlss/nr/runtime/caller.rs` @ 926b76cb0,
//! GPL-3.0-or-later); who wrote what is in `docs/credits.md`.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HMODULE, SetLastError};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameA, GetModuleFileNameW,
    GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

thread_local! {
    /// The module whose name is answered as `nvngx.dll` on this thread: our
    /// own ([`ours`]), inside [`scoped`]; none outside. (Plain data, no
    /// destructor.)
    static CALLER: Cell<HMODULE> = const { Cell::new(std::ptr::null_mut()) };
}

/// The module this code is in, which is the one the DLL sees calling it: the
/// executable, or the Native engine's library.
fn ours() -> HMODULE {
    let mut module = std::ptr::null_mut();
    let here = ours as *const () as *const u16;
    // SAFETY: an address in our own code, which stays loaded; no reference is taken.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, here, &mut module)
    };
    if found == 0 { std::ptr::null_mut() } else { module }
}

/// Runs `call` (one into the compatibility DLL) with our own module's name
/// answered as `nvngx.dll` on this thread; nests.
pub(super) fn scoped<T>(call: impl FnOnce() -> T) -> T {
    struct Back(HMODULE);
    impl Drop for Back {
        fn drop(&mut self) {
            CALLER.set(self.0);
        }
    }
    let _back = Back(CALLER.replace(ours()));
    call()
}

fn answered(module: HMODULE) -> bool {
    !module.is_null() && CALLER.get() == module
}

/// Writes `nvngx.dll` into `out` (`size` units), as `GetModuleFileName` does,
/// cut short and terminated where it does not fit.
///
/// # Safety
/// `out` has room for `size` units.
unsafe fn write_name<T: From<u8>>(out: *mut T, size: u32) -> u32 {
    const NAME: &[u8] = b"nvngx.dll";
    if out.is_null() || size == 0 {
        // SAFETY: sets this thread's last error only.
        unsafe { SetLastError(ERROR_INSUFFICIENT_BUFFER) };
        return 0;
    }
    let len = NAME.len().min(size as usize - 1);
    for (at, &byte) in NAME[..len].iter().enumerate() {
        // SAFETY: `at` is below `size`.
        unsafe { out.add(at).write(T::from(byte)) };
    }
    // SAFETY: `len` is below `size`.
    unsafe { out.add(len).write(T::from(0)) };
    if len < NAME.len() {
        // SAFETY: as above; Windows gives `size` back when the name was cut.
        unsafe { SetLastError(ERROR_INSUFFICIENT_BUFFER) };
        size
    } else {
        len as u32
    }
}

unsafe extern "system" fn wide(module: HMODULE, out: *mut u16, size: u32) -> u32 {
    // SAFETY: `GetModuleFileNameW`'s own arguments.
    unsafe { if answered(module) { write_name(out, size) } else { GetModuleFileNameW(module, out, size) } }
}

unsafe extern "system" fn narrow(module: HMODULE, out: *mut u8, size: u32) -> u32 {
    // SAFETY: `GetModuleFileNameA`'s own arguments.
    unsafe { if answered(module) { write_name(out, size) } else { GetModuleFileNameA(module, out, size) } }
}

const UNREADABLE: &str = "the compatibility DLL's imports could not be read";
const LOCKED_BACK: &str = "the compatibility DLL's import page could not be protected again";

/// One import slot of the DLL we changed.
struct Slot {
    at: usize,
    windows: usize,
    ours: usize,
}

impl Slot {
    /// `from` to `to` in the slot, and the page's protection back as it was.
    fn exchange(&self, from: usize, to: usize) -> Result<(), &'static str> {
        self.exchange_with(from, to, |flags| {
            let mut before = 0;
            // SAFETY: an aligned slot in the DLL's import address table.
            let done = unsafe { VirtualProtect(self.at as _, size_of::<usize>(), flags, &mut before) };
            (done != 0).then_some(before)
        })
    }

    fn exchange_with(
        &self,
        from: usize,
        to: usize,
        mut protect: impl FnMut(u32) -> Option<u32>,
    ) -> Result<(), &'static str> {
        let before = protect(PAGE_READWRITE).ok_or(UNREADABLE)?;
        let swap = |expected, desired| {
            // SAFETY: the slot is aligned, mapped and writable until its page
            // is protected again; a change of someone else's is left alone.
            unsafe { AtomicUsize::from_ptr(self.at as *mut usize) }
                .compare_exchange(expected, desired, SeqCst, SeqCst)
                .is_ok()
        };
        let swapped = swap(from, to);
        if protect(before).is_some() {
            return if swapped { Ok(()) } else { Err(UNREADABLE) };
        }
        // Still writable: our own change is taken back (never a putting back),
        // and the protection asked for once more.
        if swapped && to == self.ours {
            swap(to, self.windows);
        }
        if protect(before).is_some() {
            return Err(UNREADABLE);
        }
        // The page stays writable: said, and the DLL is then kept loaded
        // ([`Imports::put_back`]).
        tracing::error!("DLSS NR: {LOCKED_BACK}, twice");
        Err(LOCKED_BACK)
    }
}

/// The DLL's import slots we changed. Put back before the DLL is unloaded,
/// a failed open included ([`Imports::put_back`]).
pub(super) struct Imports(Vec<Slot>);

impl Imports {
    /// Each slot back to Windows' function. False where a page of the table
    /// could not be protected again: the DLL must then stay loaded (another
    /// reference to it would keep a writable table mapped).
    pub(super) fn put_back(&mut self) -> bool {
        let mut protected = true;
        for slot in self.0.drain(..).rev() {
            match slot.exchange(slot.ours, slot.windows) {
                Ok(()) => {}
                Err(why) => {
                    tracing::warn!("DLSS NR: an import of the compatibility DLL could not be put back: {why}");
                    protected &= why != LOCKED_BACK;
                }
            }
        }
        protected
    }
}

impl Drop for Imports {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            // Only where the owner did not put them back itself.
            self.put_back();
        }
    }
}

/// Why the imports could not be changed, and whether the DLL must stay
/// loaded for it (a page of its table left writable).
pub(super) struct Failed {
    pub(super) why: &'static str,
    pub(super) keep_loaded: bool,
}

/// `GetModuleFileName`'s two entries, and ours.
fn entries() -> [(&'static std::ffi::CStr, usize); 2] {
    [(c"GetModuleFileNameW", wide as *const () as usize), (c"GetModuleFileNameA", narrow as *const () as usize)]
}

impl Imports {
    /// Points the DLL's `GetModuleFileNameW` and `A` imports at ours.
    ///
    /// # Safety
    /// `module` is a loaded PE32+ DLL, checked, kept loaded until they are
    /// put back. On a failure, what was changed is put back already.
    pub(super) unsafe fn install(module: HMODULE) -> Result<Imports, Failed> {
        let mut imports = Imports(Vec::new());
        // SAFETY: as the caller promises.
        match unsafe { imports.change(module) } {
            Ok(()) => Ok(imports),
            Err(why) => {
                let protected = imports.put_back() && why != LOCKED_BACK;
                Err(Failed { why, keep_loaded: !protected })
            }
        }
    }

    /// # Safety
    /// As [`Imports::install`].
    unsafe fn change(&mut self, module: HMODULE) -> Result<(), &'static str> {
        let mut info = MODULEINFO { lpBaseOfDll: std::ptr::null_mut(), SizeOfImage: 0, EntryPoint: std::ptr::null_mut() };
        // SAFETY: our process, a loaded module and our structure.
        let read = unsafe { GetModuleInformation(GetCurrentProcess(), module, &mut info, size_of::<MODULEINFO>() as u32) };
        if read == 0 || info.lpBaseOfDll != module || info.SizeOfImage < 0x40 {
            return Err(UNREADABLE);
        }
        let base = module.cast::<u8>();
        let size = info.SizeOfImage as usize;
        // Only the headers and the import address table are read, each
        // checked to be inside the image.
        let read_u32 = |at: usize| -> Option<u32> {
            // SAFETY: four bytes inside the mapped image.
            (at + 4 <= size).then(|| unsafe { base.add(at).cast::<u32>().read_unaligned() })
        };
        let nt = read_u32(0x3c).ok_or(UNREADABLE)? as usize;
        // The optional header follows the signature and the file header.
        let optional = nt + 4 + 20;
        const PE: u32 = 0x4550;
        const PE32_PLUS: u32 = 0x20b;
        const IAT: usize = 12;
        if read_u32(nt) != Some(PE) || read_u32(optional).map(|v| v & 0xffff) != Some(PE32_PLUS) {
            return Err(UNREADABLE);
        }
        let directories = read_u32(optional + 108).ok_or(UNREADABLE)? as usize;
        if directories <= IAT {
            return Err(UNREADABLE);
        }
        let entry = optional + 112 + IAT * 8;
        let (start, len) = (read_u32(entry).ok_or(UNREADABLE)? as usize, read_u32(entry + 4).ok_or(UNREADABLE)? as usize);
        let step = size_of::<usize>();
        let end = start + len;
        if start == 0 || end > size || !start.is_multiple_of(step) || !end.is_multiple_of(step) {
            return Err(UNREADABLE);
        }
        // Slots are found by the address they hold, kernel32's, not by name.
        // SAFETY: kernel32 stays loaded for the process.
        let kernel = unsafe { GetModuleHandleW(windows_sys::w!("kernel32.dll")) };
        if kernel.is_null() {
            return Err(UNREADABLE);
        }
        for (name, ours) in entries() {
            // SAFETY: a loaded module and a terminated name.
            let windows = unsafe { GetProcAddress(kernel, name.as_ptr().cast()) }.ok_or(UNREADABLE)? as usize;
            let mut found = false;
            for at in (start..end).step_by(step) {
                // SAFETY: an aligned slot of the table, which the loader filled.
                let slot = unsafe { base.add(at).cast::<usize>() };
                // SAFETY: as above.
                if unsafe { slot.read() } == windows {
                    let slot = Slot { at: slot as usize, windows, ours };
                    let changed = slot.exchange(windows, ours);
                    // Kept to be put back even when its page stayed writable.
                    if changed.is_ok() || changed == Err(LOCKED_BACK) {
                        self.0.push(slot);
                    }
                    changed?;
                    found = true;
                }
            }
            if !found {
                return Err(UNREADABLE);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_answered_on_this_thread_for_the_executable_only_and_nests() {
        // SAFETY: the executable's module and buffers of the sizes given.
        unsafe {
            let exe = GetModuleHandleW(std::ptr::null());
            assert!(!answered(exe));
            scoped(|| {
                assert!(answered(exe));
                assert!(!answered(std::ptr::null_mut()));
                assert!(!answered(GetModuleHandleW(windows_sys::w!("kernel32.dll"))));
                std::thread::spawn(|| assert!(!answered(GetModuleHandleW(std::ptr::null())))).join().unwrap();
                let mut buf = [0u8; 10];
                assert_eq!(scoped(|| narrow(exe, buf.as_mut_ptr(), 10)), 9);
                assert_eq!(&buf, b"nvngx.dll\0");
                let mut buf = [1u16; 5];
                assert_eq!(wide(exe, buf.as_mut_ptr(), 4), 4);
                assert_eq!(buf, [u16::from(b'n'), u16::from(b'v'), u16::from(b'n'), 0, 1]);
            });
            assert!(!answered(exe));
            // Outside: Windows' own answer.
            let mut buf = [0u16; 260];
            let len = wide(exe, buf.as_mut_ptr(), 260) as usize;
            assert!(String::from_utf16_lossy(&buf[..len]).to_ascii_lowercase().ends_with(".exe"));
        }
    }

    #[test]
    fn a_protection_that_cannot_be_put_back_takes_our_change_back_and_never_stops() {
        use windows_sys::Win32::System::Memory::PAGE_READONLY;
        // (held, from, to, after): installing, putting back, and a slot
        // someone else changed meanwhile; the second try of the protection
        // works, or fails too (the page then stays writable, said).
        for second in [true, false] {
            for (held, from, to, after) in [(1, 1, 2, 1), (2, 2, 1, 1), (3, 1, 2, 3)] {
                let value = AtomicUsize::new(held);
                let slot = Slot { at: value.as_ptr() as usize, windows: 1, ours: 2 };
                let mut asked = Vec::new();
                let result = slot.exchange_with(from, to, |flags| {
                    asked.push(flags);
                    match asked.len() {
                        1 => Some(PAGE_READONLY),
                        2 => None,
                        _ => {
                            assert_eq!(value.load(SeqCst), after);
                            second.then_some(PAGE_READWRITE)
                        }
                    }
                });
                assert_eq!(result, Err(if second { UNREADABLE } else { LOCKED_BACK }));
                assert_eq!(asked, [PAGE_READWRITE, PAGE_READONLY, PAGE_READONLY]);
                assert_eq!(value.load(SeqCst), after);
            }
        }
    }

}
