//! Native mod DLL/ASI loader and MFG Unlocker loader for `leonida`.
//!
//! - `LEONIDA_MFG_UNLOCKER=1` (or `true`/`on`) or `LEONIDA_MFG_UNLOCKER_DLL=<path>`: enables the
//!   built-in native MFG unlocker (`2x`–`6x` on RTX 40 Ada / RTX 50 Blackwell) and also loads
//!   an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) before the D3D12 device or
//!   Streamline initializes when present (picking Streamline automatically if external proxy +
//!   Streamline files exist on RTX 30/20-series GPUs via `fg_choice`).
//! - Built-in `mods\` loader: loads every `.dll` / `.asi` in `<leonida-root>\mods`, `<exe-dir>\mods`,
//!   and `%LOCALAPPDATA%\leonida\mods` (deduplicated by filename). Set `LEONIDA_NO_MODS=1` to disable.
//!   The `.asi` files beside `ViceHook.dll` are left to ViceHook, which loads them itself,
//!   once it has loaded; if it fails to load, leonida loads them as without it.
//!   Those that go by a system library's name (`dxgi.dll`, `xinput1_4.dll`...) are loaded first of all, the others
//!   once the game is in memory and before it runs.
//! - A `winmm.dll` proxy beside `leonida.exe`: `winmm.dll` is delay-loaded (`build.rs`), so it is
//!   loaded here, first, by its full path, instead of while Windows starts the process (the
//!   log and the run summary say which `winmm.dll` was loaded and from where).
//! - `LEONIDA_HOST_NAME=<file name>` (`host_name`): the main module goes by that name while all of
//!   the above load, for mods that only start in a host program they know.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::mod_files::*;
pub(crate) use crate::mod_files::{adds_to_the_pause_menu, fills_the_pause_menu};

/// Non-system `winmm.dll` proxy loaded beside `leonida.exe` by [`load_winmm`].
static WINMM_PROXY: OnceLock<PathBuf> = OnceLock::new();

/// Whether an external MFG Unlocker DLL was loaded.
#[allow(dead_code)]
pub fn mfg_loaded() -> bool {
    leonida_hle::mfg::external_loaded()
}

/// Whether the player asked for MFG Unlocker: `LEONIDA_MFG_UNLOCKER=1`/`true`/`on`
/// (the environment's, or the settings menu's start option), a DLL path as its
/// value (the launcher's way), or `LEONIDA_MFG_UNLOCKER_DLL`.
fn mfg_asked_by_player() -> bool {
    leonida_hle::mfg::named_dll().is_some() || leonida_hle::mfg::enabled()
}

/// Whether MFG Unlocker is to be loaded: asked for by the player, or found in
/// leonida's own folders on an RTX 20/30 card ([`mfg_choice`]).
fn mfg_asked() -> bool {
    mfg_choice().wanted()
}

/// What is done with MFG Unlocker at this start (`fgtools::unlocker_choice`):
/// the player's word first (`LEONIDA_MFG_UNLOCKER=0` keeps a found unlocker
/// out), then an unlocker found in `bin\mfg`, `mfg` or as `winmm.dll` next to
/// `leonida.exe` (known by its version resource) is used on RTX 20/30 only.
fn mfg_choice() -> crate::fgtools::UnlockerChoice {
    static CHOICE: OnceLock<crate::fgtools::UnlockerChoice> = OnceLock::new();
    *CHOICE.get_or_init(|| {
        let asked = mfg_asked_by_player();
        let off = leonida_hle::mfg::explicitly_off();
        let found = crate::fgtools::found().unlocker.is_some();
        // The card is only looked up when the answer depends on it.
        let arch = if found && !asked && !off { leonida_hle::mfg::arch() } else { leonida_hle::mfg::Arch::Other };
        crate::fgtools::unlocker_choice(found, off, asked, arch)
    })
}

/// Where an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) is
/// looked for, in order: the DLL the player named alone when there is one, the
/// unlocker found by detection alone when it is used that way, else the `mfg`
/// folders, falling back to a `winmm.dll` proxy beside `leonida.exe`.
fn mfg_candidates() -> Vec<PathBuf> {
    if let Some(explicit) = leonida_hle::mfg::named_dll() {
        return vec![explicit];
    }
    if mfg_choice() == crate::fgtools::UnlockerChoice::Auto
        && let Some(found) = &crate::fgtools::found().unlocker
    {
        return vec![found.dll.clone()];
    }
    let mut dirs = Vec::new();
    let mut bin_winmm = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            dirs.push(bin_dir.join("mfg"));
            if let Some(root) = bin_dir.parent() {
                dirs.push(root.join("mfg"));
            }
            bin_winmm = Some(bin_dir.join("winmm.dll"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("leonida").join("mfg"));
        dirs.push(local.join("leonida").join("mfg-unlocker"));
        dirs.push(local.join("darner").join("mfg"));
        // Darner's packaged layout uses `mfg-unlocker\` (not only `mfg\`).
        dirs.push(local.join("darner").join("mfg-unlocker"));
    }
    let mut candidates: Vec<PathBuf> = dirs
        .into_iter()
        .flat_map(|dir| [dir.join("winmm.dll"), dir.join("MFGUnlocker.dll")])
        .collect();
    if let Some(beside) = bin_winmm {
        candidates.push(beside);
    }
    candidates
}

/// What MFG Unlocker needs that is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// Streamline's files (`leonida_hle::slfg::find_runtime`).
    Streamline,
    /// The unlocker's own `winmm.dll`.
    Proxy,
    Both,
}

/// What is done about the frame generation backend at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FgChoice {
    /// The Streamline backend is picked for the unlocker
    /// (`leonida_hle::slfg::prefer`); else the backend is as without it.
    streamline: bool,
    /// What the one warning is of, if there is one.
    warn: Option<Missing>,
}

/// The frame generation backend with MFG Unlocker. The unlocker lets DLSS
/// frame generation through only once Streamline has started; on leonida's own
/// NGX path it refuses every creation (`0xBAD00001`). So with the unlocker
/// asked for (`unlocker`), no backend named by the user (`backend_named`:
/// `LEONIDA_FG_BACKEND` is set), Streamline's files found (`streamline`) and
/// the unlocker's `winmm.dll` found (`proxy`), Streamline is picked. A
/// backend the user named stands; without the unlocker nothing is done.
/// Whatever is missing is warned of once and the backend left as it was.
fn fg_choice(unlocker: bool, backend_named: bool, streamline: bool, proxy: bool) -> FgChoice {
    let leave = |warn| FgChoice { streamline: false, warn };
    if !unlocker {
        return leave(None);
    }
    if backend_named {
        // Streamline's own start says what it misses.
        return leave((!proxy).then_some(Missing::Proxy));
    }
    match (streamline, proxy) {
        (true, true) => FgChoice { streamline: true, warn: None },
        (false, true) => leave(Some(Missing::Streamline)),
        (true, false) => leave(Some(Missing::Proxy)),
        (false, false) => leave(Some(Missing::Both)),
    }
}

fn folders(paths: &[PathBuf]) -> String {
    let shown: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    if shown.is_empty() { "no folder".to_owned() } else { shown.join(", ") }
}

/// The one warning of [`fg_choice`]: each file missing, where it was looked
/// for and what follows, then what to do on a line of its own. `streamline` is what
/// `leonida_hle::slfg::find_runtime` missed, `proxy` every path tried for the
/// unlocker's `winmm.dll`.
fn fg_warning(missing: Missing, streamline: Option<&leonida_hle::slfg::MissingFile>, proxy: &[PathBuf]) -> String {
    let mut lines = Vec::new();
    if matches!(missing, Missing::Proxy | Missing::Both) {
        lines.push(format!(
            "MFG Unlocker: its winmm.dll was not found (looked for: {}), so it is not loaded",
            folders(proxy)
        ));
        lines.push("put it in the mfg folder beside leonida.exe, or set LEONIDA_MFG_UNLOCKER_DLL to the file".to_owned());
    }
    if matches!(missing, Missing::Streamline | Missing::Both) {
        let nowhere: &[PathBuf] = &[];
        let (file, searched) = streamline.map_or(("sl.interposer.dll", nowhere), |m| (m.file, m.searched.as_slice()));
        lines.push(format!(
            "MFG Unlocker: Streamline's {file} was not found (looked in: {}), so frame generation stays on the ngx \
             backend, where the unlocker refuses DLSS frame generation",
            folders(searched)
        ));
        lines.push(
            "put sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll and sl.pcl.dll in the streamline \
             folder beside leonida.exe, or set LEONIDA_STREAMLINE_DIR to their folder"
                .to_owned(),
        );
    }
    lines.join("\n  ")
}

fn should_use_builtin_unlocker(has_dll: bool, explicit_dll: bool, arch: leonida_hle::mfg::Arch) -> bool {
    !has_dll && !explicit_dll && arch != leonida_hle::mfg::Arch::AmpereTuring
}

/// Loads MFG Unlocker before D3D12 / Streamline initialization when
/// requested, and picks the frame generation backend it works with
/// ([`fg_choice`]).
pub fn load_mfg() {
    if !mfg_asked() {
        return;
    }
    let explicit_dll = leonida_hle::mfg::named_dll().is_some();
    if mfg_choice() == crate::fgtools::UnlockerChoice::Auto
        && let Some(found) = &crate::fgtools::found().unlocker
    {
        tracing::info!(
            path = %found.dll.display(),
            version = found.version.as_deref().unwrap_or("?"),
            "MFG Unlocker found in leonida's folder on an RTX 20/30 card: used as with LEONIDA_MFG_UNLOCKER=1 (LEONIDA_MFG_UNLOCKER=0 keeps it out)"
        );
    }
    let searched = mfg_candidates();
    let dll = searched.iter().find(|p| p.is_file()).cloned();
    let beside_proxy = (!explicit_dll).then(|| WINMM_PROXY.get().cloned()).flatten();
    let arch = leonida_hle::mfg::arch();
    if should_use_builtin_unlocker(dll.is_some() || beside_proxy.is_some(), explicit_dll, arch) {
        tracing::info!(
            ?arch,
            "LEONIDA_MFG_UNLOCKER=1: built-in native MFG unlocker active (no external mfg\\winmm.dll needed on RTX 40/50)"
        );
        return;
    }
    let backend_named = std::env::var_os("LEONIDA_FG_BACKEND").is_some_and(|v| !v.to_string_lossy().trim().is_empty());
    let streamline = leonida_hle::slfg::find_runtime();
    let has_proxy = dll.is_some() || beside_proxy.is_some();
    let choice = fg_choice(true, backend_named, streamline.is_ok(), has_proxy);
    if let Some(missing) = choice.warn {
        tracing::warn!("{}", fg_warning(missing, streamline.as_ref().err(), &searched));
    }
    let already_loaded_beside = beside_proxy.as_ref().is_some_and(|proxy| {
        dll.as_ref().is_none_or(|d| {
            d.to_string_lossy()
                .eq_ignore_ascii_case(&proxy.to_string_lossy())
        })
    });
    if already_loaded_beside
        && let Some(proxy) = beside_proxy
    {
        leonida_hle::mfg::set_external_loaded(true);
        if choice.streamline
            && let Ok(dir) = &streamline
        {
            leonida_hle::slfg::prefer();
            SL_FOR_UNLOCKER.store(true, std::sync::atomic::Ordering::Release);
            tracing::info!(
                streamline = %dir.display(),
                "frame generation: Streamline backend picked for MFG Unlocker (LEONIDA_FG_BACKEND is not set)"
            );
        }
        tracing::info!(
            path = %proxy.display(),
            "MFG Unlocker active via winmm.dll proxy already loaded beside leonida.exe (Backspace opens its menu)"
        );
        eprintln!("MFG Unlocker active ({}). Backspace opens its menu.", proxy.display());
        warn_ampere_external_unlocker_dlss();
        return;
    }
    let Some(dll) = dll else { return };
    if streamline.is_err() && !backend_named {
        tracing::warn!(
            path = %dll.display(),
            "MFG Unlocker DLL not loaded because Streamline runtime is missing (avoids 0xBAD00001 on NGX)"
        );
        return;
    }
    match load_library(&dll) {
        Ok(()) => {
            leonida_hle::mfg::set_external_loaded(true);
            if choice.streamline
                && let Ok(dir) = &streamline
            {
                leonida_hle::slfg::prefer();
                SL_FOR_UNLOCKER.store(true, std::sync::atomic::Ordering::Release);
                tracing::info!(
                    streamline = %dir.display(),
                    "frame generation: Streamline backend picked for MFG Unlocker (LEONIDA_FG_BACKEND is not set)"
                );
            }
            tracing::info!(path = %dll.display(), "MFG Unlocker loaded (Backspace opens its menu)");
            eprintln!("MFG Unlocker loaded ({}). Backspace opens its menu.", dll.display());
            warn_ampere_external_unlocker_dlss();
        }
        Err(code) => {
            tracing::warn!(path = %dll.display(), error = code, "MFG Unlocker failed to load");
            eprintln!("MFG Unlocker did not load (Windows error {code}): running without it.");
        }
    }
}

/// [`load_mfg`] picked the Streamline backend for MFG Unlocker.
static SL_FOR_UNLOCKER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `LEONIDA_FG_BACKEND` when it names a backend (the environment's, or the
/// settings menu's start option).
fn named_backend() -> Option<String> {
    std::env::var("LEONIDA_FG_BACKEND").ok().filter(|v| !v.trim().is_empty())
}

/// Where the frame generation backend of this start comes from (`for_card`:
/// `leonida_hle::slfg::pick` took Streamline).
fn backend_choice(named: bool, for_optiscaler: bool, for_unlocker: bool, for_card: bool) -> crate::fgtools::BackendChoice {
    use crate::fgtools::BackendChoice;
    if named {
        BackendChoice::Named
    } else if for_optiscaler {
        BackendChoice::ForOptiScaler
    } else if for_unlocker {
        BackendChoice::ForUnlocker
    } else if for_card {
        BackendChoice::ForCard
    } else {
        BackendChoice::Default
    }
}

/// OptiScaler next to `leonida.exe`, and the unlocker on a card where it does
/// not start by itself: what `fgtools::plan` says is logged, the Streamline
/// backend picked where OptiScaler stands in for DLSS-G, leonida's frame
/// generation held off where OptiScaler generates by itself and
/// `LEONIDA_FRAME_GENERATION` does not ask for it, the menu's frame
/// generation status given OptiScaler's sentence, and one line says what was
/// found and what was chosen. Call after [`load_mfg`], before the host device
/// is made.
fn note_fg_tools() {
    let found = crate::fgtools::found();
    let unlocker = leonida_hle::mfg::external_loaded();
    let choice = mfg_choice();
    let backend = named_backend();
    let mut plan = crate::fgtools::Plan::default();
    if found.optiscaler.is_some() || unlocker {
        if let Some(opti) = &found.optiscaler {
            tracing::info!(
                path = %opti.dll.display(),
                version = opti.version.as_deref().unwrap_or("?"),
                ini = opti.ini.is_some(),
                "OptiScaler found next to leonida.exe (not part of leonida; docs/frame-generation.md)"
            );
            // Its own swap chain proxy and XeFG route stay as they are: the
            // native XeSS frame generation steps aside (said when asked for).
            leonida_gpu::xefg::optiscaler_found();
        }
        let streamline = leonida_hle::slfg::find_runtime();
        plan = crate::fgtools::plan(
            found.optiscaler.as_ref().map(|o| o.ini.as_ref()),
            crate::fgtools::Run {
                unlocker,
                arch: leonida_hle::mfg::arch(),
                backend: backend.as_deref(),
                streamline: streamline.as_ref().map(|_| ()),
                fg_explicit: crate::fgtools::fg_asked_by_env(std::env::var_os(crate::fgtools::FG_VAR).as_deref()),
            },
        );
        for (level, line) in &plan.lines {
            match level {
                crate::fgtools::Level::Info => tracing::info!("{line}"),
                crate::fgtools::Level::Warn => tracing::warn!("{line}"),
            }
        }
        if plan.streamline {
            leonida_hle::slfg::prefer();
        }
        if plan.hold_fg {
            leonida_gpu::dlssfg::hold_for_optiscaler();
        }
        if crate::fgtools::optiscaler_generates(found) {
            leonida_hle::settings::recommend::set_optiscaler_generates();
        }
        if let Some(note) = plan.note.clone() {
            leonida_hle::mfg::set_optiscaler(note);
        }
    }
    // Nothing named and no tool's pick: Streamline on an RTX 40/50 that has it.
    let picked = leonida_hle::slfg::pick(backend.is_some(), found.optiscaler.is_some());
    if let Some(line) = leonida_hle::slfg::line(picked) {
        if picked == leonida_hle::slfg::Choice::Streamline {
            tracing::info!("{line}");
        } else {
            tracing::warn!("{line}");
        }
        println!("mods           {line}");
    }
    if found.unlocker.is_none() && found.optiscaler.is_none() && !unlocker {
        // A stock folder: nothing found, nothing changed, nothing to say.
        return;
    }
    let arch = leonida_hle::mfg::arch();
    let backend_from = backend_choice(
        backend.is_some(),
        plan.streamline,
        SL_FOR_UNLOCKER.load(std::sync::atomic::Ordering::Acquire),
        picked == leonida_hle::slfg::Choice::Streamline,
    );
    let line = crate::fgtools::summary(found, arch, choice, backend_from, backend.as_deref());
    tracing::info!("{line}");
    println!("mods           {line}");
}

/// `leonida fg-tools [--json]`: what a start with this environment would find
/// and choose, without loading anything (the launcher reads the JSON).
pub fn fg_tools_report(json: bool) -> anyhow::Result<()> {
    let found = crate::fgtools::found();
    let choice = mfg_choice();
    let arch = leonida_hle::mfg::arch();
    let backend = named_backend();
    let streamline = leonida_hle::slfg::find_runtime();
    let explicit_dll = leonida_hle::mfg::named_dll().is_some();
    let has_dll = choice.wanted() && mfg_candidates().iter().any(|p| p.is_file());
    // The external unlocker is loaded where the built-in one does not stand in (RTX 40/50 without a DLL).
    let external = has_dll && !should_use_builtin_unlocker(has_dll, explicit_dll, arch);
    let mut plan = crate::fgtools::plan(
        found.optiscaler.as_ref().map(|o| o.ini.as_ref()),
        crate::fgtools::Run {
            unlocker: external,
            arch,
            backend: backend.as_deref(),
            streamline: streamline.as_ref().map(|_| ()),
            fg_explicit: crate::fgtools::fg_asked_by_env(std::env::var_os(crate::fgtools::FG_VAR).as_deref()),
        },
    );
    let for_unlocker = fg_choice(external, backend.is_some(), streamline.is_ok(), has_dll).streamline;
    let picked = if plan.streamline || for_unlocker {
        leonida_hle::slfg::Choice::AsBefore
    } else {
        leonida_hle::slfg::choose(leonida_hle::slfg::facts(backend.is_some(), found.optiscaler.is_some()))
    };
    let for_card = picked == leonida_hle::slfg::Choice::Streamline;
    if let Some(line) = leonida_hle::slfg::line(picked) {
        let level = if for_card { crate::fgtools::Level::Info } else { crate::fgtools::Level::Warn };
        plan.lines.push((level, line));
    }
    let backend_from = backend_choice(backend.is_some(), plan.streamline, for_unlocker, for_card);
    if json {
        println!("{}", crate::fgtools::report_json(found, arch, choice, backend_from, backend.as_deref(), &plan));
    } else {
        println!("{}", crate::fgtools::summary(found, arch, choice, backend_from, backend.as_deref()));
        for (level, line) in &plan.lines {
            let tag = if *level == crate::fgtools::Level::Warn { "warning" } else { "note" };
            println!("  {tag}: {line}");
        }
    }
    Ok(())
}

/// External MFG Unlocker detours NGX; on Ampere/Turing that often breaks leonida's
/// direct DLSS SuperSampling init (`0xBAD00004`) while Streamline FG still works
/// (#818, #1080). Ada/Blackwell use the built-in unlocker path above and skip this.
fn warn_ampere_external_unlocker_dlss() {
    if !matches!(leonida_hle::mfg::arch(), leonida_hle::mfg::Arch::AmpereTuring) {
        return;
    }
    tracing::warn!(
        "MFG Unlocker (external): on RTX 20/30 the unlocker's NGX detours often make leonida's DLSS \
         upscaler fail with 0xBAD00004; Streamline frame generation still works. For DLSS \
         SuperSampling without that error, unset LEONIDA_MFG_UNLOCKER or remove the unlocker DLL \
         (see #818 / #1080)."
    );
}

/// Loads `.dll` and `.asi` mods from `<leonida-root>\mods`, `<exe-dir>\mods`, and
/// `%LOCALAPPDATA%\leonida\mods` ([`load_folders`]): those that `now` says.
fn load_mods(now: impl Fn(&Path) -> bool) {
    if std::env::var("LEONIDA_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    load_dirs(&dirs(), now);
}

/// Loads the mods that change the game, once it is in memory with every change of leonida's own and before any of its
/// code runs, as the native engine does: one that looks for the game's code as it loads finds it, and what it writes
/// there stays. They are shown the same name of the program as the ones before ([`load_all`]).
/// (`size` bytes at `base`: the title.)
pub fn load_after_the_title(base: usize, size: usize) {
    let host = crate::host_name::apply();
    if !std::env::var("LEONIDA_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        // (Beside `leonida.exe` Windows has loaded it with the program, as a rule. It is asked all the same: nobody else would say that it did not.)
        start_the_menu_host(program_folder().as_deref(), &dirs(), base, size);
    }
    load_mods(|path| !stands_in(path));
    drop(host);
}

/// Loads MFG Unlocker, `winmm.dll` (a proxy beside `leonida.exe`, else Windows'
/// own), and the files of `mods\` that go by a system library's name, in that order
/// (the other mods: [`load_after_the_title`]). `host` (from `host_name::apply`,
/// called before anything else that can load a mod) is dropped, and the main
/// module's real name back, when they are loaded.
pub fn load_all(host: crate::host_name::Guard) {
    load_mfg();
    note_fg_tools();
    load_winmm(host.shown_as());
    load_mods(stands_in);
    drop(host);
}

/// Loads (or finds) `winmm.dll` and says which one it is: the proxy beside
/// `leonida.exe`, loaded by its full path, or Windows' own. Skips loading if
/// an external MFG Unlocker already loaded.
#[cfg(windows)]
fn load_winmm(host_name: Option<&str>) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, LoadLibraryW};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    if leonida_hle::mfg::external_loaded() {
        let name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated name.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if !module.is_null() {
            let mut path = [0u16; 520];
            // SAFETY: our own buffer and its length.
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            let path = String::from_utf16_lossy(&path[..n as usize]);
            let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
            tracing::info!(path = %path, host = %host, "winmm.dll already loaded by MFG Unlocker");
            println!("mods           winmm.dll: {path} (MFG Unlocker, already loaded); program {host} while it loaded");
        } else {
            tracing::debug!("mods: skipping load_winmm (external MFG Unlocker already active)");
        }
        return;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("winmm.dll")))
        .filter(|p| p.is_file());
    let name = wide("winmm.dll".as_ref());
    // SAFETY: NUL-terminated name.
    let mut module = unsafe { GetModuleHandleW(name.as_ptr()) };
    let already = !module.is_null();
    if module.is_null() {
        let target = beside.as_ref().map_or(name.clone(), |p| wide(p.as_os_str()));
        // SAFETY: NUL-terminated path or name.
        module = unsafe { LoadLibraryW(target.as_ptr()) };
    }
    if module.is_null() {
        tracing::warn!("winmm.dll did not load");
        eprintln!("mods: winmm.dll did not load.");
        return;
    }
    let mut path = [0u16; 520];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(&path[..n as usize]);
    let mut system = [0u16; 260];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    let system = String::from_utf16_lossy(&system[..n as usize]).to_ascii_lowercase();
    let is_system = path.to_ascii_lowercase().starts_with(&system);
    if !is_system {
        let _ = WINMM_PROXY.set(PathBuf::from(&path));
    }
    let kind = if is_system { "Windows' own" } else { "proxy beside leonida" };
    let when = if already { "already loaded at startup" } else { "loaded now" };
    let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
    tracing::info!(path = %path, kind, when, host = %host, "winmm.dll");
    println!("mods           winmm.dll: {path} ({kind}, {when}); program {host} while it loaded");
    if !is_system && !mfg_asked() {
        let is_unlocker = crate::fgtools::identify(Path::new(&path))
            .is_some_and(|i| i.tool == crate::fgtools::Tool::MfgUnlocker);
        if is_unlocker {
            tracing::warn!(
                choice = mfg_choice().word(),
                "this winmm.dll is MFG Unlocker: Windows loads it under that name even though it is not used for frame generation here; move it to the mfg folder to keep it out of the process"
            );
        } else {
            tracing::info!(
                "if this winmm.dll is MFG Unlocker, enable F1 -> Frames -> MFG Unlocker (or LEONIDA_MFG_UNLOCKER=1) and place Streamline DLLs in bin\\streamline\\"
            );
        }
    }
    if is_system && beside.is_some() {
        tracing::warn!("a winmm.dll beside leonida.exe exists, but Windows' own is the one loaded");
        println!("mods           winmm.dll beside leonida.exe NOT in use: Windows' own was loaded first");
    }
}

#[cfg(not(windows))]
fn load_winmm(_host_name: Option<&str>) {}

#[cfg(test)]
mod load_folders_tests {
    use super::*;

    fn folder(dir: &str, files: &[&str]) -> Vec<PathBuf> {
        files.iter().map(|f| Path::new(dir).join(f)).collect()
    }

    /// Runs [`load_folders`] with a stand-in loader that fails with error 126
    /// for the file names in `failing`: the paths it was asked to load, in
    /// order, and the events.
    fn run(folders: Vec<Vec<PathBuf>>, failing: &[&str]) -> (Vec<PathBuf>, Vec<ModEvent>) {
        run_in(folders.into_iter().map(|files| (files, Vec::new())).collect(), failing)
    }

    /// [`run`], with the player's list for each folder.
    fn run_in(folders: Vec<(Vec<PathBuf>, Vec<String>)>, failing: &[&str]) -> (Vec<PathBuf>, Vec<ModEvent>) {
        let mut asked = Vec::new();
        let mut events = Vec::new();
        load_folders(
            folders,
            |path| {
                asked.push(path.to_path_buf());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if failing.iter().any(|f| f.eq_ignore_ascii_case(&name)) { Err(126) } else { Ok(()) }
            },
            |event| events.push(event),
        );
        (asked, events)
    }

    fn loaded(path: &str) -> ModEvent {
        ModEvent::Loaded(PathBuf::from(path))
    }

    fn left(asi: &str, host: &str) -> ModEvent {
        ModEvent::LeftToHost { asi: PathBuf::from(asi), host: PathBuf::from(host) }
    }

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn asi_beside_a_loaded_vicehook_are_left_to_it_whatever_their_name_sorts_as() {
        // Kerosene.asi sorts before ViceHook.dll (it failed with 126); ViceMenu.asi,
        // which ships with ViceHook, sorts after it (it was loaded twice).
        let mods = folder(r"C:\Leonida\mods", &["ViceMenu.asi", "ViceHook.dll", "Kerosene.asi"]);
        let (asked, events) = run(vec![mods], &[]);
        assert_eq!(asked, paths(&[r"C:\Leonida\mods\ViceHook.dll"]));
        assert_eq!(
            events,
            [
                loaded(r"C:\Leonida\mods\ViceHook.dll"),
                left(r"C:\Leonida\mods\Kerosene.asi", r"C:\Leonida\mods\ViceHook.dll"),
                left(r"C:\Leonida\mods\ViceMenu.asi", r"C:\Leonida\mods\ViceHook.dll"),
            ]
        );
    }

    #[test]
    fn the_players_list_decides_within_a_folder_and_what_it_leaves_out_comes_after() {
        let files = || folder("mods", &["a.dll", "b.asi", "C.dll", "d.dll", "dxgi.dll"]);
        let list = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let names = |order: Vec<String>| {
            let (asked, _) = run_in(vec![(files(), order)], &[]);
            asked.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(Vec::new()), ["C.dll", "a.dll", "b.asi", "d.dll", "dxgi.dll"], "by name, as ever");
        assert_eq!(names(list(&["d.dll", "gone.dll", "c.dll"])), ["dxgi.dll", "d.dll", "C.dll", "a.dll", "b.asi"]);
        // What a host loads still waits for it, wherever the list has it.
        let hosted = folder("mods", &["ViceHook.dll", "a.asi", "b.dll"]);
        let (asked, events) = run_in(vec![(hosted, list(&["a.asi", "b.dll", "vicehook.dll"]))], &[]);
        assert_eq!(asked, folder("mods", &["b.dll", "ViceHook.dll"]));
        assert!(matches!(events.last(), Some(ModEvent::LeftToHost { .. })));
    }

    #[test]
    fn a_list_is_read_as_a_player_writes_it() {
        let dir = std::env::temp_dir().join(format!("leonida-mods-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(order_of(&dir).is_empty());
        std::fs::write(dir.join("mods-order.txt"), "\u{feff}# mine\r\n\r\n  B.DLL \r\na.asi").unwrap();
        let read = order_of(&dir);
        std::fs::write(dir.join("mods-order.txt"), "a.dll\n".repeat(20_000)).unwrap();
        let long = order_of(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read, ["b.dll", "a.asi"]);
        assert!(long.is_empty());
    }

    #[test]
    fn when_vicehook_fails_to_load_leonida_loads_the_asi_itself_as_before() {
        // ViceHook.dll missing a dependency (126): nothing will load its folder's
        // .asi, so leonida tries each, after the host, as it did without a host.
        let mods = folder(r"C:\Leonida\mods", &["ViceMenu.asi", "ViceHook.dll", "Trainer.asi"]);
        let (asked, events) = run(vec![mods], &["ViceHook.dll"]);
        assert_eq!(
            asked,
            paths(&[r"C:\Leonida\mods\ViceHook.dll", r"C:\Leonida\mods\Trainer.asi", r"C:\Leonida\mods\ViceMenu.asi"])
        );
        assert_eq!(
            events,
            [
                ModEvent::Failed(PathBuf::from(r"C:\Leonida\mods\ViceHook.dll"), 126),
                loaded(r"C:\Leonida\mods\Trainer.asi"),
                loaded(r"C:\Leonida\mods\ViceMenu.asi"),
            ]
        );
    }

    #[test]
    fn the_dlls_of_a_host_folder_still_load_in_name_order() {
        let mods = folder(r"C:\Leonida\mods", &["zeta.dll", "Kerosene.asi", "ViceHook.dll", "alpha.dll"]);
        let (asked, _) = run(vec![mods], &[]);
        // Byte order, as before: upper case sorts before lower case.
        assert_eq!(
            asked,
            paths(&[r"C:\Leonida\mods\ViceHook.dll", r"C:\Leonida\mods\alpha.dll", r"C:\Leonida\mods\zeta.dll"])
        );
    }

    #[test]
    fn the_host_is_found_whatever_its_case() {
        let mods = folder(r"C:\Leonida\mods", &["vicehook.DLL", "Kerosene.ASI"]);
        let (_, events) = run(vec![mods], &[]);
        assert_eq!(
            events,
            [loaded(r"C:\Leonida\mods\vicehook.DLL"), left(r"C:\Leonida\mods\Kerosene.ASI", r"C:\Leonida\mods\vicehook.DLL")]
        );
    }

    /// What Windows or a program finds by its name is there from the first; what changes the game waits for it.
    #[test]
    fn only_a_system_library_s_name_comes_before_the_game() {
        for early in ["winmm.dll", "XInput1_4.dll", "dxgi.dll", "version.dll", "MFGUnlocker.dll"] {
            assert!(stands_in(&Path::new(r"C:\Leonida\mods").join(early)), "{early}");
        }
        for late in ["ViceHook.dll", "Trainer.asi", "winmm.asi", "x3GPS.dll", "dxgi-overlay.dll", "local_achievements.dll"] {
            assert!(!stands_in(&Path::new(r"C:\Leonida\mods").join(late)), "{late}");
        }
    }

    /// The mods' turn is after the last change of leonida's own to the title, and before its first thread.
    #[test]
    fn mods_are_loaded_between_the_last_change_and_the_title_s_first_thread() {
        let run = include_str!("run.rs");
        let turn = run.find("crate::mods::load_after_the_title(").unwrap();
        assert!(run.find("leonida_hle::vehicle::install(").unwrap() < turn);
        assert!(run.find("crate::virage::title_mapped(").unwrap() < turn);
        assert!(turn < run.find("spawn_main(").unwrap());
        assert!(run.find("if !execute {").unwrap() < turn, "a look at the file alone has no mods");
    }

    /// The loader with a menu is started from a folder of its own in a mods folder, the first that has its library.
    #[test]
    fn the_menu_host_is_found_in_its_folder_of_the_mods_folders() {
        let root = std::env::temp_dir().join(format!("leonida-menu-host-{}", std::process::id()));
        let dirs = ["none", "empty", "one", "two"].map(|name| root.join(name));
        std::fs::create_dir_all(dirs[1].join("vise")).unwrap();
        for dir in &dirs[2..] {
            std::fs::create_dir_all(dir.join("vise")).unwrap();
            std::fs::write(dir.join("vise").join("vise_core.dll"), b"core").unwrap();
        }
        let found: Vec<_> = crate::mod_files::menu_hosts(&dirs).collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [dirs[2].join("vise"), dirs[3].join("vise")]);
    }

    #[test]
    #[cfg(windows)]
    fn a_library_that_is_loaded_is_found_where_it_lies() {
        let there = crate::mod_files::folder_of_loaded("kernel32.dll").unwrap();
        assert!(there.join("kernel32.dll").is_file());
        assert_eq!(crate::mod_files::folder_of_loaded("leonida-no-such-library.dll"), None);
    }

    /// The title's menu is all a mod loader's, or a mod has rows in it beside ours: each is known by its file where it is loaded, and nowhere else.
    /// (Asked in processes of their own: the folders and the switch are variables.)
    #[test]
    fn who_else_is_in_the_pause_menu_is_known_by_the_file() {
        const ASKED: &str = "LEONIDA_TEST_MENU_MOD";
        if std::env::var_os(ASKED).is_some() {
            println!("the menu is {}'s, with rows of {}", fills_the_pause_menu().unwrap_or("nobody"), adds_to_the_pause_menu().unwrap_or("nobody"));
            return;
        }
        let root = std::env::temp_dir().join(format!("leonida-menu-mod-{}", std::process::id()));
        let cases = [
            ("mods/bbc_mods.dll", "0", "the menu is nobody's, with rows of bbc_mods.dll"),
            ("bin/mods/bbc_mods.dll", "0", "the menu is nobody's, with rows of bbc_mods.dll"),
            ("local/leonida/mods/BBC_Mods.dll", "0", "the menu is nobody's, with rows of bbc_mods.dll"),
            ("bin/bbc_mods.dll", "0", "the menu is nobody's, with rows of bbc_mods.dll"),
            ("mods/vise/vise_core.dll", "0", "the menu is vise_core.dll's, with rows of nobody"),
            // Another mod, one that is switched off, and none are to be loaded.
            ("mods/trainer.dll", "0", "the menu is nobody's, with rows of nobody"),
            ("mods/bbc_mods.dll.disabled", "0", "the menu is nobody's, with rows of nobody"),
            ("mods/bbc_mods.dll", "1", "the menu is nobody's, with rows of nobody"),
            ("bin/bbc_mods.dll", "1", "the menu is nobody's, with rows of nobody"),
        ];
        let said = cases.map(|(file, no_mods, _)| {
            let file = root.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, b"a mod").unwrap();
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "mods::load_folders_tests::who_else_is_in_the_pause_menu_is_known_by_the_file", "--nocapture"])
                .env(ASKED, "1")
                .env("LEONIDA_PROGRAM_DIR", root.join("bin"))
                .env("LOCALAPPDATA", root.join("local"))
                .env("LEONIDA_NO_MODS", no_mods)
                .output()
                .unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            String::from_utf8_lossy(&run.stdout).into_owned()
        });
        for ((file, no_mods, who), said) in cases.into_iter().zip(said) {
            assert!(said.contains(who), "{file}, LEONIDA_NO_MODS={no_mods}: {said}");
        }
    }

    #[test]
    fn without_a_host_every_dll_and_asi_is_loaded_as_before() {
        let mods = folder(r"C:\Leonida\mods", &["worldsmith.dll", "Trainer.asi"]);
        let (asked, events) = run(vec![mods], &["worldsmith.dll"]);
        assert_eq!(asked, paths(&[r"C:\Leonida\mods\Trainer.asi", r"C:\Leonida\mods\worldsmith.dll"]));
        assert_eq!(
            events,
            [loaded(r"C:\Leonida\mods\Trainer.asi"), ModEvent::Failed(PathBuf::from(r"C:\Leonida\mods\worldsmith.dll"), 126)]
        );
    }

    #[test]
    fn a_host_leaves_only_the_asi_of_its_own_folder() {
        // ViceHook loads the .asi beside it, not those of the other mods folders.
        let root = folder(r"C:\Leonida\mods", &["ViceHook.dll", "Kerosene.asi", "helper.dll"]);
        let local = folder(r"C:\Users\me\AppData\Local\leonida\mods", &["Other.asi"]);
        let (_, events) = run(vec![root, local], &[]);
        assert_eq!(
            events,
            [
                loaded(r"C:\Leonida\mods\ViceHook.dll"),
                loaded(r"C:\Leonida\mods\helper.dll"),
                left(r"C:\Leonida\mods\Kerosene.asi", r"C:\Leonida\mods\ViceHook.dll"),
                loaded(r"C:\Users\me\AppData\Local\leonida\mods\Other.asi"),
            ]
        );
    }

    #[test]
    fn a_duplicate_host_leonida_skips_does_not_leave_its_folders_asi() {
        // The second ViceHook.dll is skipped as a duplicate, so it loads nothing:
        // the .asi beside it is loaded by leonida.
        let root = folder(r"C:\Leonida\mods", &["ViceHook.dll"]);
        let bin = folder(r"C:\Leonida\bin\mods", &["ViceHook.dll", "Plugin.asi"]);
        let (_, events) = run(vec![root, bin], &[]);
        assert_eq!(events, [loaded(r"C:\Leonida\mods\ViceHook.dll"), loaded(r"C:\Leonida\bin\mods\Plugin.asi")]);
    }

    #[test]
    fn a_file_name_seen_in_an_earlier_folder_is_skipped() {
        let root = folder(r"C:\Leonida\mods", &["ViceHook.dll", "Kerosene.asi"]);
        let local = folder(r"C:\Users\me\AppData\Local\leonida\mods", &["kerosene.asi", "worldsmith.dll"]);
        let (_, events) = run(vec![root, local], &[]);
        assert_eq!(
            events,
            [
                loaded(r"C:\Leonida\mods\ViceHook.dll"),
                left(r"C:\Leonida\mods\Kerosene.asi", r"C:\Leonida\mods\ViceHook.dll"),
                loaded(r"C:\Users\me\AppData\Local\leonida\mods\worldsmith.dll"),
            ]
        );
    }
}

#[cfg(test)]
mod fg_choice_tests {
    use super::*;

    const LEFT: FgChoice = FgChoice { streamline: false, warn: None };

    #[test]
    fn without_the_unlocker_nothing_is_picked_or_warned_of() {
        for backend_named in [false, true] {
            for streamline in [false, true] {
                for proxy in [false, true] {
                    assert_eq!(
                        fg_choice(false, backend_named, streamline, proxy),
                        LEFT,
                        "backend named {backend_named}, Streamline {streamline}, proxy {proxy}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_backend_the_user_named_is_never_replaced() {
        for streamline in [false, true] {
            assert_eq!(fg_choice(true, true, streamline, true), LEFT, "Streamline {streamline}");
            assert_eq!(
                fg_choice(true, true, streamline, false),
                FgChoice { streamline: false, warn: Some(Missing::Proxy) },
                "Streamline {streamline}"
            );
        }
    }

    #[test]
    fn streamline_is_picked_with_the_unlocker_when_both_are_found() {
        assert_eq!(fg_choice(true, false, true, true), FgChoice { streamline: true, warn: None });
    }

    #[test]
    fn what_is_missing_is_warned_of_and_the_backend_left() {
        assert_eq!(fg_choice(true, false, false, true), FgChoice { streamline: false, warn: Some(Missing::Streamline) });
        assert_eq!(fg_choice(true, false, true, false), FgChoice { streamline: false, warn: Some(Missing::Proxy) });
        assert_eq!(fg_choice(true, false, false, false), FgChoice { streamline: false, warn: Some(Missing::Both) });
    }

    #[test]
    fn streamline_is_picked_in_one_combination_of_sixteen() {
        let mut picked = 0;
        for bits in 0..16u32 {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let choice = fg_choice(on(0), on(1), on(2), on(3));
            // Never both a pick and a warning.
            assert!(!(choice.streamline && choice.warn.is_some()), "{bits:04b}");
            picked += u32::from(choice.streamline);
        }
        assert_eq!(picked, 1);
    }

    fn missed(file: &'static str, searched: &[&str]) -> leonida_hle::slfg::MissingFile {
        leonida_hle::slfg::MissingFile { file, searched: searched.iter().map(PathBuf::from).collect() }
    }

    #[test]
    fn the_warning_names_the_missing_streamline_file_and_its_folders() {
        let streamline = missed("sl.interposer.dll", &[r"C:\leonida\bin\streamline", r"C:\leonida\bin\dlss"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains("Streamline's sl.interposer.dll was not found"), "{text}");
        assert!(text.contains(r"C:\leonida\bin\streamline, C:\leonida\bin\dlss"), "{text}");
        assert!(text.contains("LEONIDA_STREAMLINE_DIR"), "{text}");
        assert!(!text.contains("winmm.dll"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_names_a_missing_plugin_in_the_folder_found() {
        let streamline = missed("sl.dlss_g.dll", &[r"D:\sl"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains(r"Streamline's sl.dlss_g.dll was not found (looked in: D:\sl)"), "{text}");
    }

    #[test]
    fn the_warning_names_the_missing_proxy_and_where_it_was_looked_for() {
        let proxy = [PathBuf::from(r"C:\leonida\bin\mfg\winmm.dll"), PathBuf::from(r"C:\leonida\mfg\winmm.dll")];
        let text = fg_warning(Missing::Proxy, None, &proxy);
        assert!(text.contains(r"looked for: C:\leonida\bin\mfg\winmm.dll, C:\leonida\mfg\winmm.dll"), "{text}");
        assert!(text.contains("LEONIDA_MFG_UNLOCKER_DLL"), "{text}");
        assert!(!text.contains("Streamline"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_of_both_says_each_and_what_to_do_on_indented_lines() {
        let streamline = missed("sl.interposer.dll", &[r"C:\leonida\bin\streamline"]);
        let proxy = [PathBuf::from(r"C:\leonida\bin\mfg\winmm.dll")];
        let text = fg_warning(Missing::Both, Some(&streamline), &proxy);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[0].contains("winmm.dll") && lines[2].contains("Streamline's sl.interposer.dll"), "{text}");
        assert!(!lines[0].starts_with(' ') && lines[1..].iter().all(|l| l.starts_with("  ")), "{text}");
    }

    #[test]
    fn a_named_backend_is_said_before_any_pick() {
        use crate::fgtools::BackendChoice;
        for opti in [false, true] {
            for unlocker in [false, true] {
                assert_eq!(backend_choice(true, opti, unlocker, true), BackendChoice::Named, "{opti} {unlocker}");
            }
        }
        assert_eq!(backend_choice(false, true, true, true), BackendChoice::ForOptiScaler);
        assert_eq!(backend_choice(false, false, true, true), BackendChoice::ForUnlocker);
        assert_eq!(backend_choice(false, false, false, true), BackendChoice::ForCard);
        assert_eq!(backend_choice(false, false, false, false), BackendChoice::Default);
    }

    #[test]
    fn builtin_short_circuit_respects_explicit_dll_and_ampere_turing() {
        use leonida_hle::mfg::Arch;
        assert!(should_use_builtin_unlocker(false, false, Arch::Ada));
        assert!(should_use_builtin_unlocker(false, false, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(false, false, Arch::AmpereTuring));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Ada));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(true, false, Arch::Ada));
    }

    #[test]
    fn mfg_candidates_falls_back_to_winmm_beside_exe() {
        if std::env::var_os("LEONIDA_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let cands = mfg_candidates();
        if let Ok(exe) = std::env::current_exe()
            && let Some(bin_dir) = exe.parent()
        {
            assert_eq!(cands.last(), Some(&bin_dir.join("winmm.dll")));
        }
    }
}
