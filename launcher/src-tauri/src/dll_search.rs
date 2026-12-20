//! Where the launcher takes its DLLs from: System32, never its own folder.
//!
//! The launcher is often unpacked next to the game, where language patches, mod hosts and unlockers leave their
//! `winmm.dll`, `dxgi.dll`, `d3d12.dll` or `version.dll`. Windows looks in the executable's folder before System32, so
//! such a file was loaded into the launcher, which then crashed. Every DLL the launcher loads by name is a Windows one.
//!
//! Two limits, both on this process only: build.rs links the launcher with `/DEPENDENTLOADFLAG:0x800`, which covers the
//! static imports (loaded before `main`), and [`system32_only`] covers the loads by name made later, by Tauri, WebView2,
//! Direct3D or a driver. A load by full path (WebView2's runtime, a driver's own files) is not touched. Neither limit is
//! inherited: the game started from here keeps Windows' usual search and its mods. That is why `SetDllDirectoryW` is not
//! called: a child process inherits the directory it sets.

use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};

/// The first thing `main` does, before any DLL is loaded by name or any thread started.
pub fn system32_only() {
    // SAFETY: a documented flag, no pointer. If the call fails, the static imports still come from System32.
    if let Err(error) = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } {
        eprintln!("could not limit the DLL search to System32: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};

    use windows::{
        Win32::{
            Foundation::HMODULE,
            System::{
                LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryW},
                SystemInformation::GetSystemDirectoryW,
            },
        },
        core::HSTRING,
    };

    /// Windows DLLs a mod puts beside the game in place of the real one; none is a KnownDLL, so the folder is searched.
    const MOD_NAMES: [&str; 5] = ["winmm.dll", "dxgi.dll", "d3d12.dll", "version.dll", "dinput8.dll"];
    /// The test the copy runs, by its full path in the test binary.
    const CHILD_TEST: &str = "dll_search::tests::loads_by_name_come_from_system32";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn file_of(module: HMODULE) -> PathBuf {
        let mut buffer = [0u16; 1024];
        // SAFETY: the buffer lives through the call, which is given its length.
        let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
        PathBuf::from(String::from_utf16_lossy(&buffer[..length]))
    }

    fn system_folder() -> String {
        let mut buffer = [0u16; 260];
        // SAFETY: as above.
        let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
        String::from_utf16_lossy(&buffer[..length])
    }

    /// The `DependentLoadFlags` field of this executable's load configuration (PE32+: the load configuration is data
    /// directory 10, the optional header's directories start at its offset 112, the field is at offset 78).
    fn dependent_load_flags() -> u32 {
        // SAFETY: the loader mapped this image and checked its headers; every offset read is inside them.
        unsafe {
            let base = GetModuleHandleW(None).unwrap().0.cast::<u8>();
            let read = |offset: usize| base.add(offset).cast::<u32>().read_unaligned() as usize;
            let optional_header = read(0x3c) + 4 + 20;
            let load_config = read(optional_header + 112 + 10 * 8);
            assert_ne!(load_config, 0, "no load configuration");
            assert!(read(load_config) >= 80, "a load configuration without DependentLoadFlags");
            u32::from(base.add(load_config + 78).cast::<u16>().read_unaligned())
        }
    }

    #[test]
    #[cfg(target_env = "msvc")]
    fn static_imports_are_linked_to_load_from_system32() {
        assert_eq!(dependent_load_flags(), LOAD_LIBRARY_SEARCH_SYSTEM32.0);
    }

    #[test]
    fn main_limits_the_search_before_anything_else() {
        let source = include_str!("main.rs");
        let body = source.split_once("\nfn main() {\n").expect("fn main").1;
        let first: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .take(2)
            .collect();
        assert_eq!(first, ["#[cfg(windows)]", "dll_search::system32_only();"]);
    }

    /// A copy of this test binary started from a folder of unloadable mod DLLs: it does not start at all if a static
    /// import is taken from there, and its test fails if a later load by name is.
    #[test]
    #[cfg(target_env = "msvc")]
    fn mod_dlls_beside_the_launcher_are_not_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("launcher-copy.exe");
        let this = std::env::current_exe().unwrap();
        if fs::hard_link(&this, &copy).is_err() {
            fs::copy(&this, &copy).unwrap();
        }
        for name in MOD_NAMES {
            fs::write(folder.path().join(name), b"not a library").unwrap();
        }
        let output = Command::new(&copy)
            .args(["--exact", CHILD_TEST, "--ignored", "--nocapture", "--test-threads=1"])
            .current_dir(folder.path())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{}\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "started by mod_dlls_beside_the_launcher_are_not_loaded, from a folder of mod DLLs"]
    fn loads_by_name_come_from_system32() {
        super::system32_only();
        let system = system_folder();
        for name in MOD_NAMES {
            // SAFETY: a Windows DLL loaded by name, as Direct3D and drivers do; it is never unloaded here.
            let module = unsafe { LoadLibraryW(&HSTRING::from(name)) }.unwrap_or_else(|error| panic!("{name}: {error}"));
            let file = file_of(module);
            assert!(file.parent().unwrap().as_os_str().eq_ignore_ascii_case(&system), "{name}: {}", file.display());
        }
    }
}
