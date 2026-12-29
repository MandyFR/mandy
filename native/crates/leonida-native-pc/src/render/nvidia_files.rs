//! Where NVIDIA's files for DLSS are looked for, which the player has: this program brings none.
//!
//! In this order: the folder `LEONIDA_NATIVE_DLSS_PATH` names; `dlss` beside the program and beside `leonida.exe`, which is one folder above it; beside either; and
//! the folder a fetch of NVIDIA's SDK fills, once every file of that is there (origin: NOTICE.md). NGX gets the folders in the order they are to count.
use std::path::{Path, PathBuf};

pub(super) const NEURAL: &str = "nvngx_dlssnr.dll";
/// DLSS' own.
pub(super) const UPSCALER: &str = "nvngx_dlss.dll";
/// Ray Reconstruction's. (A fetch from before Mandy fetched it lacks it, and still counts.)
pub(super) const RAYS: &str = "nvngx_dlssd.dll";
/// What such a fetch has: only with all of them did it come to its end.
const FETCHED: [&str; 8] =
    ["sl.interposer.dll", "sl.common.dll", "sl.dlss.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", UPSCALER, "nvngx_dlssg.dll"];

/// The folder above this program's, where `leonida.exe` lies.
pub(super) fn above() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.parent()?.to_owned())
}

/// The folders there are, in the order they count.
pub(super) fn folders() -> Vec<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    let home = of("LEONIDA_NATIVE_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("leonida")));
    let programs: Vec<_> = program.into_iter().chain(above()).collect();
    let mut all = there(of("LEONIDA_NATIVE_DLSS_PATH"), &programs, home);
    // (Neural rendering's own folder, if the player has one: [`super::neural`].)
    all.extend(of("LEONIDA_DLSS_NR_DIR").filter(|f| f.is_dir()));
    all
}

/// `programs`: this program's folder and that of `leonida.exe`, which may be the same.
fn there(named: Option<PathBuf>, programs: &[PathBuf], home: Option<PathBuf>) -> Vec<PathBuf> {
    let has = |folder: &PathBuf, file: &str| folder.join(file).is_file();
    let dlss = programs.iter().map(|p| p.join("dlss"));
    let beside = programs.iter().filter(|p| has(p, NEURAL) || has(p, UPSCALER)).cloned();
    let fetched = home.map(|h| h.join("nvidia-sdk").join("Streamline").join("bin").join("x64")).filter(|f| FETCHED.iter().all(|file| has(f, file)));
    let mut all: Vec<PathBuf> = Vec::new();
    for folder in named.into_iter().chain(dlss).chain(beside).chain(fetched).filter(|f| f.is_dir()) {
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    all
}

/// Whether Windows finds the file signed by somebody it trusts, and unchanged since.
pub(crate) fn signed(file: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::WinTrust::*;
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: filled descriptions that live through both calls; the second gives back what the first one opened.
    unsafe {
        let said = WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        said == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(folder: &Path, files: &[&str]) {
        std::fs::create_dir_all(folder).unwrap();
        files.iter().for_each(|f| std::fs::write(folder.join(f), b"x").unwrap());
    }

    #[test]
    fn the_players_folders_count() {
        let root = std::env::temp_dir().join(format!("leonida-native-nvidia-{}", std::process::id()));
        let (program, home) = (root.join("program"), root.join("home"));
        let (dlss, fetched) = (program.join("dlss"), home.join(r"nvidia-sdk\Streamline\bin\x64"));
        let all = || there(None, std::slice::from_ref(&program), Some(home.clone()));
        put(&program, &[]);
        put(&dlss, &["nvngx_dlss.dll"]);
        // Half a fetch is none.
        put(&fetched, &["sl.interposer.dll", "nvngx_dlss.dll"]);
        assert_eq!(all(), [dlss.clone()]);
        put(&fetched, &FETCHED);
        assert_eq!(all(), [dlss.clone(), fetched.clone()]);
        put(&program, &["nvngx_dlss.dll"]);
        assert_eq!(all(), [dlss.clone(), program.clone(), fetched.clone()]);
        assert_eq!(there(Some(dlss.clone()), std::slice::from_ref(&program), None), [dlss.clone(), program.clone()]);
        assert!(!signed(&program.join("nvngx_dlss.dll")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_lies_beside_mandy_counts_for_the_program_in_the_folder_below() {
        let root = std::env::temp_dir().join(format!("leonida-native-nvidia-above-{}", std::process::id()));
        let (mandy, named, home) = (root.join("leonida"), root.join("named"), root.join("moved"));
        let programs = [mandy.join("native"), mandy.clone()];
        let fetched = home.join(r"nvidia-sdk\Streamline\bin\x64");
        put(&programs[0], &[]);
        put(&named, &["nvngx_dlss.dll"]);
        put(&mandy, &["nvngx_dlss.dll"]);
        put(&mandy.join("dlss"), &["nvngx_dlss.dll"]);
        put(&fetched, &FETCHED);
        // (Also where the player names another folder, and an earlier port's own folder is moved.)
        assert_eq!(there(Some(named.clone()), &programs, Some(home)), [named, mandy.join("dlss"), mandy.clone(), fetched]);
        // One folder for both counts once.
        assert_eq!(there(None, &[mandy.clone(), mandy.clone()], None), [mandy.join("dlss"), mandy]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
