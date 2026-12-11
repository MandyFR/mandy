//! A console that keeps no memory copy of the title: the crash reporter's
//! dump cannot be written.
//!
//! `MiniDumpWriteDump` fails with `ERROR_NOT_SUPPORTED` and creates nothing,
//! so there is no dump to send anywhere. The rest of `dbghelp.dll` is the
//! host's own (`HostPolicy`), as before; `dbgcore.dll`, which exports the
//! same function, is outside the host policy: a title that imports or loads it is refused.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::ffi::c_void;

use windows_sys::Win32::Foundation::SetLastError;
use crate::{HleModule, hle_export};

const ERROR_NOT_SUPPORTED: u32 = 50;

/// `MiniDumpWriteDump`: FALSE, no file written, one line in the crash log
/// (no address, no content). Never raises and never waits, so the title's
/// handler goes on to its own exit.
pub extern "system" fn MiniDumpWriteDump(
    _process: *mut c_void,
    _process_id: u32,
    _file: *mut c_void,
    _dump_type: u32,
    _exception: *const c_void,
    _user_streams: *const c_void,
    _callback: *const c_void,
) -> i32 {
    leonida_loader::log_note("leonida: the title asked for a memory dump; refused");
    // SAFETY: a plain call.
    unsafe { SetLastError(ERROR_NOT_SUPPORTED) };
    0
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dbghelp",
        dlls: &["dbghelp.dll"],
        exports: vec![hle_export!(MiniDumpWriteDump)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::kernel;
    use crate::registry;
    use std::ffi::CString;
    use windows_sys::Win32::Foundation::GetLastError;

    const SHIM: *const () = MiniDumpWriteDump as *const ();

    #[test]
    fn import_of_the_dump_writer_is_routed_to_the_shim() {
        assert_eq!(registry::lookup("dbghelp.dll", "MiniDumpWriteDump"), Some(SHIM as usize));
        assert_eq!(registry::lookup("DbgHelp.DLL", "MiniDumpWriteDump"), Some(SHIM as usize));
    }

    #[test]
    fn import_from_dbgcore_is_refused() {
        assert!(!crate::HostPolicy::default().allows("dbgcore.dll"));
        assert!(!crate::HostPolicy::default().allows("DbgCore.DLL"));
        assert_eq!(registry::lookup("dbgcore.dll", "MiniDumpWriteDump"), None);
        let resolver = crate::HleResolver::new(crate::HostPolicy::default());
        let symbol = leonida_pe::ImportSymbol::Name {
            hint: 0,
            name: "MiniDumpWriteDump".into(),
        };
        assert!(resolver.classify("dbgcore.dll", &symbol).is_none());
        assert!(resolver.classify("DbgCore.DLL", &symbol).is_none());
    }

    #[test]
    fn load_library_of_dbgcore_is_refused() {
        use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
        let dll = CString::new("dbgcore.dll").unwrap();
        // SAFETY: a plain call.
        unsafe { SetLastError(0) };
        let module = kernel::LoadLibraryA(dll.as_ptr().cast());
        // SAFETY: a plain call.
        assert_eq!(unsafe { GetLastError() }, 126);
        assert!(module.is_null());
        let name = CString::new("MiniDumpWriteDump").unwrap();
        assert!(kernel::GetProcAddress(std::ptr::null_mut(), name.as_ptr().cast()).is_null());
    }

    #[test]
    fn ordinary_dbghelp_functions_stay_with_the_host() {
        assert_eq!(registry::lookup("dbghelp.dll", "SymInitialize"), None);
        assert_eq!(registry::lookup("dbghelp.dll", "StackWalk64"), None);
        assert_eq!(registry::lookup("kernel32.dll", "MiniDumpWriteDump"), None);
    }

    #[test]
    fn get_proc_address_of_the_dump_writer_is_the_shim() {
        let dll = CString::new("dbghelp.dll").unwrap();
        let module = kernel::LoadLibraryA(dll.as_ptr().cast());
        assert!(!module.is_null());
        let name = CString::new("MiniDumpWriteDump").unwrap();
        assert_eq!(kernel::GetProcAddress(module, name.as_ptr().cast()), SHIM as *mut c_void);
        // An ordinary function is the host's, not ours.
        let other = CString::new("SymCleanup").unwrap();
        let found = kernel::GetProcAddress(module, other.as_ptr().cast());
        assert!(!found.is_null());
        assert_ne!(found, SHIM as *mut c_void);
    }

    #[test]
    fn the_dump_writer_fails_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("leonida_dbghelp_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::fs::read_dir(&dir).unwrap().count();
        let done = MiniDumpWriteDump(
            std::ptr::dangling_mut::<c_void>(),
            std::process::id(),
            std::ptr::dangling_mut::<c_void>(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        );
        // SAFETY: a plain call.
        assert_eq!(unsafe { GetLastError() }, ERROR_NOT_SUPPORTED);
        assert_eq!(done, 0);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
