//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from
//! another install on this PC (Mandy 1.5, VODKA, older folders).
//!
//! The graphics preset by VRAM is decided here ([`recommended_preset`]) but
//! applied by the frontend, which owns the launcher config and settings.ini.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::{config::Config, process::command};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

/// A short value for the Mesuré / Attendu columns: an English template the interface translates (its
/// `{name}` parts filled from `vars` after translation), so numbers stay numbers in every language.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub text: &'static str,
    pub vars: std::collections::BTreeMap<&'static str, String>,
}

/// A [`Fact`] without values (`fact("On", [])`) or with them (`fact("{gb} GB", [("gb", "8".into())])`).
fn fact<const N: usize>(text: &'static str, vars: [(&'static str, String); N]) -> Fact {
    Fact { text, vars: vars.into_iter().collect() }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    /// Label of the button that fixes it, when it can be fixed from here.
    pub fix: Option<&'static str>,
    /// The fix asks for administrator rights (one UAC prompt).
    pub admin: bool,
    /// The fix takes effect after a restart of Windows.
    pub reboot: bool,
    /// What was read on this PC, when it could be read.
    pub measured: Option<Fact>,
    /// What the check wants.
    pub expected: Option<Fact>,
}

impl Check {
    fn new(id: &'static str, title: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { id, title, status, detail: detail.into(), fix: None, admin: false, reboot: false, measured: None, expected: None }
    }
    fn facts(mut self, measured: Option<Fact>, expected: Fact) -> Self {
        self.measured = measured;
        self.expected = Some(expected);
        self
    }
    fn fix(mut self, label: &'static str, admin: bool, reboot: bool) -> Self {
        if self.status != Status::Ok {
            self.fix = Some(label);
            self.admin = admin;
            self.reboot = reboot;
        }
        self
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GB: Series S up to 10 GB, textures two levels down up to 6 GB,
/// Series X from 11 GB (suggested, never forced on a saved config: the Setup
/// tab applies it on request). The interface's copy is `recommendedPreset` in
/// launcher/src/lib/state/setup.svelte.ts.
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 7.0 {
        Some(("series-s", "2 levels down"))
    } else if vram_gb < 11.0 {
        Some(("series-s", "default"))
    } else {
        Some(("series-x", "default"))
    }
}

/// The console profile a new config starts with on a card with `vram_bytes`
/// of its own memory: the recommended one, Series S when the memory is unknown.
pub fn initial_console(vram_bytes: Option<usize>) -> &'static str {
    vram_bytes
        .and_then(|bytes| recommended_preset(bytes as f64 / (1u64 << 30) as f64))
        .map_or("series-s", |(console, _)| console)
}

// ---------------------------------------------------------------------------
// Small Windows readers, through the tools every Windows has (reg, tasklist).
// ---------------------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The data of value `name` under `key` as `reg query` prints it.
pub(crate) fn reg_value(key: &str, name: &str) -> Option<String> {
    let text = run("reg.exe", &["query", key, "/v", name])?;
    parse_reg_value(&text, name)
}

fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(name)?;
        let rest = rest.trim_start();
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_owned())
    })
}

fn dword(data: &str) -> Option<u32> {
    u32::from_str_radix(data.trim().trim_start_matches("0x"), 16).ok()
}

/// Lower-case image names of the running processes.
#[cfg(windows)]
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
}

#[cfg(target_os = "linux")]
fn processes() -> Vec<String> {
    crate::linux::read_running_comms()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn processes() -> Vec<String> {
    Vec::new()
}

/// Runs `script` in an elevated PowerShell (one UAC prompt) and waits for it.
fn elevated_powershell(script: &str) -> Result<()> {
    let inner = script.replace('\'', "''");
    let outer = format!(
        "$p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-Command','{inner}'; exit $p.ExitCode"
    );
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &outer])
        .status()
        .context("Starting PowerShell")?;
    if !status.success() {
        bail!("The change was not made (administrator approval canceled or failed).");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Hardware facts
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub(crate) struct Facts {
    pub(crate) gpu: String,
    vendor: u32,
    pub(crate) vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Human-readable driver string on Linux (e.g. "Mesa 26.3.2" or "575.51.02").
    driver_label: Option<String>,
    /// Whether Vulkan hardware ray tracing extensions are advertised (Linux).
    has_rt: Option<bool>,
    /// Hardware (non-software) adapters.
    adapters: usize,
    pub(crate) ram_gb: f64,
}

#[cfg(windows)]
pub(crate) fn facts() -> Facts {
    use windows::Win32::{
        Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory6, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE},
        System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    };
    use windows::core::Interface;
    let mut facts = Facts::default();
    // SAFETY: plain DXGI queries; the descriptors are filled by DXGI.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut adapters: Vec<IDXGIAdapter1> = Vec::new();
            if let Ok(f6) = factory.cast::<IDXGIFactory6>() {
                let mut i = 0;
                while let Ok(a) = f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
                    adapters.push(a);
                    i += 1;
                }
            } else {
                let mut i = 0;
                while let Ok(a) = factory.EnumAdapters1(i) {
                    adapters.push(a);
                    i += 1;
                }
            }
            let hardware: Vec<_> = adapters
                .into_iter()
                .filter_map(|a| a.GetDesc1().ok().map(|d| (a, d)))
                .filter(|(_, d)| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                // Real GPUs only: virtual display adapters (Parsec, remote
                // desktop) have no video memory and are no choice for a game.
                .filter(|(_, d)| d.DedicatedVideoMemory > 0 || matches!(d.VendorId, 0x10de | 0x1002 | 0x8086))
                .collect();
            facts.adapters = hardware.len();
            if let Some((adapter, desc)) = hardware.first() {
                facts.gpu = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned();
                facts.vendor = desc.VendorId;
                facts.vram_gb = desc.DedicatedVideoMemory as f64 / (1u64 << 30) as f64;
                if desc.VendorId == 0x10de
                    && let Ok(umd) = adapter.CheckInterfaceSupport(&IDXGIDevice::IID)
                {
                    facts.nvidia_driver = Some(nvidia_version(umd as u64));
                }
            }
        }
        let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            facts.ram_gb = memory.ullTotalPhys as f64 / (1u64 << 30) as f64;
        }
    }
    facts
}

#[cfg(target_os = "linux")]
pub(crate) fn facts() -> Facts {
    let mut facts = Facts::default();
    let gpus = crate::linux::detect_gpus();
    facts.adapters = gpus.len();
    if let Some(primary) = gpus.into_iter().next() {
        facts.gpu = primary.name;
        facts.vendor = primary.vendor;
        facts.vram_gb = primary.vram_bytes.unwrap_or(0) as f64 / (1u64 << 30) as f64;
        if primary.vendor == 0x10de {
            facts.nvidia_driver = primary.driver.as_deref().and_then(crate::linux::parse_nvidia_driver_tuple);
        }
        facts.driver_label = primary.driver;
        facts.has_rt = primary.has_rt;
    }
    let swap = crate::linux::read_swap_info();
    if swap.ram_bytes > 0 {
        facts.ram_gb = swap.ram_bytes as f64 / (1u64 << 30) as f64;
    }
    facts
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn facts() -> Facts {
    Facts::default()
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
pub(crate) fn nvidia_version(umd: u64) -> (u32, u32) {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    let joined = (c % 10) * 10000 + d;
    (joined / 100, joined % 100)
}

/// The oldest NVIDIA driver the Setup tab is happy with.
const MIN_NVIDIA_DRIVER: (u32, u32) = (572, 16);

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const GPU_PREFS_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Fixed sizes: the maxima of all the files, added up, in MB.
    Custom(u64),
}

fn parse_pagefile(data: &str) -> Pagefile {
    let entries: Vec<&str> = data.split("\\0").map(str::trim).filter(|e| !e.is_empty()).collect();
    if entries.is_empty() {
        return Pagefile::None;
    }
    let mut total = 0;
    for entry in entries {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        if entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0) {
            return Pagefile::Managed;
        }
        total += *sizes.last().unwrap_or(&0);
    }
    Pagefile::Custom(total)
}

/// RAM and page file together, in GB, that a run needs: a running game commits about 48 GB in all on a
/// measured test PC (31 GB of RAM, the rest in its page file), and past Windows' commit limit allocations
/// fail and the title stops. The precompile itself commits far less (about 6 GB with 16 processes).
const COMMIT_NEEDED_GB: u64 = 52;
/// The least page file asked for even with a lot of RAM: Windows and drivers expect one.
const PAGEFILE_FLOOR_MB: u64 = 4096;

/// The page file's maximum, in MB, that a custom setting needs with `ram_gb` of RAM: what RAM lacks of
/// [`COMMIT_NEEDED_GB`], and at least [`PAGEFILE_FLOOR_MB`].
fn pagefile_wanted_mb(ram_gb: f64) -> u64 {
    let ram_mb = (ram_gb.max(0.0) * 1024.0) as u64;
    (COMMIT_NEEDED_GB * 1024).saturating_sub(ram_mb).max(PAGEFILE_FLOOR_MB)
}

fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    let state = reg_value(MEMORY_KEY, "PagingFiles").map(|d| parse_pagefile(&d));
    let wanted_mb = pagefile_wanted_mb(facts.ram_gb);
    let expected = fact("System managed or {gb} GB", [("gb", wanted_mb.div_ceil(1024).to_string())]);
    let measured = match &state {
        Some(Pagefile::Managed) => Some(fact("System managed", [])),
        Some(Pagefile::Custom(mb)) => Some(fact("Up to {gb} GB", [("gb", (mb / 1024).to_string())])),
        Some(Pagefile::None) => Some(fact("Off", [])),
        None => None,
    };
    let check = match state {
        Some(Pagefile::Managed) => Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it when the game needs more memory."),
        Some(Pagefile::Custom(mb)) if mb >= wanted_mb => {
            Check::new("pagefile", title, Status::Ok, format!("Custom, up to {} GB.", mb / 1024))
        }
        Some(Pagefile::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Bad,
            format!("Custom and small (up to {} GB). Shader preparation and the game can crash with 0xC0000005 / 0xC0000409 when it runs out.", mb / 1024),
        )
        .fix("Set to System Managed", true, true),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one: crashes are likely.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, "Could not be read."),
    };
    check.facts(measured, expected)
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    if facts.gpu.is_empty() {
        return Check::new("gpu", title, Status::Info, "Could not be read.");
    }
    let vram = format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb);
    let measured = fact("{gpu} · {gb} GB", [("gpu", facts.gpu.clone()), ("gb", format!("{:.0}", facts.vram_gb))]);
    let check = match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        // A note, not a problem: the AMD forms (2.0.3, 2.0.5) let Radeon players start the game.
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Info,
            format!("{vram}. AMD Radeon support is experimental: the game can start, but we tune and test on NVIDIA. Your logs help us."),
        ),
        _ => Check::new("gpu", title, Status::Warn, format!("{vram}. Mandy is tuned and tested on NVIDIA only.")),
    };
    if facts.vendor == 0x1002 {
        // The row shows what was measured, not the check's detail: the note goes there, and nothing is "expected".
        let gb = format!("{:.0}", facts.vram_gb);
        let mut check = check;
        check.measured = Some(fact(
            "{gpu} · {gb} GB · AMD support is experimental: the game can start, and your logs help us",
            [("gpu", facts.gpu.clone()), ("gb", gb)],
        ));
        return check;
    }
    check.facts(Some(measured), fact("NVIDIA", []))
}

fn check_driver(facts: &Facts) -> Option<Check> {
    let (major, minor) = facts.nvidia_driver?;
    let title = "NVIDIA driver";
    let detail = format!("Version {major}.{minor:02}.");
    let measured = fact("{version}", [("version", format!("{major}.{minor:02}"))]);
    let expected = fact("{version} or newer", [("version", format!("{}.{:02}", MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1))]);
    let check = if (major, minor) >= MIN_NVIDIA_DRIVER {
        Check::new("driver", title, Status::Ok, detail)
    } else {
        Check::new(
            "driver",
            title,
            Status::Warn,
            format!("{detail} Older than {}.{:02}: update for DLSS 4 / Frame Generation and fewer driver resets.", MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1),
        )
        .fix("Get the latest driver", false, false)
    };
    Some(check.facts(Some(measured), expected))
}

fn check_preset(facts: &Facts, console: &str, texture: &str) -> Option<Check> {
    let (want_console, want_texture) = recommended_preset(facts.vram_gb)?;
    let title = "Settings for your VRAM";
    let ok = console == want_console && (want_texture == "default" || texture == want_texture);
    let console_label = |c: &str| if c == "series-s" { "Series S".to_owned() } else if c == "series-x" { "Series X".to_owned() } else { c.to_owned() };
    let wanted = if want_texture == "default" {
        console_label(want_console)
    } else {
        "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
    };
    let (measured, expected) = if want_texture == "default" {
        (fact("{console}", [("console", console_label(console))]), fact("{console}", [("console", console_label(want_console))]))
    } else {
        (
            fact("{console} · textures {texture}", [("console", console_label(console)), ("texture", texture.to_owned())]),
            fact("{console} · textures {texture}", [("console", console_label(want_console)), ("texture", want_texture.to_owned())]),
        )
    };
    let check = if ok {
        Check::new("preset", title, Status::Ok, format!("Matches the recommendation for {:.0} GB: {wanted}.", facts.vram_gb))
    } else {
        Check::new("preset", title, Status::Warn, format!("Recommended for {:.0} GB: {wanted}.", facts.vram_gb))
            .fix("Apply recommended", false, false)
    };
    Some(check.facts(Some(measured), expected))
}

fn check_nvprofile(facts: &Facts, exe: &Path, root: &Path) -> Option<Check> {
    if facts.vendor != 0x10de || !exe.is_file() {
        return None;
    }
    let title = "NVIDIA shader heap";
    let expected = fact("{mb} MiB", [("mb", crate::process::nv_heap_mb_for((facts.vram_gb > 0.0).then_some((facts.vram_gb * (1u64 << 30) as f64) as usize)).to_string())]);
    Some(match crate::process::nv_heap_check(exe, root) {
        Some(0) => Check::new("nvprofile", title, Status::Ok, "Raised for leonida.exe (no 0x887A0005 device resets from a full heap).")
            .facts(Some(fact("Raised", [])), expected),
        Some(1) => Check::new("nvprofile", title, Status::Bad, "At the driver's 512 MiB: the game fills it and the device is lost (0x887A0005). PLAY asks to raise it.")
            .fix("Raise it", true, false)
            .facts(Some(fact("{mb} MiB (driver default)", [("mb", "512".into())])), expected),
        _ => return None,
    })
}

fn gpu_pref_value(exe: &Path) -> Option<String> {
    reg_value(GPU_PREFS_KEY, &exe.to_string_lossy())
}

/// Before PLAY, as Mandy did: Windows told to run leonida.exe on the High performance GPU (the per-user
/// preference, no administrator), so a laptop or a PC with two GPUs never starts it on the integrated one. Only
/// written when it says something else; on a single-GPU PC Windows has nothing to choose and ignores it.
/// Returns whether it was written now.
pub(crate) fn ensure_gpu_preference(exe: &Path) -> bool {
    if !exe.is_file() || gpu_pref_value(exe).is_some_and(|v| v.contains("GpuPreference=2")) {
        return false;
    }
    command("reg.exe")
        .args(["add", GPU_PREFS_KEY, "/v", &exe.to_string_lossy(), "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn check_gpu_preference(facts: &Facts, exe: &Path) -> Option<Check> {
    if facts.adapters < 2 || !exe.is_file() {
        return None;
    }
    let title = "GPU used by leonida.exe";
    let expected = fact("High performance", []);
    Some(if gpu_pref_value(exe).is_some_and(|v| v.contains("GpuPreference=2")) {
        Check::new("gpupref", title, Status::Ok, "Set to High performance.").facts(Some(fact("High performance", [])), expected)
    } else {
        Check::new(
            "gpupref",
            title,
            Status::Warn,
            "This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).",
        )
        .fix("Use High performance GPU", false, false)
        .facts(Some(fact("Windows chooses", [])), expected)
    })
}

fn check_hags(facts: &Facts) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let title = "Hardware-accelerated GPU scheduling";
    let mode = reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d));
    Some(hags_check(title, mode))
}

/// HwSchMode 1 is HAGS turned off on purpose; no value at all is Windows' own default, under which DLSS Frame
/// Generation has run (RTX 4070 laptop, 2x, 9 Dec 2026): only an explicit 1 is worth a warning.
fn hags_check(title: &'static str, mode: Option<u32>) -> Check {
    let expected = fact("On or Windows default", []);
    match mode {
        Some(1) => Check::new("hags", title, Status::Warn, "Turned off: DLSS Frame Generation may not start.")
            .fix("Turn on", true, true)
            .facts(Some(fact("Off", [])), expected),
        Some(2) => Check::new("hags", title, Status::Ok, "On.").facts(Some(fact("On", [])), expected),
        _ => Check::new("hags", title, Status::Ok, "Windows default.").facts(Some(fact("Windows default", [])), expected),
    }
}

/// The game folder against the package's manifest (diagnostics.rs): every file there with its size, one stat each,
/// the check PLAY makes before it starts. The full SHA-256 check is the button under the table.
fn check_game_files(game_dir: &Path, advanced: &str) -> Check {
    let title = "Game files";
    if game_dir.as_os_str().is_empty() {
        return Check::new("gamefiles", title, Status::Info, "Choose the game folder in Settings → Game & Paths first.");
    }
    if crate::diagnostics::file_check_skipped(advanced, std::env::var(crate::diagnostics::SKIP_FILE_CHECK).ok().as_deref()) {
        return Check::new("gamefiles", title, Status::Info, "Not checked: LEONIDA_SKIP_FILE_CHECK is set.");
    }
    let files = crate::diagnostics::manifest();
    let problems = crate::diagnostics::size_problems(game_dir, files);
    let all = files.len().to_string();
    let measured = fact("{found} of {all} files", [("found", (files.len() - problems.len()).to_string()), ("all", all.clone())]);
    let expected = fact("{all} files with their sizes", [("all", all)]);
    let check = if problems.is_empty() {
        Check::new("gamefiles", title, Status::Ok, "Every file of the package is there with its size.")
    } else {
        let names: Vec<&str> = problems.iter().take(5).map(|p| p.name.as_str()).collect();
        let more = if problems.len() > names.len() { format!(" (+{})", problems.len() - names.len()) } else { String::new() };
        Check::new(
            "gamefiles",
            title,
            Status::Warn,
            format!("Missing or of another size: {}{more}. PLAY still starts; if the game stops while loading, copy the whole game again from your Xbox.", names.join(", ")),
        )
    };
    check.facts(Some(measured), expected)
}

/// Programs that remap controllers (and can swap or double buttons) and
/// overlays that hook the game's presentation.
const REMAPPERS: &[(&str, &str)] = &[
    ("ds4windows.exe", "DS4Windows"),
    ("dsx.exe", "DSX"),
    ("rewasd.exe", "reWASD"),
    ("rewasdengine.exe", "reWASD"),
    ("x360ce.exe", "x360ce"),
    ("joytokey.exe", "JoyToKey"),
    ("antimicrox.exe", "AntiMicroX"),
];
const OVERLAYS: &[(&str, &str)] = &[("rtss.exe", "RivaTuner Statistics Server"), ("msiafterburner.exe", "MSI Afterburner")];

fn running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list.iter().filter(|(exe, _)| procs.iter().any(|p| p == exe)).map(|(_, n)| *n).collect();
    found.dedup();
    found
}

fn check_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = running(REMAPPERS, procs);
    let measured = if found.is_empty() { fact("None running", []) } else { fact("{names}", [("names", found.join(", "))]) };
    let check = if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for Mandy (when added to Steam) and the controller's own remap app (e.g. SCUF).",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (Mandy reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    };
    check.facts(Some(measured), fact("None running", []))
}

fn check_overlays(procs: &[String]) -> Option<Check> {
    let found = running(OVERLAYS, procs);
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
        )
        .facts(Some(fact("{names}", [("names", found.join(", "))])), fact("None running", []))
    })
}

#[cfg(windows)]
fn free_gb(path: &Path) -> Option<f64> {
    let drive = path.components().next()?.as_os_str().to_string_lossy().into_owned();
    let text = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &format!("(Get-PSDrive '{}').Free", drive.trim_end_matches(':'))])?;
    text.trim().parse::<f64>().ok().map(|b| b / (1u64 << 30) as f64)
}

#[cfg(target_os = "linux")]
fn free_gb(path: &Path) -> Option<f64> {
    let existing = path.ancestors().find(|dir| dir.is_dir())?;
    crate::linux::statvfs_space(existing).map(|(free, _)| free as f64 / (1u64 << 30) as f64)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn free_gb(_path: &Path) -> Option<f64> {
    None
}

/// The memory and disk check for a run of `config`, the free space read with `free` (`free_gb`) on the cache folder a
/// run uses ([`crate::process::run_cache_dir`]).
fn memory_for(facts: &Facts, config: &Config, free: impl FnOnce(&Path) -> Option<f64>) -> Check {
    check_memory(facts, &crate::process::run_cache_dir(config), free)
}

fn check_memory(facts: &Facts, cache_dir: &Path, free: impl FnOnce(&Path) -> Option<f64>) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    let ram = (facts.ram_gb > 0.0).then(|| format!("{:.0}", facts.ram_gb));
    let mut free_text = None;
    if facts.ram_gb > 0.0 {
        if facts.ram_gb < 15.0 {
            status = Status::Warn;
            notes.push(format!("{:.0} GB RAM: 16 GB or more is needed; keep the pagefile System Managed and close other apps.", facts.ram_gb));
        } else {
            notes.push(format!("{:.0} GB RAM.", facts.ram_gb));
        }
    }
    if let Some(free) = (!cache_dir.as_os_str().is_empty()).then(|| free(cache_dir)).flatten() {
        free_text = Some(format!("{free:.0}"));
        if free < 20.0 {
            status = Status::Warn;
            notes.push(format!("Only {free:.0} GB free on the shader cache drive: keep at least 20 GB free."));
        } else {
            notes.push(format!("{free:.0} GB free on the shader cache drive."));
        }
    }
    let measured = match (ram, free_text) {
        (Some(ram), Some(free)) => Some(fact("{ram} GB RAM · {free} GB free", [("ram", ram), ("free", free)])),
        (Some(ram), None) => Some(fact("{ram} GB RAM", [("ram", ram)])),
        (None, Some(free)) => Some(fact("{free} GB free", [("free", free)])),
        (None, None) => None,
    };
    Check::new("memory", title, status, notes.join(" "))
        .facts(measured, fact("{ram} GB RAM · {free} GB free", [("ram", "16".into()), ("free", "20".into())]))
}

// ---------------------------------------------------------------------------
// Linux-specific PC Setup checks
// ---------------------------------------------------------------------------

const MIN_MAX_MAP_COUNT: u64 = 1_048_576;

#[cfg(target_os = "linux")]
fn check_swap(swap: &crate::linux::SwapInfo) -> Check {
    let title = "Linux swap & virtual memory";
    let ram_gb = swap.ram_bytes as f64 / (1u64 << 30) as f64;
    let swap_gb = swap.swap_total_bytes as f64 / (1u64 << 30) as f64;
    let zram_gb = swap.zram_bytes as f64 / (1u64 << 30) as f64;
    let disk_gb = swap.disk_swap_bytes as f64 / (1u64 << 30) as f64;
    let total_gb = ram_gb + swap_gb;
    let measured = (swap.ram_bytes > 0).then(|| {
        fact(
            "{ram} GB RAM · {swap} GB swap",
            [("ram", format!("{ram_gb:.0}")), ("swap", format!("{swap_gb:.0}"))],
        )
    });
    let expected = fact("{gb} GB total memory", [("gb", COMMIT_NEEDED_GB.to_string())]);

    let check = if swap.swap_total_bytes == 0 {
        Check::new(
            "swap",
            title,
            Status::Bad,
            "No swap configured. The game commits up to 52 GB of virtual memory; enable swap or zram to avoid crashes.",
        )
        .fix("Create swapfile", true, false)
    } else if total_gb < (COMMIT_NEEDED_GB as f64 - 2.0) {
        let missing = (COMMIT_NEEDED_GB as f64 - total_gb).ceil().max(8.0) as u64;
        Check::new(
            "swap",
            title,
            Status::Warn,
            format!(
                "RAM + swap is {total_gb:.0} GB ({zram_gb:.0} GB zram, {disk_gb:.0} GB disk swap); shader compile and gameplay can commit up to {COMMIT_NEEDED_GB} GB (add ~{missing} GB swap)."
            ),
        )
        .fix("Create swapfile", true, false)
    } else if swap.overcommit_memory == Some(2) {
        Check::new(
            "swap",
            title,
            Status::Warn,
            "vm.overcommit_memory is set to 2 (strict): memory allocations past the commit limit may fail.",
        )
    } else {
        let detail = if zram_gb > 0.5 && disk_gb > 0.5 {
            format!("{ram_gb:.0} GB RAM + {swap_gb:.0} GB swap ({zram_gb:.0} GB zram, {disk_gb:.0} GB disk swap).")
        } else if zram_gb > 0.5 {
            format!("{ram_gb:.0} GB RAM + {zram_gb:.0} GB zram swap.")
        } else {
            format!("{ram_gb:.0} GB RAM + {disk_gb:.0} GB disk swap.")
        };
        Check::new("swap", title, Status::Ok, detail)
    };
    check.facts(measured, expected)
}

fn check_max_map_count(count: Option<u64>) -> Check {
    let title = "Memory mappings (vm.max_map_count)";
    let expected = fact("{count} or higher", [("count", MIN_MAX_MAP_COUNT.to_string())]);
    let measured = count.map(|c| fact("{count}", [("count", c.to_string())]));
    let check = match count {
        Some(c) if c >= MIN_MAX_MAP_COUNT => Check::new(
            "maxmap",
            title,
            Status::Ok,
            "Sufficient for large virtual address space allocations.",
        ),
        Some(c) => {
            let status = if c < 262_144 { Status::Bad } else { Status::Warn };
            Check::new(
                "maxmap",
                title,
                status,
                format!("vm.max_map_count is {c}; Wine/Proton and the game allocate hundreds of thousands of memory mappings (recommended: {MIN_MAX_MAP_COUNT})."),
            )
            .fix("Raise to 1048576", true, false)
        }
        None => Check::new("maxmap", title, Status::Info, "Could not be read."),
    };
    check.facts(measured, expected)
}

#[cfg(target_os = "linux")]
fn check_runner(config: &Config) -> Check {
    let title = "Proton / Wine runner";
    let expected = fact("umu-run, Proton, or Wine", []);
    match crate::linux::detect_runner(config) {
        Some(runner) => Check::new(
            "runner",
            title,
            Status::Ok,
            format!("Using {} ({}).", runner.label, runner.binary.display()),
        )
        .facts(Some(fact("{name}", [("name", runner.label)])), expected),
        None => Check::new(
            "runner",
            title,
            Status::Bad,
            "No compatibility runner found. Install umu-launcher, Steam Proton, or Wine, or set a custom path in Settings.",
        )
        .facts(Some(fact("Not found", [])), expected),
    }
}

#[cfg(target_os = "linux")]
fn check_d3dcompiler(config: &Config, base: &Path) -> Check {
    let title = "Native d3dcompiler_47.dll";
    let prefix = crate::linux::effective_wine_prefix(config, base);
    let expected = fact("Native Microsoft DLL", []);
    match crate::linux::check_d3dcompiler_47(&prefix) {
        crate::linux::D3dCompilerState::Native => Check::new(
            "d3dcompiler",
            title,
            Status::Ok,
            "Microsoft native d3dcompiler_47.dll is installed in the Wine prefix.",
        )
        .facts(Some(fact("Native", [])), expected),
        crate::linux::D3dCompilerState::StubOrMissing => Check::new(
            "d3dcompiler",
            title,
            Status::Warn,
            "Wine builtin d3dcompiler_47 stub causes black world/models under vkd3d-proton. Install Microsoft's native DLL via winetricks.",
        )
        .fix("Install via winetricks", false, false)
        .facts(Some(fact("Wine stub or missing", [])), expected),
        crate::linux::D3dCompilerState::NoPrefix => Check::new(
            "d3dcompiler",
            title,
            Status::Info,
            "Wine prefix not initialized yet; will be created on first launch or when installing d3dcompiler_47.",
        )
        .fix("Install via winetricks", false, false)
        .facts(Some(fact("No prefix yet", [])), expected),
    }
}

fn check_linux_driver(facts: &Facts) -> Option<Check> {
    if facts.vendor == 0x10de
        && let Some(check) = check_driver(facts)
    {
        return Some(check);
    }
    let driver = facts.driver_label.as_deref()?;
    let title = "GPU driver (Vulkan)";
    let expected = fact("Ray tracing capable", []);
    let measured = fact("{version}", [("version", driver.to_owned())]);
    let check = if facts.has_rt == Some(false) {
        Check::new(
            "vulkan_driver",
            title,
            Status::Bad,
            "GPU does not advertise Vulkan hardware ray tracing (VK_KHR_ray_tracing_pipeline / VK_KHR_ray_query).",
        )
    } else {
        Check::new("vulkan_driver", title, Status::Ok, format!("{driver} (Vulkan ray tracing ready)."))
    };
    Some(check.facts(Some(measured), expected))
}

fn check_linux_gpupref(facts: &Facts) -> Option<Check> {
    if facts.adapters < 2 {
        return None;
    }
    Some(
        Check::new(
            "gpupref",
            "GPU used by leonida.exe",
            Status::Ok,
            "Automatic PRIME offload enabled for multi-GPU systems.",
        )
        .facts(Some(fact("Automatic PRIME offload", [])), fact("High performance", [])),
    )
}

const LINUX_REMAPPERS: &[(&str, &str)] = &[
    ("antimicrox", "AntiMicroX"),
    ("input-remapper", "Input Remapper"),
    ("sc-controller", "SC Controller"),
    ("joycond", "joycond"),
];
const LINUX_OVERLAYS: &[(&str, &str)] = &[("mangohud", "MangoHud")];

fn linux_running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list
        .iter()
        .filter(|(needle, _)| procs.iter().any(|p| p.contains(needle)))
        .map(|(_, name)| *name)
        .collect();
    found.dedup();
    found
}

fn check_linux_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = linux_running(LINUX_REMAPPERS, procs);
    let measured = if found.is_empty() { fact("None running", []) } else { fact("{names}", [("names", found.join(", "))]) };
    let check = if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for Mandy (when added to Steam) and the controller's own remap app (e.g. SCUF).",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (Mandy reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    };
    check.facts(Some(measured), fact("None running", []))
}

fn check_linux_overlays(procs: &[String]) -> Option<Check> {
    let mut found = linux_running(LINUX_OVERLAYS, procs);
    if std::env::var_os("MANGOHUD").is_some_and(|v| v == "1") && !found.contains(&"MangoHud") {
        found.push("MangoHud");
    }
    if std::env::var_os("ENABLE_VKBASALT").is_some_and(|v| v == "1") {
        found.push("vkBasalt");
    }
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
        )
        .facts(Some(fact("{names}", [("names", found.join(", "))])), fact("None running", []))
    })
}

/// Every check, for the launcher's config and the settings it read.
#[cfg(windows)]
pub fn run_checks(config: &Config, root: &Path, _base: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let exe = &config.paths.leonida_exe;
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture));
    checks.push(check_pagefile(&facts));
    checks.extend(check_nvprofile(&facts, exe, root));
    // As Mandy did: on a PC with more than one GPU the High performance one is set for leonida.exe at once (the
    // per-user preference, no administrator), not left as a point to fix by hand.
    if facts.adapters >= 2 {
        ensure_gpu_preference(exe);
    }
    checks.extend(check_gpu_preference(&facts, exe));
    checks.extend(check_hags(&facts));
    checks.push(check_game_files(&config.paths.game_dir, &config.launch.advanced));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(memory_for(&facts, config, free_gb));
    checks
}

#[cfg(not(windows))]
pub fn run_checks(config: &Config, _root: &Path, base: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let swap = crate::linux::read_swap_info();
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_linux_driver(&facts));
    checks.extend(check_preset(&facts, console, texture));
    checks.push(check_swap(&swap));
    checks.push(check_max_map_count(crate::linux::read_max_map_count()));
    checks.push(check_runner(config));
    checks.push(check_d3dcompiler(config, base));
    checks.extend(check_linux_gpupref(&facts));
    checks.push(check_game_files(&config.paths.game_dir, &config.launch.advanced));
    checks.push(check_linux_controllers(&procs));
    checks.extend(check_linux_overlays(&procs));
    checks.push(memory_for(&facts, config, free_gb));
    checks
}

/// Applies the system fix of check `id` (the preset is the frontend's).
#[cfg(windows)]
pub fn apply(id: &str, config: &Config, root: &Path, _base: &Path) -> Result<String> {
    let exe = &config.paths.leonida_exe;
    match id {
        "pagefile" => {
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            elevated_powershell(&format!(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value '{drive}\\pagefile.sys 0 0'"
            ))?;
            Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
        }
        "hags" => {
            elevated_powershell(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers' -Name HwSchMode -Type DWord -Value 2",
            )?;
            Ok("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.".into())
        }
        "nvprofile" => {
            // Asked on purpose: a prompt declined at PLAY is asked again from here on.
            if let Some(mark) = crate::process::nv_mark("nv-heap-declined.txt") {
                let _ = fs::remove_file(mark);
            }
            let mb = crate::process::nv_heap_mb();
            if crate::process::run_nvprofile_elevated(exe, root, mb) == Some(0) {
                Ok(format!("NVIDIA's shader heap is {mb} MiB for this game."))
            } else {
                bail!("NVIDIA's shader heap was not raised (administrator approval declined or failed).")
            }
        }
        "gpupref" => {
            let status = command("reg.exe")
                .args(["add", GPU_PREFS_KEY, "/v", &exe.to_string_lossy(), "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"])
                .status()?;
            if !status.success() {
                bail!("Windows refused the GPU preference.");
            }
            Ok("leonida.exe now runs on the High performance GPU.".into())
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

#[cfg(not(windows))]
pub fn apply(id: &str, config: &Config, _root: &Path, base: &Path) -> Result<String> {
    match id {
        "swap" => {
            let ram_gb = facts().ram_gb;
            let wanted_gb = pagefile_wanted_mb(ram_gb).div_ceil(1024).max(16);
            crate::linux::apply_swap_fix(wanted_gb)
        }
        "maxmap" => crate::linux::apply_max_map_count_fix(),
        "d3dcompiler" => {
            let prefix = crate::linux::effective_wine_prefix(config, base);
            let runner = crate::linux::detect_runner(config);
            crate::linux::install_d3dcompiler_47(&prefix, runner.as_ref())
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

// ---------------------------------------------------------------------------
// Saves from other installs
// ---------------------------------------------------------------------------

const TITLE: &str = "7952987A";
const BACKUP_PREFIX: &str = "saves-backup-";

/// Where a source was found; the interface names it from this (and `label` for a folder).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveKind {
    /// `%LOCALAPPDATA%\Leonida\d3d12\data`.
    Mandy15,
    /// This launcher's own config folder's `data`, when the data folder is set elsewhere.
    Mandy2,
    /// A `saves-backup-<time>` that an import set aside in Mandy's data folder.
    MandyCopy,
    /// `%APPDATA%\app.skuza.vodka\data`, or the game folder's `data`.
    Vodka,
    /// A `data` folder found on the disks: `label` is its folder's name.
    Folder,
    /// The folder the player picked: `label` is its name.
    Chosen,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The folder that is copied: a `7952987A\saves` or a `7952987A\saves-backup-<time>`. Passed back to Import.
    pub saves_dir: PathBuf,
    pub kind: SaveKind,
    /// The folder's name (`Leonida-beta`, `Leonida-beta\data-dada`); empty for the named kinds.
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
    /// When a `MandyCopy` was set aside, seconds since 1970; 0 otherwise.
    pub copied: u64,
    /// The title the game shows for the newest story save, without its "(Auto)" prefix ("Prologue"), when its header
    /// reads.
    pub title: Option<String>,
    /// That save is an autosave: its title began with "(Auto)".
    pub auto: bool,
    /// The source holds the same story saves as Mandy's own (the newest version of each `SARC*` has the same
    /// content): it is the one in use now.
    pub current: bool,
}

fn modified_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// A container's version folder: `v` and a number (`v1`, `v23`).
fn is_version(name: &str) -> bool {
    name.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The newest of a container's (`<name>~<hash>`) versions, by its files' dates, with that date. The numbers do not
/// follow the dates (a v1 can be newer than the v2 beside it), so the dates decide; at the same date, the higher
/// number. `None` when the folder holds no version.
fn newest_version(container: &Path) -> Option<(PathBuf, u64)> {
    let mut best: Option<(PathBuf, u64, u64)> = None;
    for entry in fs::read_dir(container).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_version(&name) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let number: u64 = name[1..].parse().unwrap_or(0);
        let time = fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| modified_secs(&file.path()))
            .max()
            .unwrap_or_else(|| modified_secs(&entry.path()));
        if best.as_ref().is_none_or(|(_, t, n)| (time, number) > (*t, *n)) {
            best = Some((entry.path(), time, number));
        }
    }
    best.map(|(path, time, _)| (path, time))
}

/// The title the game shows for a story save, read from its header (blob `1` of the version, "Save Game Header" in
/// the manifest): UTF-16LE from byte 36, ended by a NUL or the blob's end (measured on 296-byte headers of this
/// PC's saves). `None` when it does not read as a short line of text.
fn save_title(version: &Path) -> Option<String> {
    const AT: usize = 36;
    let bytes = fs::read(version.join("1")).ok()?;
    if bytes.len() > 4096 || bytes.len() < AT + 2 {
        return None;
    }
    let units: Vec<u16> = bytes[AT..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|&unit| unit != 0)
        .collect();
    let title: String = char::decode_utf16(units).collect::<Result<_, _>>().ok()?;
    let title = title.trim();
    let readable = !title.is_empty() && title.chars().count() <= 100 && !title.chars().any(char::is_control);
    readable.then(|| title.to_owned())
}

/// A save's title as the list shows it: the "(Auto)" (or "(Auto) ") the game writes before an autosave's title taken
/// off, and whether it was there. Nothing left after it gives no title (the source is named by its folder).
fn without_auto(title: Option<String>) -> (Option<String>, bool) {
    const AUTO: &str = "(auto)";
    match title {
        Some(title) if title.get(..AUTO.len()).is_some_and(|start| start.eq_ignore_ascii_case(AUTO)) => {
            let rest = title[AUTO.len()..].trim_start();
            ((!rest.is_empty()).then(|| rest.to_owned()), true)
        }
        other => (other, false),
    }
}

/// The story save slots (`SARC*` containers) of a saves folder: how many, the newest one's date (its newest
/// version's), its title when its header reads (without "(Auto)") and whether it is an autosave.
fn story_slots(saves: &Path) -> (usize, u64, Option<String>, bool) {
    let mut slots = 0;
    let mut newest = 0;
    let mut title = None;
    let Ok(profiles) = fs::read_dir(saves) else { return (0, 0, None, false) };
    for profile in profiles.flatten() {
        let Ok(titles) = fs::read_dir(profile.path()) else { continue };
        for game in titles.flatten() {
            let Ok(items) = fs::read_dir(game.path()) else { continue };
            for item in items.flatten() {
                if !item.file_name().to_string_lossy().starts_with("SARC") {
                    continue;
                }
                slots += 1;
                let (time, read) = match newest_version(&item.path()) {
                    Some((version, time)) => (time, Some(version)),
                    None => (modified_secs(&item.path()), None),
                };
                if time >= newest {
                    newest = time;
                    title = read.as_deref().and_then(save_title);
                }
            }
        }
    }
    let (title, auto) = without_auto(title);
    (slots, newest, title, auto)
}

/// Mandy's own story save, the one the game loads now: how many slots, the newest one's date and its title.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentSave {
    /// Story save slots (`SARC*`) in Mandy's data folder: none, and the start offers to import some.
    pub slots: usize,
    /// Newest save, seconds since 1970; 0 without one.
    pub newest: u64,
    /// Its title without "(Auto)", when its header reads.
    pub title: Option<String>,
    /// It is an autosave.
    pub auto: bool,
}

pub fn current_save(data_dir: &Path) -> CurrentSave {
    let (slots, newest, title, auto) = story_slots(&data_dir.join(TITLE).join("saves"));
    CurrentSave { slots, newest, title, auto }
}

/// What a saves folder's story saves are: each `SARC*` container's name with the SHA-256 of its newest version's
/// data blob (`0`, a few hundred KB), sorted. Two folders with the same story saves give the same list, whatever their
/// dates; empty without a story save.
fn story_content(saves: &Path) -> Vec<(String, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let mut out = Vec::new();
    for profile in fs::read_dir(saves).into_iter().flatten().flatten() {
        for game in fs::read_dir(profile.path()).into_iter().flatten().flatten() {
            for item in fs::read_dir(game.path()).into_iter().flatten().flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if !name.starts_with("SARC") {
                    continue;
                }
                let data = newest_version(&item.path()).and_then(|(version, _)| fs::read(version.join("0")).ok());
                let digest = data.map_or([0; 32], |bytes| Sha256::digest(bytes).into());
                out.push((name, digest));
            }
        }
    }
    out.sort();
    out
}

/// The places [`find_saves`] looks in. [`SaveSearch::of_this_pc`] fills them from this PC; the tests point them at
/// temporary folders (nothing of the PC they run on is read).
#[derive(Debug, Default)]
pub struct SaveSearch {
    /// `%LOCALAPPDATA%`: Mandy 1.5 (`Leonida\d3d12\data`), and walked a few levels down like `app_data`.
    pub local_app_data: Option<PathBuf>,
    /// `%APPDATA%`: VODKA's `app.skuza.vodka\data`, and walked a few levels down for any app that keeps the game's
    /// saves (another port's, named by its folder).
    pub app_data: Option<PathBuf>,
    /// This launcher's config folder: its `data` is Mandy 2's when the data folder is set elsewhere.
    pub launcher_base: Option<PathBuf>,
    /// The configured game folder: VODKA keeps its saves in its `data` when that folder exists.
    pub game_dir: Option<PathBuf>,
    /// Folders whose `data*` folders (two levels) may hold saves: the game folder and its parent (ports that keep
    /// `data` beside the game's exe), `C:\Mandy` and the install folder saved in the config.
    pub nearby: Vec<PathBuf>,
    /// Looked through a few levels down for `data` folders beside an older leonida.exe or launcher.
    pub roots: Vec<PathBuf>,
}

impl SaveSearch {
    /// This PC's folders: the environment's, the game's, Mandy's install folders, Documents, Desktop and Downloads
    /// (OneDrive's too) and every drive's root.
    #[cfg(windows)]
    pub fn of_this_pc(launcher_base: Option<PathBuf>, game_dir: Option<PathBuf>, install_dir: Option<PathBuf>) -> Self {
        let env_dir = |key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let game_dir = game_dir.filter(|dir| dir.is_absolute());
        let mut roots = Vec::new();
        if let Some(home) = env_dir("USERPROFILE") {
            for sub in ["Documents", "Desktop", "Downloads", "OneDrive/Documents", "OneDrive/Desktop"] {
                roots.push(home.join(sub));
            }
        }
        for letter in b'C'..=b'Z' {
            let drive = PathBuf::from(format!("{}:\\", letter as char));
            if drive.is_dir() {
                roots.push(drive);
            }
        }
        let system_drive = env_dir("SystemDrive").unwrap_or_else(|| PathBuf::from("C:"));
        let mut nearby: Vec<PathBuf> = Vec::new();
        if let Some(game) = &game_dir {
            nearby.push(game.clone());
            nearby.extend(game.parent().filter(|p| p.parent().is_some()).map(Path::to_owned));
        }
        nearby.push(PathBuf::from(format!("{}\\", system_drive.display())).join(crate::selfinstall::FOLDER_NAME));
        nearby.extend(install_dir.filter(|dir| dir.is_absolute()));
        Self {
            local_app_data: env_dir("LOCALAPPDATA"),
            app_data: env_dir("APPDATA"),
            launcher_base,
            game_dir,
            nearby,
            roots,
        }
    }

    #[cfg(not(windows))]
    pub fn of_this_pc(launcher_base: Option<PathBuf>, game_dir: Option<PathBuf>, install_dir: Option<PathBuf>) -> Self {
        let env_dir = |key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let game_dir = game_dir.filter(|dir| dir.is_absolute());
        let mut roots = Vec::new();
        if let Some(home) = env_dir("HOME") {
            for sub in ["Documents", "Desktop", "Downloads", "Games"] {
                roots.push(home.join(sub));
            }
        }
        let mut nearby: Vec<PathBuf> = Vec::new();
        if let Some(game) = &game_dir {
            nearby.push(game.clone());
            nearby.extend(game.parent().filter(|p| p.parent().is_some()).map(Path::to_owned));
        }
        nearby.extend(install_dir.filter(|dir| dir.is_absolute()));

        let mut local_app_data = None;
        let mut app_data = None;
        if let Some(base) = &launcher_base {
            let prefix = base.join("prefix");
            for users_root in [prefix.join("drive_c/users"), prefix.join("pfx/drive_c/users")] {
                if let Ok(entries) = fs::read_dir(&users_root) {
                    for entry in entries.flatten() {
                        let local = entry.path().join("AppData/Local");
                        let roaming = entry.path().join("AppData/Roaming");
                        if local.is_dir() && local_app_data.is_none() {
                            local_app_data = Some(local);
                        }
                        if roaming.is_dir() && app_data.is_none() {
                            app_data = Some(roaming);
                        }
                    }
                }
            }
        }
        Self {
            local_app_data,
            app_data,
            launcher_base,
            game_dir,
            nearby,
            roots,
        }
    }

    /// The folders that may hold a `7952987A\saves` (a `data` folder), with the kind and label they are shown with;
    /// the named places first, so they keep their name when a walk finds them again.
    fn candidates(&self) -> Vec<(PathBuf, SaveKind, String)> {
        let mut out = Vec::new();
        if let Some(local) = &self.local_app_data {
            out.push((local.join("Leonida").join("d3d12").join("data"), SaveKind::Mandy15, String::new()));
        }
        if let Some(app_data) = &self.app_data {
            out.push((app_data.join("app.skuza.vodka").join("data"), SaveKind::Vodka, String::new()));
        }
        if let Some(game) = &self.game_dir {
            out.push((game.join("data"), SaveKind::Vodka, String::new()));
        }
        if let Some(base) = &self.launcher_base {
            out.push((base.join("data"), SaveKind::Mandy2, String::new()));
        }
        for dir in self.nearby.iter().flat_map(|dir| data_folders(dir)) {
            let label = folder_label(&dir);
            out.push((dir, SaveKind::Folder, label));
        }
        for root in self.app_data.iter().chain(&self.local_app_data) {
            for dir in walk_for_saves(std::slice::from_ref(root), APP_FOLDERS_PER_ROOT, skip_in_app_data) {
                let label = app_label(root, &dir);
                out.push((dir, SaveKind::Folder, label));
            }
        }
        for dir in walk_for_saves(&self.roots, FOLDERS_PER_ROOT, |_| false) {
            let label = folder_label(&dir);
            out.push((dir, SaveKind::Folder, label));
        }
        out
    }
}

/// `dir`'s folders named `data*`, and those of its subfolders (two levels).
fn data_folders(dir: &Path) -> Vec<PathBuf> {
    let is_data = |name: &str| name.to_ascii_lowercase().starts_with("data");
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if is_data(&entry.file_name().to_string_lossy()) {
            out.push(entry.path());
        }
        for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
            if is_data(&sub.file_name().to_string_lossy()) && sub.file_type().is_ok_and(|kind| kind.is_dir()) {
                out.push(sub.path());
            }
        }
    }
    out
}

/// A data folder's name as shown: `data` is named by its parent (`Leonida-beta`), another name with it
/// (`Leonida-beta\data-dada`).
fn folder_label(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parent = dir.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
    match parent {
        Some(parent) if name.eq_ignore_ascii_case("data") => parent,
        Some(parent) => format!("{parent}\\{name}"),
        None if name.is_empty() => dir.display().to_string(),
        None => name,
    }
}

/// A data folder found under `%APPDATA%` or `%LOCALAPPDATA%`, named by its path there as it is on the disk, without a
/// last `data`: `SomeApp`, `SomeApp\profile`.
fn app_label(root: &Path, dir: &Path) -> String {
    let mut parts: Vec<String> =
        dir.strip_prefix(root).unwrap_or(dir).iter().map(|part| part.to_string_lossy().into_owned()).collect();
    if parts.len() > 1 && parts.last().is_some_and(|last| last.eq_ignore_ascii_case("data")) {
        parts.pop();
    }
    if parts.is_empty() { folder_label(dir) } else { parts.join("\\") }
}

/// Folders looked at under each root of the disks (Documents, a drive), and under `%APPDATA%` / `%LOCALAPPDATA%`.
const FOLDERS_PER_ROOT: usize = 15_000;
const APP_FOLDERS_PER_ROOT: usize = 12_000;

/// The big folders of `%APPDATA%` / `%LOCALAPPDATA%` that never hold the game's saves: Windows', the browsers',
/// the drivers', the package managers' and anything named like a cache.
fn skip_in_app_data(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("cache")
        || matches!(
            n.as_str(),
            "microsoft" | "packages" | "temp" | "tmp" | "nvidia" | "nvidia corporation" | "amd" | "intel" | "crashdumps"
                | "google" | "mozilla" | "bravesoftware" | "opera software" | "discord" | "npm" | "npm-cache" | "pnpm"
                | "yarn" | "pip" | "nuget" | "squirrel" | "electron" | "jetbrains" | "docker" | "steam" | "logs"
                | "comms" | "connecteddevicesplatform" | "d3dscache" | "virtualstore" | "webview" | "ebwebview"
        )
}

/// The folders under `roots` that hold `7952987A\saves`, breadth first and bounded (depth, `per_root` folders looked
/// at in each root) so a search stays quick and one big root does not use up the others' share; the build, package
/// and Windows folders, the inside of a git checkout and what `skip_more` names are skipped, and a folder another root
/// already walked is not walked again.
fn walk_for_saves(roots: &[PathBuf], per_root: usize, skip_more: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    const DEPTH: usize = 4;
    let skip = |name: &str| {
        let n = name.to_ascii_lowercase();
        n.starts_with('$')
            || n.starts_with('.')
            || matches!(
                n.as_str(),
                "windows" | "programdata" | "appdata" | "program files" | "program files (x86)" | "system volume information"
                    | "recovery" | "node_modules" | "target" | "perflogs" | "msocache" | "windowsapps"
            )
            || n == TITLE.to_ascii_lowercase()
            || skip_more(name)
    };
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for root in roots {
        let mut looked = 0usize;
        let mut queue = std::collections::VecDeque::from([(root.clone(), 0usize)]);
        while let Some((dir, depth)) = queue.pop_front() {
            if !seen.insert(dir.to_string_lossy().to_lowercase()) {
                continue;
            }
            looked += 1;
            if looked > per_root {
                break;
            }
            if dir.join(TITLE).join("saves").is_dir() {
                found.push(dir.clone());
            }
            if depth >= DEPTH || dir.join(".git").exists() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() && !kind.is_symlink() && !skip(&entry.file_name().to_string_lossy()) {
                    queue.push_back((entry.path(), depth + 1));
                }
            }
        }
    }
    found
}

/// `saves-backup-<seconds>`'s time, else the folder's own date.
fn backup_time(dir: &Path) -> u64 {
    dir.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(BACKUP_PREFIX))
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| {
            fs::metadata(dir)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs())
        })
}

/// The folders the player may have picked for a source: the folder, its `data`, and the data folder above a
/// `7952987A` or a `7952987A\saves` picked directly.
fn chosen_candidates(extra: &Path) -> Vec<PathBuf> {
    let mut out = vec![extra.to_owned(), extra.join("data")];
    let named = |dir: &Path, name: &str| dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
    if named(extra, TITLE) {
        out.extend(extra.parent().map(Path::to_owned));
    }
    if named(extra, "saves") && extra.parent().is_some_and(|p| named(p, TITLE)) {
        out.extend(extra.parent().and_then(Path::parent).map(Path::to_owned));
    }
    out
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Every source of story saves on this PC that Mandy can import: Mandy 1.5's, VODKA's (AppData and the game folder),
/// Mandy 2's own config folder, the copies an import set aside in `current`, the `data` folders on the disks and the
/// folder the player picked (`extra`). Mandy's data folder (`current`) is left out, a folder found twice is listed
/// once (its first name wins), a source without a `SARC*` slot is dropped; the newest save first.
pub fn find_saves(current: &Path, extra: Option<&Path>, search: &SaveSearch) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, SaveKind, String, u64)> =
        search.candidates().into_iter().map(|(dir, kind, label)| (dir.join(TITLE).join("saves"), kind, label, 0)).collect();
    for entry in fs::read_dir(current.join(TITLE)).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(BACKUP_PREFIX) && entry.path().is_dir() {
            candidates.push((entry.path(), SaveKind::MandyCopy, String::new(), backup_time(&entry.path())));
        }
    }
    if let Some(extra) = extra {
        for dir in chosen_candidates(extra) {
            let label = folder_label(&dir);
            candidates.push((dir.join(TITLE).join("saves"), SaveKind::Chosen, label, 0));
        }
    }
    let own = canonical(&current.join(TITLE).join("saves"));
    let in_use = story_content(&own);
    let mut seen: Vec<PathBuf> = vec![own];
    let mut found: Vec<SaveSource> = Vec::new();
    for (saves_dir, kind, label, copied) in candidates {
        if !saves_dir.is_dir() {
            continue;
        }
        let key = canonical(&saves_dir);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let (slots, newest, title, auto) = story_slots(&saves_dir);
        if slots > 0 {
            let current = !in_use.is_empty() && story_content(&saves_dir) == in_use;
            found.push(SaveSource { saves_dir, kind, label, slots, newest, copied, title, auto, current });
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.newest));
    found
}

/// Copies `from` into `to`. In a container (a folder holding `v<N>` version folders) only the newest version (by
/// its files' dates, [`newest_version`]) is copied: the game loads the highest number, which can be an older save.
/// The other versions stay at the source.
fn copy_tree(from: &Path, to: &Path) -> Result<u64> {
    fs::create_dir_all(to)?;
    let keep = newest_version(from).map(|(path, _)| path);
    let mut copied = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            if keep.is_some() && is_version(&entry.file_name().to_string_lossy()) && keep.as_deref() != Some(&entry.path()) {
                continue;
            }
            copied += copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// The saves folder an Import copies: `source` itself when it is a `saves` or `saves-backup-*` folder (what
/// [`find_saves`] gives), else `source\7952987A\saves` (a data folder).
fn saves_of(source: &Path) -> PathBuf {
    let name = source.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let in_title = source.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(TITLE));
    if in_title && (name == "saves" || name.starts_with(BACKUP_PREFIX)) {
        source.to_owned()
    } else {
        source.join(TITLE).join("saves")
    }
}

/// Copies the saves of `source` (a saves folder or a data folder) into Mandy's `data_dir`, after moving Mandy's own
/// saves to `saves-backup-<time>` beside them. Nothing is ever deleted, at the source or in Mandy's folder.
pub fn import_saves(source: &Path, data_dir: &Path) -> Result<String> {
    let from = saves_of(source);
    if !from.is_dir() {
        bail!("No saves in {}", source.display());
    }
    let title = data_dir.join(TITLE);
    let to = title.join("saves");
    let from_real = canonical(&from);
    if (to.exists() && from_real.starts_with(canonical(&to))) || canonical(data_dir).starts_with(&from_real) {
        bail!("These are already Mandy's saves.");
    }
    fs::create_dir_all(&title)?;
    let mut note = String::new();
    if to.exists() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut backup = title.join(format!("{BACKUP_PREFIX}{stamp}"));
        let mut n = 1;
        while backup.exists() {
            backup = title.join(format!("{BACKUP_PREFIX}{stamp}-{n}"));
            n += 1;
        }
        fs::rename(&to, &backup).with_context(|| format!("Backing up {}", to.display()))?;
        note = format!(" Your previous Mandy saves were kept in {}.", backup.display());
    }
    let copied = copy_tree(&from, &to).context("Copying the saves")?;
    Ok(format!("Imported {copied} save files.{note}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(5.9), Some(("series-s", "2 levels down")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(10.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(10.9), Some(("series-s", "default")));
        // From 11 GB: Series X, textures as they are.
        for gb in [11.0, 11.9, 12.0, 16.0, 24.0, 32.0] {
            assert_eq!(recommended_preset(gb), Some(("series-x", "default")), "{gb} GB");
        }
        assert_eq!(recommended_preset(0.0), None);
        let card = |gb: f64| Facts { vram_gb: gb, ..Facts::default() };
        assert!(matches!(check_preset(&card(12.0), "series-x", "").unwrap().status, Status::Ok));
        assert!(matches!(check_preset(&card(8.0), "series-x", "").unwrap().status, Status::Warn));
        assert!(matches!(check_preset(&card(8.0), "series-s", "").unwrap().status, Status::Ok));
        assert!(check_preset(&card(0.0), "series-s", "").is_none());
    }

    /// A big card left on Series S: the check warns and offers the fix.
    #[test]
    fn a_big_card_on_series_s_is_offered_series_x() {
        let card = Facts { vram_gb: 24.0, ..Facts::default() };
        let check = check_preset(&card, "series-s", "default").unwrap();
        assert_eq!(check.status, Status::Warn);
        assert_eq!(check.fix, Some("Apply recommended"));
        assert_eq!(check.detail, "Recommended for 24 GB: Series X.");
        assert_eq!(check.measured, Some(fact("{console}", [("console", "Series S".to_owned())])));
        assert_eq!(check.expected, Some(fact("{console}", [("console", "Series X".to_owned())])));
    }

    #[test]
    fn a_new_config_takes_its_console_from_the_video_memory() {
        let gib = |gb: f64| Some((gb * (1u64 << 30) as f64) as usize);
        assert_eq!(initial_console(gib(5.9)), "series-s");
        assert_eq!(initial_console(gib(8.0)), "series-s");
        assert_eq!(initial_console(gib(10.0)), "series-s");
        // A 12 GB card reports a little under 12 GiB.
        assert_eq!(initial_console(gib(11.99)), "series-x");
        assert_eq!(initial_console(gib(16.0)), "series-x");
        assert_eq!(initial_console(gib(32.0)), "series-x");
        assert_eq!(initial_console(None), "series-s");
        assert_eq!(initial_console(Some(0)), "series-s");
    }

    #[test]
    fn pagefile_values_are_read() {
        assert_eq!(parse_pagefile(r"?:\pagefile.sys"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 0 0"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096"), Pagefile::Custom(4096));
        // Several files: their maxima add up.
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 1024 2048\0D:\pagefile.sys 8192 32768"), Pagefile::Custom(34816));
        assert_eq!(parse_pagefile(""), Pagefile::None);
        // RAM and page file together reach 52 GB, with at least 4 GB of page file.
        assert_eq!(pagefile_wanted_mb(16.0), 36 * 1024);
        assert_eq!(pagefile_wanted_mb(32.0), 20 * 1024);
        assert_eq!(pagefile_wanted_mb(39.0), 13 * 1024);
        assert_eq!(pagefile_wanted_mb(64.0), 4096);
    }

    /// The free space is read on the cache folder the run uses: a LEONIDA_CACHE_DIR typed in Advanced wins.
    #[test]
    fn the_free_space_is_read_on_the_cache_folder_the_run_uses() {
        let mut config = Config::default();
        config.paths.cache_dir = PathBuf::from(r"C:\configured");
        config.launch.advanced = r"LEONIDA_CACHE_DIR=D:\typed".to_owned();
        let mut asked = None;
        let check = memory_for(&Facts::default(), &config, |path| {
            asked = Some(path.to_owned());
            Some(42.0)
        });
        assert_eq!(asked, Some(PathBuf::from(r"D:\typed")));
        assert_eq!(check.measured, Some(fact("{free} GB free", [("free", "42".into())])));
    }

    #[test]
    fn checks_say_what_they_measured_and_expect() {
        let off = hags_check("t", Some(1));
        assert_eq!(off.measured, Some(fact("Off", [])));
        assert_eq!(off.expected, Some(fact("On or Windows default", [])));
        let memory = check_memory(&Facts { ram_gb: 31.8, ..Facts::default() }, Path::new(""), |_| None);
        assert_eq!(memory.measured, Some(fact("{ram} GB RAM", [("ram", "32".into())])));
        let files = check_game_files(Path::new("Z:/no/such/folder"), "");
        assert_eq!(files.measured, Some(fact("{found} of {all} files", [("found", "0".into()), ("all", "109".into())])));
        assert!(matches!(files.status, Status::Warn));
        assert!(check_game_files(Path::new(""), "").measured.is_none());
        assert!(matches!(check_game_files(Path::new("Z:/x"), "LEONIDA_SKIP_FILE_CHECK=1").status, Status::Info));
        // Serialized as the interface reads it: a template and its values.
        let json = serde_json::to_string(&fact("{gb} GB", [("gb", "8".into())])).unwrap();
        assert_eq!(json, r#"{"text":"{gb} GB","vars":{"gb":"8"}}"#);
    }

    #[test]
    fn hags_warns_only_when_turned_off() {
        assert!(matches!(hags_check("t", Some(1)).status, Status::Warn));
        assert!(matches!(hags_check("t", Some(2)).status, Status::Ok));
        assert!(matches!(hags_check("t", None).status, Status::Ok));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_swap_and_max_map_count_checks_cover_all_states() {
        let gib = |n: u64| n * (1u64 << 30);
        let no_swap = crate::linux::SwapInfo { ram_bytes: gib(32), ..Default::default() };
        let res = check_swap(&no_swap);
        assert_eq!(res.status, Status::Bad);
        assert_eq!(res.fix, Some("Create swapfile"));

        let low_total = crate::linux::SwapInfo {
            ram_bytes: gib(16),
            swap_total_bytes: gib(8),
            zram_bytes: gib(8),
            ..Default::default()
        };
        assert_eq!(check_swap(&low_total).status, Status::Warn);

        let strict = crate::linux::SwapInfo {
            ram_bytes: gib(32),
            swap_total_bytes: gib(32),
            zram_bytes: gib(32),
            overcommit_memory: Some(2),
            ..Default::default()
        };
        assert_eq!(check_swap(&strict).status, Status::Warn);

        let ok = crate::linux::SwapInfo {
            ram_bytes: gib(32),
            swap_total_bytes: gib(48),
            zram_bytes: gib(30),
            disk_swap_bytes: gib(18),
            overcommit_memory: Some(0),
        };
        assert_eq!(check_swap(&ok).status, Status::Ok);

        assert_eq!(check_max_map_count(Some(65_530)).status, Status::Bad);
        assert_eq!(check_max_map_count(Some(524_288)).status, Status::Warn);
        assert_eq!(check_max_map_count(Some(1_048_576)).status, Status::Ok);
        assert_eq!(check_max_map_count(None).status, Status::Info);
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\\GraphicsDrivers\r\n    HwSchMode    REG_DWORD    0x2\r\n\r\n";
        assert_eq!(parse_reg_value(text, "HwSchMode").as_deref(), Some("0x2"));
        assert_eq!(dword("0x2"), Some(2));
        let text = "    F:\\Games\\leonida.exe    REG_SZ    GpuPreference=2;\r\n";
        assert_eq!(parse_reg_value(text, "F:\\Games\\leonida.exe").as_deref(), Some("GpuPreference=2;"));
    }

    #[test]
    fn nvidia_versions_come_from_the_umd_version() {
        // 32.0.15.7216
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(nvidia_version(umd), (572, 16));
        // 32.0.16.2147 → 621.47
        assert_eq!(nvidia_version((32u64 << 48) | (16 << 16) | 2147), (621, 47));
    }

    /// A hand-made slot header: a 296-byte blob with `title` in UTF-16LE from byte 36 (nothing of the game's).
    fn header(title: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; 296];
        bytes[0] = 6;
        for (i, unit) in title.encode_utf16().enumerate() {
            bytes[36 + 2 * i..38 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    /// Writes version `v` of the story slot `SARC<name>` into `saves`, its files dated `secs`, its header titled
    /// `title`.
    fn version(saves: &Path, name: &str, v: u32, secs: u64, title: &[u8]) {
        version_with(saves, name, v, secs, title, b"save");
    }

    /// [`version`] with `data` as its data blob (`0`).
    fn version_with(saves: &Path, name: &str, v: u32, secs: u64, title: &[u8], data: &[u8]) {
        let dir = saves.join("0009000000000001").join("t").join(format!("SARC{name}~x")).join(format!("v{v}"));
        fs::create_dir_all(&dir).unwrap();
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        for (file, bytes) in [("0", data), ("1", title), ("manifest", &b"m"[..])] {
            fs::write(dir.join(file), bytes).unwrap();
            fs::File::options().write(true).open(dir.join(file)).and_then(|f| f.set_modified(time)).unwrap();
        }
    }

    /// Writes one story slot (`SARC*`) dated `secs` into `saves` (a `7952987A\saves` or a `saves-backup-*`).
    fn slot(saves: &Path, name: &str, secs: u64) {
        version(saves, name, 1, secs, &header("Test slot"));
    }

    fn saves_in(data: &Path) -> PathBuf {
        data.join(TITLE).join("saves")
    }

    #[test]
    fn saves_import_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let leonida = temp.path().join("leonida").join("data");
        slot(&saves_in(&leonida), "0001", 1_700_000_000);
        let mandy = temp.path().join("mandy");
        let own = saves_in(&mandy).join("old");
        fs::create_dir_all(&own).unwrap();

        let found = find_saves(&mandy, Some(&leonida), &SaveSearch::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].slots, 1);
        assert_eq!(found[0].kind, SaveKind::Chosen);

        let message = import_saves(&found[0].saves_dir, &mandy).unwrap();
        assert!(message.contains("Imported 3"), "{message}");
        assert!(saves_in(&mandy).join("0009000000000001").is_dir());
        // Nothing deleted: the source is whole, Mandy's own saves are set aside.
        assert!(saves_in(&leonida).join("0009000000000001").is_dir());
        let backups: Vec<_> = fs::read_dir(mandy.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(BACKUP_PREFIX))
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].path().join("old").is_dir());
        // A data folder is still accepted as the source.
        assert!(import_saves(&leonida, &mandy).unwrap().contains("Imported 3"));
    }

    /// Every place is found with its kind and name, the newest save first; Mandy's own folder is left out and a
    /// folder reached twice is listed once, under its first name.
    #[test]
    fn saves_are_found_in_every_place() {
        let temp = tempfile::tempdir().unwrap();
        let at = |p: &str| temp.path().join(p);
        let search = SaveSearch {
            local_app_data: Some(at("Local")),
            app_data: Some(at("Roaming")),
            launcher_base: Some(at("Roaming/app.mandy.launcher")),
            game_dir: Some(at("Game")),
            nearby: vec![at("Game"), at("Games"), at("C/Mandy")],
            roots: vec![at("Documents"), at("Documents/Leonida-beta"), at("D")],
        };
        let current = at("Mandy2/data");
        slot(&saves_in(&current), "0001", 1_700_000_900);
        slot(&current.join(TITLE).join("saves-backup-1700000000"), "0001", 1_600_000_000);
        slot(&saves_in(&at("Local/Leonida/d3d12/data")), "0001", 1_700_000_500);
        slot(&saves_in(&at("Roaming/app.skuza.vodka/data")), "0001", 1_700_000_700);
        slot(&saves_in(&at("Roaming/app.skuza.vodka/data")), "0002", 1_700_000_100);
        slot(&saves_in(&at("Game/data")), "0001", 1_700_000_300);
        slot(&saves_in(&at("Roaming/app.mandy.launcher/data")), "0001", 1_700_000_200);
        slot(&saves_in(&at("Documents/Leonida-beta/data")), "0001", 1_700_000_800);
        slot(&saves_in(&at("Documents/Leonida-beta/data-dada")), "0001", 1_700_000_400);
        slot(&saves_in(&at("D/Old/Larp/data")), "0001", 1_700_000_600);
        // Another port's, in AppData: named by its folder.
        slot(&saves_in(&at("Roaming/SomeOtherPort/data")), "0001", 1_700_000_850);
        slot(&saves_in(&at("Local/Leonida/d3d12-x/data")), "0001", 1_700_000_250);
        // Beside the game (its parent's subfolders) and in Mandy's install folder: their data* folders.
        slot(&saves_in(&at("Games/Port/data2")), "0001", 1_700_000_450);
        slot(&saves_in(&at("C/Mandy/data-old")), "0001", 1_700_000_350);
        // Not taken in AppData: a browser's folder, a cache.
        slot(&saves_in(&at("Roaming/Google/x/data")), "0001", 1_700_000_000);
        slot(&saves_in(&at("Local/SomeCache/data")), "0001", 1_700_000_000);
        // Not taken: no SARC slot, a build folder, inside a git checkout, deeper than four levels.
        fs::create_dir_all(saves_in(&at("Documents/Empty/data")).join("0009000000000001")).unwrap();
        slot(&saves_in(&at("Documents/repo/target/data")), "0001", 1_700_000_000);
        fs::create_dir_all(at("Documents/checkout/.git")).unwrap();
        slot(&saves_in(&at("Documents/checkout/old/data")), "0001", 1_700_000_000);
        slot(&saves_in(&at("D/a/b/c/d/data")), "0001", 1_700_000_000);
        // Mandy's own folder reached by the disk walk too: still left out.
        let search = SaveSearch { roots: [search.roots.clone(), vec![at("Mandy2")]].concat(), ..search };

        let found = find_saves(&current, None, &search);
        let seen: Vec<(SaveKind, &str, usize, u64)> =
            found.iter().map(|s| (s.kind, s.label.as_str(), s.slots, s.newest)).collect();
        assert_eq!(
            seen,
            [
                (SaveKind::Folder, "SomeOtherPort", 1, 1_700_000_850),
                (SaveKind::Folder, "Leonida-beta", 1, 1_700_000_800),
                (SaveKind::Vodka, "", 2, 1_700_000_700),
                (SaveKind::Folder, "Larp", 1, 1_700_000_600),
                (SaveKind::Mandy15, "", 1, 1_700_000_500),
                (SaveKind::Folder, "Port\\data2", 1, 1_700_000_450),
                (SaveKind::Folder, "Leonida-beta\\data-dada", 1, 1_700_000_400),
                (SaveKind::Folder, "Mandy\\data-old", 1, 1_700_000_350),
                (SaveKind::Vodka, "", 1, 1_700_000_300),
                (SaveKind::Folder, "Leonida\\d3d12-x", 1, 1_700_000_250),
                (SaveKind::Mandy2, "", 1, 1_700_000_200),
                (SaveKind::MandyCopy, "", 1, 1_600_000_000),
            ]
        );
        let copy = found.iter().find(|s| s.kind == SaveKind::MandyCopy).unwrap();
        assert_eq!(copy.copied, 1_700_000_000);
        assert_eq!(copy.saves_dir, current.join(TITLE).join("saves-backup-1700000000"));
        assert_eq!(found[0].saves_dir, saves_in(&at("Roaming/SomeOtherPort/data")));
        assert_eq!(found[2].saves_dir, saves_in(&at("Roaming/app.skuza.vodka/data")));

        // The chosen folder, given as the folder above `data`: listed once, under the name it was first found with.
        let again = find_saves(&current, Some(&at("Documents/Leonida-beta")), &search);
        assert_eq!(again.len(), found.len());
        assert!(again.iter().any(|s| s.kind == SaveKind::Folder && s.label == "Leonida-beta"));
        assert!(again.iter().all(|s| s.kind != SaveKind::Chosen));
        // Given as Mandy's own folder: nothing more.
        assert_eq!(find_saves(&current, Some(&current), &search).len(), found.len());
    }

    /// A copy set aside by an import can be imported back; the current saves are set aside in turn, and the copy
    /// stays where it is.
    #[test]
    fn a_copy_of_mandys_saves_imports_back() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join("data");
        slot(&saves_in(&current), "0002", 1_700_000_900);
        let copy = current.join(TITLE).join("saves-backup-1700000000");
        slot(&copy, "0001", 1_600_000_000);
        let found = find_saves(&current, None, &SaveSearch::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, SaveKind::MandyCopy);
        import_saves(&found[0].saves_dir, &current).unwrap();
        assert!(copy.join("0009000000000001").join("t").join("SARC0001~x").is_dir());
        assert!(saves_in(&current).join("0009000000000001").join("t").join("SARC0001~x").is_dir());
        let backups = fs::read_dir(current.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(BACKUP_PREFIX))
            .count();
        assert_eq!(backups, 2);
        // Mandy's own saves are refused as a source.
        assert!(import_saves(&saves_in(&current), &current).is_err());
        assert!(import_saves(&current, &current).is_err());
    }

    /// The version numbers do not follow the dates: the newest version by date is shown and is the only one
    /// imported; the source keeps both.
    #[test]
    fn only_the_newest_version_of_a_slot_is_imported() {
        let temp = tempfile::tempdir().unwrap();
        let other = temp.path().join("other");
        version(&saves_in(&other), "0001", 1, 1_700_000_200, &header("(Auto) Newer"));
        version(&saves_in(&other), "0001", 2, 1_700_000_100, &header("(Auto) Older"));
        let found = find_saves(&temp.path().join("mandy"), Some(&other), &SaveSearch::default());
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].slots, found[0].newest), (1, 1_700_000_200));
        assert_eq!((found[0].title.as_deref(), found[0].auto), (Some("Newer"), true));

        let mandy = temp.path().join("mandy");
        import_saves(&found[0].saves_dir, &mandy).unwrap();
        let container = |data: &Path| saves_in(data).join("0009000000000001").join("t").join("SARC0001~x");
        let versions = |dir: PathBuf| {
            let mut names: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        assert_eq!(versions(container(&mandy)), ["v1"]);
        assert_eq!(fs::read(container(&mandy).join("v1").join("1")).unwrap(), header("(Auto) Newer"));
        assert_eq!(versions(container(&other)), ["v1", "v2"]);
    }

    /// A header that does not read as a short line of text gives no title; the source is still listed.
    #[test]
    fn an_unreadable_title_is_left_out() {
        let temp = tempfile::tempdir().unwrap();
        let mut broken = header("");
        broken[36..38].copy_from_slice(&0xD800u16.to_le_bytes()); // a lone surrogate
        let mut control = header("x");
        control[38] = 7;
        for (i, (name, bytes)) in [("a", broken), ("b", control), ("c", vec![1, 2, 3]), ("d", header("Pêche ✓"))].into_iter().enumerate() {
            let data = temp.path().join(name);
            version(&saves_in(&data), "0001", 1, 1_700_000_000 + i as u64, &bytes);
            let found = find_saves(&temp.path().join("mandy"), Some(&data), &SaveSearch::default());
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!(found[0].title.as_deref(), (name == "d").then_some("Pêche ✓"), "{name}");
            assert!(!found[0].auto, "{name}");
        }
    }

    /// The "(Auto)" the game writes before an autosave's title is taken off the title, with or without the space after
    /// it, and kept as `auto`; a title without it is left as it is.
    #[test]
    fn the_auto_prefix_is_taken_off_the_title() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            ("(Auto) Prologue", Some("Prologue"), true),
            ("(Auto)Prologue", Some("Prologue"), true),
            ("(AUTO) Prologue", Some("Prologue"), true),
            ("(Auto)", None, true),
            ("Prologue (Auto)", Some("Prologue (Auto)"), false),
            ("Prologue", Some("Prologue"), false),
            ("(Autre) Prologue", Some("(Autre) Prologue"), false),
        ];
        for (i, (header_title, title, auto)) in cases.into_iter().enumerate() {
            let data = temp.path().join(format!("s{i}"));
            version(&saves_in(&data), "0001", 1, 1_700_000_000, &header(header_title));
            let found = find_saves(&temp.path().join("mandy"), Some(&data), &SaveSearch::default());
            assert_eq!((found[0].title.as_deref(), found[0].auto), (title, auto), "{header_title}");
            assert_eq!(current_save(&data), CurrentSave { slots: 1, newest: 1_700_000_000, title: title.map(Into::into), auto });
        }
    }

    /// The save in use is Mandy's own; a source holding the same story saves (the newest version of each slot has the
    /// same content, whatever the dates and the older versions) is marked current, another one is not.
    #[test]
    fn the_save_in_use_is_known_by_its_content() {
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        assert_eq!(current_save(&mandy), CurrentSave::default());
        version_with(&saves_in(&mandy), "0001", 1, 1_700_000_500, &header("(Auto) Chapter"), b"same");
        assert_eq!(
            current_save(&mandy),
            CurrentSave { slots: 1, newest: 1_700_000_500, title: Some("Chapter".into()), auto: true }
        );

        let same = temp.path().join("same");
        version_with(&saves_in(&same), "0001", 3, 1_700_000_100, &header("(Auto) Chapter"), b"same");
        version_with(&saves_in(&same), "0001", 9, 1_600_000_000, &header("Old"), b"older");
        let other = temp.path().join("other");
        version_with(&saves_in(&other), "0001", 1, 1_700_000_500, &header("(Auto) Chapter"), b"another");
        let more = temp.path().join("more");
        version_with(&saves_in(&more), "0001", 1, 1_700_000_500, &header("(Auto) Chapter"), b"same");
        version_with(&saves_in(&more), "0002", 1, 1_700_000_500, &header("(Auto) Chapter"), b"same");
        let current = |dir: &Path| find_saves(&mandy, Some(dir), &SaveSearch::default())[0].current;
        assert!(current(&same));
        assert!(!current(&other));
        assert!(!current(&more));
        // Without a save of its own, Mandy has none in use.
        let empty = temp.path().join("empty");
        assert!(!find_saves(&empty, Some(&same), &SaveSearch::default())[0].current);
    }

    /// What the search finds on the PC it runs on (read only): `cargo test -- --ignored --nocapture saves_on_this_pc`.
    #[test]
    #[ignore]
    fn saves_on_this_pc() {
        let base = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("app.mandy.launcher"));
        // Read as it is (Config::load may write the file back).
        let config: Option<crate::config::Config> = base
            .as_deref()
            .and_then(|b| fs::read(b.join("launcher-config.json")).ok())
            .and_then(|bytes| serde_json::from_slice(crate::settings::without_bom(&bytes)).ok());
        let game = config.as_ref().map(|c| c.paths.game_dir.clone());
        let install = config.as_ref().map(|c| c.install_dir.clone()).filter(|d| !d.as_os_str().is_empty());
        let current = config.map(|c| c.paths.data_dir).unwrap_or_default();
        let search = SaveSearch::of_this_pc(base, game, install);
        let timed = |what: &str, roots: &[PathBuf], per_root: usize, skip: fn(&str) -> bool| {
            let t = std::time::Instant::now();
            let n = walk_for_saves(roots, per_root, skip).len();
            println!("{what} {:?}: {n} found, {:.2} s", roots, t.elapsed().as_secs_f64());
        };
        for root in search.app_data.iter().chain(&search.local_app_data) {
            timed("app", std::slice::from_ref(root), APP_FOLDERS_PER_ROOT, skip_in_app_data);
        }
        for root in &search.roots {
            timed("root", std::slice::from_ref(root), FOLDERS_PER_ROOT, |_| false);
        }
        println!("nearby {:?}", search.nearby);
        let started = std::time::Instant::now();
        let found = find_saves(&current, None, &search);
        println!("current: {} ({:.1} s) {:?}", current.display(), started.elapsed().as_secs_f64(), current_save(&current));
        for s in found {
            println!(
                "{}{:?} {:?} {:?}{} slots={} newest={} copied={} {}",
                if s.current { "[in use] " } else { "" },
                s.kind,
                s.label,
                s.title,
                if s.auto { " (auto)" } else { "" },
                s.slots,
                s.newest,
                s.copied,
                s.saves_dir.display()
            );
        }
    }
}
