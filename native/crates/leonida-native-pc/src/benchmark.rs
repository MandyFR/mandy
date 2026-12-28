//! The benchmark's library, where its runner starts the game (`LEONIDA_BENCHMARK_DLL`): VIrage v0.7.2's call for a mapped title, as the usual
//! engine has it (`apps/leonida/src/virage.rs`). Nobody else's game has any of it.
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW};

#[repr(C)]
struct TitleInfo {
    struct_size: u32,
    version: u32,
    image_base: *mut c_void,
    image_size: u64,
    exe_path: *const u16,
}

type MappedTitle = unsafe extern "C" fn(*const TitleInfo) -> i32;

/// The library, loaded.
pub struct Benchmark(MappedTitle);

/// The one the runner put into its own folder of this run; nothing where no runner started the game. No other place is taken.
fn asked(library: Option<PathBuf>, run: Option<PathBuf>) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let Some(library) = library.filter(|path| !path.as_os_str().is_empty()) else { return Ok(None) };
    let run = run.ok_or("the benchmark's folder is not named (BENCHMARK_RUN_DIR)")?;
    if !library.is_absolute() || library != run.join("virage.dll") {
        return Err("the benchmark's library is not in the folder of its own run".into());
    }
    Ok(Some((library, run)))
}

/// Loads it, and lets the runner know: it waits for that.
pub fn load() -> Result<Option<Benchmark>, String> {
    let named = |name| std::env::var_os(name).map(PathBuf::from);
    let Some((library, run)) = asked(named("LEONIDA_BENCHMARK_DLL"), named("BENCHMARK_RUN_DIR"))? else { return Ok(None) };
    // SAFETY: a path with an end; the library stays for as long as the process.
    let module = unsafe { LoadLibraryExW(wide(&library).as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
    if module.is_null() {
        return Err(format!("the benchmark's library: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: a module of this process, and a name with an end.
    let entry = unsafe { GetProcAddress(module, c"kelvaroq_on_title_mapped".as_ptr().cast()) }.ok_or("the benchmark's library has no call for a mapped title (v0.7.2 has)")?;
    // SAFETY: what v0.7.2 exports by that name.
    let entry = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, MappedTitle>(entry) };
    std::fs::write(run.join("virage-loaded.txt"), "Loaded by Mandy's native engine, waiting for the mapped title\n").map_err(|e| format!("telling the benchmark's runner: {e}"))?;
    tracing::info!("the benchmark's library is loaded");
    Ok(Some(Benchmark(entry)))
}

impl Benchmark {
    /// The game's program is in place, with all of ours in it, and nothing of it has run. The library looks first at whether the code it changes is
    /// still the game's own, and changes nothing where it is not: then the game does not start, for there would be nothing to measure.
    ///
    /// # Safety
    /// `base` and `size` are the program's of this build, on its first thread.
    pub unsafe fn title_mapped(&self, base: usize, size: usize, program: &Path) -> Result<(), String> {
        let path = wide(program);
        let title = TitleInfo { struct_size: size_of::<TitleInfo>() as u32, version: 1, image_base: base as *mut c_void, image_size: size as u64, exe_path: path.as_ptr() };
        // SAFETY: the library's own call, with all it reads alive until it is back.
        match unsafe { (self.0)(&title) } {
            0 => Ok(()),
            code => Err(format!("the benchmark refused the game's program (code {code})")),
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_library_in_the_folder_of_its_own_run_is_taken() {
        let path = |text: &str| Some(PathBuf::from(text));
        assert_eq!(asked(None, path(r"C:\run")), Ok(None));
        assert_eq!(asked(path(""), None), Ok(None));
        assert_eq!(asked(path(r"C:\run\virage.dll"), path(r"C:\run")), Ok(Some((r"C:\run\virage.dll".into(), r"C:\run".into()))));
        for (library, run) in [(r"C:\run\virage.dll", None), (r"C:\other\virage.dll", path(r"C:\run")), (r"C:\run\else.dll", path(r"C:\run")), (r"run\virage.dll", path("run"))] {
            assert!(asked(path(library), run).is_err(), "{library}");
        }
    }
}
