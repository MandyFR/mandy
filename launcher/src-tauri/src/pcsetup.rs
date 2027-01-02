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

use crate::{
    config::Config,
    moves::Moves,
    page_file::{self, Short, Why},
    process::command,
    rebar,
};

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
    pub(crate) vendor: u32,
    device: u32,
    pub(crate) vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Human-readable driver string on Linux (e.g. "Mesa 26.3.2" or "575.51.02").
    #[cfg(target_os = "linux")]
    driver_label: Option<String>,
    /// Whether Vulkan hardware ray tracing extensions are advertised (Linux).
    #[cfg(target_os = "linux")]
    has_rt: Option<bool>,
    /// Hardware (non-software) adapters.
    adapters: usize,
    /// What the system has of the PC's memory.
    pub(crate) ram_gb: f64,
    /// What is in the PC by its firmware; 0 where that does not say.
    installed_gb: f64,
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
                facts.device = desc.DeviceId;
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
    facts.installed_gb = crate::memory::detect().iter().map(|module| module.capacity_bytes).sum::<u64>() as f64 / (1u64 << 30) as f64;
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

/// (No figure for the card's memory: it is the Mac's.)
#[cfg(target_os = "macos")]
pub(crate) fn facts() -> Facts {
    let (chip, memory, _) = crate::mac::this_mac();
    Facts { gpu: chip.clone().unwrap_or_default(), adapters: 1, ram_gb: *memory as f64 / (1u64 << 30) as f64, ..Facts::default() }
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
pub(crate) fn nvidia_version(umd: u64) -> (u32, u32) {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    let joined = (c % 10) * 10000 + d;
    (joined / 100, joined % 100)
}

/// The oldest NVIDIA driver the Setup tab is happy with. Linux has numbers of its own: 595.45.04 is the first there with
/// the descriptor heap vkd3d-proton runs the game with (`linux.rs`), and vkd3d-proton asks for the 595 series.
const MIN_NVIDIA_DRIVER: (u32, u32) = if cfg!(target_os = "linux") { (595, 45) } else { (572, 16) };
/// What an older one is replaced for.
const NEWER_NVIDIA_DRIVER_FOR: &str = if cfg!(target_os = "linux") {
    "Proton's Direct3D 12 needs it for the game's shaders"
} else {
    "for DLSS 4 / Frame Generation and fewer driver resets"
};

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

pub(crate) const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const GPU_PREFS_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
pub(crate) enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Fixed sizes: the maxima of all the files, added up, in MB.
    Custom(u64),
}

pub(crate) fn parse_pagefile(data: &str) -> Pagefile {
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

/// `short` is what PLAY warns of (`page_file.rs`): a setting that is right may not be enough, or not in use yet.
fn check_pagefile(facts: &Facts, state: Option<Pagefile>, short: Option<&Short>) -> Check {
    let title = "Windows pagefile";
    let wanted_mb = pagefile_wanted_mb(facts.ram_gb);
    let expected = fact("System managed or {gb} GB", [("gb", wanted_mb.div_ceil(1024).to_string())]);
    let measured = match &state {
        Some(Pagefile::Managed) => Some(fact("System managed", [])),
        Some(Pagefile::Custom(mb)) => Some(fact("Up to {gb} GB", [("gb", (mb / 1024).to_string())])),
        Some(Pagefile::None) => Some(fact("Off", [])),
        None => None,
    };
    match short {
        Some(Short { why: Why::Restart, .. }) => {
            return Check::new("pagefile", title, Status::Warn, "Changed: Windows uses it once it is restarted.");
        }
        Some(Short { why: Why::Drive, has, needed, drive }) => {
            let gb = |bytes: &u64| (bytes >> 30).to_string();
            return Check::new("pagefile", title, Status::Warn, format!("Drive {drive} has too little room for it.")).facts(
                Some(fact("Limited by drive {drive}: {gb} GB at most with the RAM", [("drive", drive.clone()), ("gb", gb(has))])),
                fact("{gb} GB", [("gb", gb(needed))]),
            );
        }
        _ => {}
    }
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
    // Linux does not always say it (a processor's graphics, no vulkaninfo): nothing is said of it then, not 0 GB.
    let unknown = cfg!(target_os = "linux") && facts.vram_gb == 0.0;
    let vram = if unknown { facts.gpu.clone() } else { format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb) };
    let measured = if unknown {
        fact("{name}", [("name", facts.gpu.clone())])
    } else {
        fact("{gpu} · {gb} GB", [("gpu", facts.gpu.clone()), ("gb", format!("{:.0}", facts.vram_gb))])
    };
    let check = match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        // A note, not a problem: the AMD forms (2.0.3, 2.0.5) let Radeon players start the game.
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Info,
            format!("{vram}. AMD Radeon support is experimental: the game can start, but we tune and test on NVIDIA. Your logs help us."),
        ),
        0x8086 => Check::new("gpu", title, Status::Info, format!("{vram}. Intel Arc support is experimental: the game can start. Your logs help us.")),
        _ => Check::new("gpu", title, Status::Warn, format!("{vram}. Mandy is tuned and tested on NVIDIA only.")),
    };
    if facts.vendor == 0x1002 {
        // The row shows what was measured, not the check's detail: the note goes there, and nothing is "expected".
        let gb = format!("{:.0}", facts.vram_gb);
        let mut check = check;
        if unknown {
            check.measured = Some(fact(
                "{gpu} · AMD support is experimental: the game can start, and your logs help us",
                [("gpu", facts.gpu.clone())],
            ));
            return check;
        }
        check.measured = Some(fact(
            "{gpu} · {gb} GB · AMD support is experimental: the game can start, and your logs help us",
            [("gpu", facts.gpu.clone()), ("gb", gb)],
        ));
        return check;
    }
    if facts.vendor == 0x8086 {
        let gb = format!("{:.0}", facts.vram_gb);
        let mut check = check;
        if unknown {
            check.measured = Some(fact(
                "{gpu} · Intel Arc support is experimental: the game can start, and your logs help us",
                [("gpu", facts.gpu.clone())],
            ));
            return check;
        }
        check.measured = Some(fact(
            "{gpu} · {gb} GB · Intel Arc support is experimental: the game can start, and your logs help us",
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
            format!("{detail} Older than {}.{:02}: update {NEWER_NVIDIA_DRIVER_FOR}.", MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1),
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
        // (Advice, not a problem: another profile is the player's own choice, which PLAY's status line and the badge do not count.)
        Check::new("preset", title, Status::Info, format!("Recommended for {:.0} GB: {wanted}.", facts.vram_gb))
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

/// What Windows is to keep for a program with more than one GPU to choose from, in the place of `now`: High performance, beside what else the player has
/// set there (Auto HDR and the like). None where it says that already, or names one card, which the player has chosen in Windows' settings.
fn preference_to_write(now: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = now.unwrap_or_default().split(';').map(str::trim).filter(|part| !part.is_empty()).collect();
    if parts.contains(&"GpuPreference=2") || parts.iter().any(|part| names_a_card(part)) {
        return None;
    }
    let others = parts.into_iter().filter(|part| !part.starts_with("GpuPreference="));
    Some(others.chain(["GpuPreference=2"]).map(|part| format!("{part};")).collect())
}

/// Whether a preference is for one card by its name.
fn names_a_card(preference: &str) -> bool {
    preference.contains("SpecificAdapter=")
}

/// Before PLAY, as Mandy did: Windows told to run leonida.exe on the High performance GPU (the per-user
/// preference, no administrator), so a laptop or a PC with two GPUs never starts it on the integrated one. Only
/// written when it says something else and names no card of the player's choice; on a single-GPU PC Windows has nothing to choose and ignores it.
/// Returns whether it was written now.
pub(crate) fn ensure_gpu_preference(exe: &Path) -> bool {
    if !exe.is_file() {
        return false;
    }
    let Some(preference) = preference_to_write(gpu_pref_value(exe).as_deref()) else { return false };
    command("reg.exe")
        .args(["add", GPU_PREFS_KEY, "/v", &exe.to_string_lossy(), "/t", "REG_SZ", "/d", &preference, "/f"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn check_gpu_preference(facts: &Facts, exe: &Path) -> Option<Check> {
    if facts.adapters < 2 || !exe.is_file() {
        return None;
    }
    let set = gpu_pref_value(exe);
    // (A card the player has named in Windows' settings is their choice: nothing to say.)
    if set.as_deref().is_some_and(names_a_card) {
        return None;
    }
    let title = "GPU used by leonida.exe";
    let expected = fact("High performance", []);
    Some(if set.is_some_and(|v| v.contains("GpuPreference=2")) {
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

const GAME_BAR_KEY: &str = r"HKCU\Software\Microsoft\GameBar";

/// Windows' Game Mode, which keeps updates and other programs from the processor while a game is played. No row unless the
/// player has turned it off, and then it is told, not counted as something to fix: it may have been on purpose.
fn game_mode_check(on: Option<u32>) -> Option<Check> {
    (on == Some(0)).then(|| {
        Check::new(
            "gamemode",
            "Windows Game Mode",
            Status::Info,
            "Turned off. Turned on, Windows leaves more of the processor to the game and starts no update while you play.",
        )
        .fix("Turn on", false, false)
    })
}

/// Resizable BAR for this card (`rebar.rs`); a card that never had it is told so, and that the game runs. Off is told, not counted as something to
/// fix: only the PC's own firmware turns it on, and not every motherboard can. But an Arc card is made for it: one of a
/// player's had 2 frames a second without, where another of its model had 20. There it is a warning.
fn check_rebar(vendor: u32, state: Option<rebar::State>) -> Option<Check> {
    let title = "Resizable BAR";
    Some(match state? {
        rebar::State::On => Check::new("rebar", title, Status::Ok, "On."),
        rebar::State::Unknown => Check::new("rebar", title, Status::Info, "Could not be read."),
        rebar::State::Off if vendor == 0x8086 => Check::new(
            "rebar",
            title,
            Status::Warn,
            "Off, and Arc cards need it: without it the game can run at a few frames a second. Turn on “Above 4G Decoding” and “Re-Size BAR Support” in the PC's BIOS.",
        ),
        rebar::State::Off => Check::new(
            "rebar",
            title,
            Status::Info,
            "Off. It is turned on in the PC's BIOS, often with “Above 4G Decoding”: the game then reaches all of the card's memory at once, which is faster.",
        ),
        rebar::State::Never => Check::new(
            "rebar",
            title,
            Status::Info,
            "This card does not have it: GeForce cards have it from the RTX 30 on. The game runs without it, but it can be slower. There is nothing to turn on.",
        ),
        rebar::State::OldWindows => Check::new(
            "rebar",
            title,
            Status::Info,
            "On, but this Windows is too old for the game to use it: it takes Windows 11 24H2 or later.",
        ),
    })
}

/// The microcode in which Intel corrected the instability of its desktop processors of the 13th and 14th generation; a
/// lower one asks them for too high a voltage.
const MICROCODE_CORRECTED: u32 = 0x12B;

/// Whether `cpu` is one of the 24 models Intel lists as concerned, by Windows' name for it. Laptops' (HX, H) and the
/// smaller ones (T, i5-13600) are not.
fn unstable_intel(cpu: &str) -> bool {
    const MODELS: [(&str, &[&str]); 3] =
        [("i9", &["900", "900F", "900K", "900KF", "900KS"]), ("i7", &["700", "700F", "700K", "700KF", "790F"]), ("i5", &["600K", "600KF"])];
    cpu.contains("Intel")
        && cpu.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').filter_map(|word| word.split_once('-')).any(|(family, model)| {
            let rest = model.strip_prefix("13").or_else(|| model.strip_prefix("14"));
            MODELS.iter().any(|(of, models)| *of == family && rest.is_some_and(|rest| models.contains(&rest)))
        })
}

/// The number in Windows' "Update Revision" as `reg query` prints it: four bytes, or eight with the number in the last
/// four, the lowest first.
fn microcode_of(data: &str) -> Option<u32> {
    let data = data.trim();
    if !data.is_ascii() || !matches!(data.len(), 8 | 16) {
        return None;
    }
    u32::from_str_radix(&data[data.len() - 8..], 16).ok().map(u32::swap_bytes)
}

/// Told, once it is sure: a processor that fails by itself looks like a fault of the game. Nothing is changed from here, and
/// no row where the microcode is the corrected one or could not be read.
fn check_microcode(cpu: Option<&str>, microcode: Option<u32>) -> Option<Check> {
    let now = microcode.filter(|n| (1..MICROCODE_CORRECTED).contains(n))?;
    cpu.filter(|cpu| unstable_intel(cpu))?;
    let version = |n: u32| [("version", format!("0x{n:X}"))];
    Some(
        Check::new(
            "microcode",
            "Processor microcode (Intel)",
            Status::Info,
            "This processor is one of Intel's 13th and 14th generation that can become unstable until it is corrected, and a game that closes by itself is a usual sign. The correction is in a BIOS update of the motherboard's or PC's maker.",
        )
        .facts(Some(fact("Microcode {version}", version(now))), fact("{version} or newer", version(MICROCODE_CORRECTED))),
    )
}

/// Whether Windows was started with `useplatformtick` (`bcdedit`), by its "SystemStartOptions".
fn platform_tick(options: &str) -> bool {
    options.split_whitespace().any(|o| o.trim_start_matches('/').split('=').next().is_some_and(|name| name.eq_ignore_ascii_case("USEPLATFORMTICK")))
}

/// Told where it is so: a wait of 1 ms took a player's PC 7.4 ms with it, and a quarter of the sound was missing. Nothing is changed from here.
fn check_platform_tick(options: Option<&str>) -> Option<Check> {
    options.filter(|options| platform_tick(options))?;
    Some(
        Check::new(
            "platform_tick",
            "Windows timers",
            Status::Warn,
            "Windows was told to run its timers from a slow clock (useplatformtick, a \"tweak\" some guides give). They can fire several milliseconds late then: the sound may have gaps, and frames may come unevenly. To undo it, open the Command Prompt as administrator, run bcdedit /deletevalue useplatformtick and restart Windows.",
        )
        .facts(Some(fact("On", [])), fact("Off", [])),
    )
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
    } else if crate::diagnostics::not_the_game(&problems) {
        Check::new("gamefiles", title, Status::Bad, format!("The game is not in this folder: {} files are missing.", problems.len()))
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

/// The drive the game's folder is on (`drive.rs`); no row where it does not say what it is. One player's took two seconds
/// and more for what those of 48 others had in a few thousandths of one, and the textures were blurred.
fn check_drive(kind: Option<crate::drive::Kind>) -> Option<Check> {
    use crate::drive::Kind;
    let title = "Drive of the game";
    Some(match kind? {
        Kind::Ssd => Check::new("drive", title, Status::Ok, "On an SSD.").facts(Some(fact("SSD", [])), fact("SSD", [])),
        Kind::Usb => Check::new(
            "drive",
            title,
            Status::Info,
            "On a USB drive: many are too slow for this game, and textures then stay blurred or roads are missing. If you see that, move the game's folder to an SSD inside the PC, then choose it in Settings → Game & Paths.",
        )
        .facts(Some(fact("USB drive", [])), fact("SSD", [])),
        Kind::HardDisk => Check::new(
            "drive",
            title,
            Status::Warn,
            "On a hard disk: the game's files come from it seconds late, so textures stay blurred and even roads can be missing. Move the game's folder to an SSD, then choose it in Settings → Game & Paths.",
        )
        .facts(Some(fact("Hard disk", [])), fact("SSD", [])),
    })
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

fn free_gb(path: &Path) -> Option<f64> {
    crate::selfinstall::free_bytes(path).map(|b| b as f64 / (1u64 << 30) as f64)
}

/// The memory and disk check for a run of `config`, the free space read with `free` (`free_gb`) on the cache folder a
/// run uses ([`crate::process::run_cache_dir`]).
fn memory_for(facts: &Facts, config: &Config, free: impl FnOnce(&Path) -> Option<f64>) -> Check {
    check_memory(facts, &crate::process::run_cache_dir(config), free)
}

/// Whether the card is inside the processor and has what Windows lacks of the PC's memory. (What a fault or a setting keeps from
/// Windows is not the card's: it has to be as much as the card says it has, but for what the firmware holds.) A card of its own has
/// its own memory: one of NVIDIA's is that, and so may be one of two. And of 16 GB too little is left, whatever the card has of them.
fn lends_to_the_card(facts: &Facts) -> bool {
    let missing = facts.installed_gb - facts.ram_gb;
    facts.adapters == 1
        && facts.vendor != 0x10de
        && facts.installed_gb > 20.0
        && facts.ram_gb > 0.0
        && missing >= 1.0
        && (missing - facts.vram_gb).abs() < 1.0
}

/// Beside such a card this is enough for Windows and the game. (Nobody measured where it begins to be too little: an ROG Xbox Ally X
/// keeps 14 of its 24 GB with 10 for the card. A PC with 16 GB is told as before, whatever it lends.)
const ENOUGH_BESIDE_THE_CARD_GB: f64 = 12.0;

fn check_memory(facts: &Facts, cache_dir: &Path, free: impl FnOnce(&Path) -> Option<f64>) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    let ram = (facts.ram_gb > 0.0).then(|| format!("{:.0}", facts.ram_gb));
    let lent = facts.ram_gb >= ENOUGH_BESIDE_THE_CARD_GB && lends_to_the_card(facts);
    let mut free_text = None;
    if lent {
        notes.push(format!("{:.0} GB RAM, {:.0} GB of it for the card.", facts.installed_gb, facts.vram_gb));
    } else if facts.ram_gb > 0.0 {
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
    let shared = || [("ram", format!("{:.0}", facts.installed_gb)), ("card", format!("{:.0}", facts.vram_gb))];
    let measured = match (ram, free_text) {
        (_, Some(free)) if lent => {
            let [ram, card] = shared();
            Some(fact("{ram} GB RAM, {card} GB of it for the card · {free} GB free", [ram, card, ("free", free)]))
        }
        (_, None) if lent => Some(fact("{ram} GB RAM, {card} GB of it for the card", shared())),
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
    let expected = fact("Proton {version} or newer, or Wine", [("version", crate::linux::MIN_PROTON.to_string())]);
    // What the next start downloads comes before what is there: umu-run alone runs nothing.
    let runner = if crate::proton_setup::wants_proton(config) { None } else { crate::linux::detect_runner(config) };
    match runner {
        Some(runner) if crate::linux::is_too_old(&runner) => Check::new(
            "runner",
            title,
            Status::Warn,
            format!("{}, chosen in Settings, is older than Proton {}: the game may not start.", runner.label, crate::linux::MIN_PROTON),
        )
        .facts(Some(fact("{name}", [("name", runner.label)])), expected),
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
            Status::Warn,
            "No Proton of version 11 or newer on this PC yet. Mandy downloads GE-Proton and umu-launcher by itself before the first start (about 600 MB).",
        )
        .fix("Set up now", false, false)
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
            "Wine's own d3dcompiler_47 makes the world and the models black. Mandy installs Microsoft's file before the next start.",
        )
        .fix("Set up now", false, false)
        .facts(Some(fact("Wine stub or missing", [])), expected),
        crate::linux::D3dCompilerState::NoPrefix => Check::new(
            "d3dcompiler",
            title,
            Status::Info,
            "The Wine prefix is not made yet. Mandy makes it before the first start, with Microsoft's file in it.",
        )
        .fix("Set up now", false, false)
        .facts(Some(fact("No prefix yet", [])), expected),
    }
}

#[cfg(target_os = "linux")]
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

/// The driver of an ASRock BC-250, whose usual one cannot draw the game; no row on any other card. `installed`: Mandy's lies there, used or not.
#[cfg(target_os = "linux")]
fn check_bc250(driver: Option<&crate::bc250::Driver>, installed: bool) -> Option<Check> {
    use crate::bc250::Driver;
    let title = "Driver for the BC-250";
    let (check, measured) = match driver? {
        Driver::Missing => (
            Check::new(
                "bc250",
                title,
                Status::Bad,
                "The game needs mesh shaders, and this PC's driver has none for this board. Mandy can install one that has them, for the game alone.",
            )
            .fix("Install the driver", false, false),
            fact("No mesh shaders", []),
        ),
        Driver::Ours(_) => (
            Check::new("bc250_own", title, Status::Ok, "Mandy installed a driver for this board (DirectMesh). The game alone uses it."),
            fact("DirectMesh, installed by Mandy", []),
        ),
        Driver::Unknown => (
            Check::new(
                "bc250",
                title,
                Status::Warn,
                "The game needs mesh shaders, which Mesa's own driver does not have for this board. Mandy can install one that has them, for the game alone.",
            )
            .fix("Install the driver", false, false),
            fact("Not known: vulkaninfo gave no answer", []),
        ),
        Driver::Unfit => (
            Check::new(
                "bc250",
                title,
                Status::Bad,
                "VK_DRIVER_FILES or VK_ICD_FILENAMES names a driver without mesh shaders for this board. Unset it, and Mandy can install one that has them.",
            ),
            fact("The one in VK_DRIVER_FILES or VK_ICD_FILENAMES has none: unset that variable", []),
        ),
        Driver::Theirs => (Check::new("bc250", title, Status::Ok, "This PC's own driver has mesh shaders."), fact("This PC's own driver", [])),
        Driver::Chosen => {
            let named = fact("The one in VK_DRIVER_FILES or VK_ICD_FILENAMES", []);
            (Check::new("bc250", title, Status::Info, "The driver named in VK_DRIVER_FILES or VK_ICD_FILENAMES is used."), named)
        }
    };
    let mut check = check.facts(Some(measured), fact("Mesh shaders", []));
    // Another row than the one that offers it: its button takes the driver away again (`Check::fix` gives a row that is fine none).
    if installed {
        (check.id, check.fix) = ("bc250_own", Some("Remove the driver"));
    }
    Some(check)
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
const LINUX_REMAPPERS: &[(&str, &str)] = &[
    ("antimicrox", "AntiMicroX"),
    ("input-remapper", "Input Remapper"),
    ("sc-controller", "SC Controller"),
    ("joycond", "joycond"),
];
#[cfg(target_os = "linux")]
const LINUX_OVERLAYS: &[(&str, &str)] = &[("mangohud", "MangoHud")];

#[cfg(target_os = "linux")]
fn linux_running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list
        .iter()
        .filter(|(needle, _)| procs.iter().any(|p| p.contains(needle)))
        .map(|(_, name)| *name)
        .collect();
    found.dedup();
    found
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

/// How the memory modules sit on the board's channels: on one channel only, the processor reads memory at half the speed,
/// and the game waits for it. Nothing is said of a layout the firmware does not tell for sure.
fn check_memory_channels(modules: &[crate::memory::MemoryModule]) -> Option<Check> {
    use crate::memory::ChannelLayout;
    let check = |status, detail: String, measured| {
        let wanted = if status == Status::Warn { fact("Two channels (the motherboard's manual says which slots)", []) } else { fact("Two channels", []) };
        Some(Check::new("memory_channels", "Memory channels", status, detail).facts(Some(measured), wanted))
    };
    let count = modules.len().to_string();
    match crate::memory::layout(modules) {
        ChannelLayout::Unknown => None,
        ChannelLayout::Single => check(
            Status::Info,
            "One memory module: a second one, the same as the first, doubles the memory's speed where the board has two channels.".into(),
            fact("One memory module", []),
        ),
        ChannelLayout::SameChannel(channel) => check(
            Status::Warn,
            format!("{count} memory modules on channel {channel} alone: the board's manual says which slots to use for two channels."),
            fact("{modules} modules on channel {channel} alone", [("modules", count), ("channel", channel.to_string())]),
        ),
        ChannelLayout::Multi { channels, .. } => check(
            Status::Ok,
            format!("{count} memory modules on {channels} channels."),
            fact("{modules} modules on {channels} channels", [("modules", count), ("channels", channels.to_string())]),
        ),
    }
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
    let setting = reg_value(MEMORY_KEY, "PagingFiles").map(|data| parse_pagefile(&data));
    checks.push(check_pagefile(&facts, setting, page_file::short().as_ref()));
    checks.extend(check_nvprofile(&facts, exe, root));
    // As Mandy did: on a PC with more than one GPU the High performance one is set for leonida.exe at once (the
    // per-user preference, no administrator), not left as a point to fix by hand.
    if facts.adapters >= 2 {
        ensure_gpu_preference(exe);
    }
    checks.extend(check_gpu_preference(&facts, exe));
    checks.extend(check_hags(&facts));
    checks.extend(game_mode_check(reg_value(GAME_BAR_KEY, "AutoGameModeEnabled").and_then(|d| dword(&d))));
    checks.extend(check_rebar(facts.vendor, rebar::state(facts.vendor, facts.device, facts.vram_gb, crate::hardware::windows_build())));
    checks.push(check_game_files(&config.paths.game_dir, &config.launch.advanced));
    checks.extend(check_drive(crate::drive::kind(&config.paths.game_dir)));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(memory_for(&facts, config, free_gb));
    checks.extend(check_memory_channels(crate::memory::detect()));
    let processor = |name| reg_value(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", name);
    checks.extend(check_microcode(processor("ProcessorNameString").as_deref(), processor("Update Revision").as_deref().and_then(microcode_of)));
    checks.extend(check_platform_tick(reg_value(r"HKLM\SYSTEM\CurrentControlSet\Control", "SystemStartOptions").as_deref()));
    checks
}

/// Wine with Apple's D3DMetal in it, and Microsoft's compiler, by what mandy.sh does not find (`missing`). It names the game and
/// Mandy's own program as well: those have rows of their own.
#[cfg(target_os = "macos")]
fn check_mac_wine(missing: Result<Vec<String>>) -> Check {
    let title = "Wine and D3DMetal";
    let expected = fact("All of it", []);
    let lines = match missing {
        Ok(lines) => lines,
        Err(error) => return Check::new("wine", title, Status::Bad, format!("{error:#}")).facts(Some(fact("Not found", [])), expected),
    };
    let names = [("Wine is missing", "Wine"), ("D3DMetal is missing", "D3DMetal"), ("Microsoft's d3dcompiler_47.dll is missing", "d3dcompiler_47.dll")];
    let (mut gone, mut said) = (Vec::new(), Vec::new());
    for line in &lines {
        if let Some((_, name)) = names.iter().find(|(begins, _)| line.starts_with(begins)) {
            gone.push(*name);
            said.push(line.as_str());
        }
    }
    if gone.is_empty() {
        return Check::new("wine", title, Status::Ok, "All of it is there.").facts(Some(fact("All of it", [])), expected);
    }
    Check::new("wine", title, Status::Bad, said.join(" ")).facts(Some(fact("Missing: {names}", [("names", gone.join(", "))])), expected)
}

/// Where a Mac's power comes from and whether macOS saves it (`pmset -g batt`, `pmset -g custom`): in Low Power Mode it slows the chip down, and a battery is
/// soon empty with this game. None: neither, on a Mac without a battery. (High Power is not asked for: it brought nothing in three minutes on an M4 Max.)
#[cfg(target_os = "macos")]
fn check_power(batt: &str, custom: &str) -> Option<Check> {
    let source = batt.split_once("Now drawing from '")?.1.split_once('\'')?.0;
    let mine = custom.lines().skip_while(|line| line.trim_end().strip_suffix(':') != Some(source)).skip(1).take_while(|line| line.starts_with(' '));
    let saves = mine.map(str::split_whitespace).any(|mut words| matches!((words.next(), words.next()), (Some("powermode" | "lowpowermode"), Some("1"))));
    let told = |status, measured, detail| Check::new("power", "Power", status, detail).facts(Some(fact(measured, [])), fact("Plugged in, without Low Power Mode", []));
    if saves {
        return Some(told(Status::Warn, "Low Power Mode is on", "macOS slows the Mac down to save power. Turn Low Power Mode off in System Settings, Battery."));
    }
    batt.contains("Battery-").then(|| match source {
        "Battery Power" => told(Status::Warn, "On battery", "This game soon empties a battery. Plug the Mac in."),
        _ => told(Status::Ok, "Plugged in", "Plugged in."),
    })
}

#[cfg(target_os = "macos")]
pub fn run_checks(config: &Config, _root: &Path, _base: &Path, _console: &str, _texture: &str) -> Vec<Check> {
    let facts = facts();
    let chip = Check::new("gpu", "Graphics card", if facts.gpu.starts_with("Apple") { Status::Ok } else { Status::Warn }, facts.gpu.clone());
    let mut checks = vec![
        Check { measured: Some(fact("{name}", [("name", facts.gpu.clone())])), ..chip },
        check_mac_wine(crate::mac::missing(config)),
        check_game_files(&config.paths.game_dir, &config.launch.advanced),
        memory_for(&facts, config, free_gb),
    ];
    let pmset = |what| crate::mac::asked("/usr/bin/pmset", &["-g", what]).unwrap_or_default();
    checks.extend(check_power(&pmset("batt"), &pmset("custom")));
    checks
}

#[cfg(target_os = "linux")]
pub fn run_checks(config: &Config, _root: &Path, base: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let swap = crate::linux::read_swap_info();
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_linux_driver(&facts));
    #[cfg(target_os = "linux")]
    if let Some(card) = crate::linux::detect_gpus().first() {
        let driver = crate::bc250::driver(card, |name| std::env::var_os(name).is_some());
        checks.extend(check_bc250(driver.as_ref(), crate::bc250::installed().is_some()));
    }
    checks.extend(check_preset(&facts, console, texture));
    checks.push(check_swap(&swap));
    checks.push(check_max_map_count(crate::linux::read_max_map_count()));
    checks.push(check_runner(config));
    checks.push(check_d3dcompiler(config, base));
    checks.extend(check_linux_gpupref(&facts));
    if let Some((vendor, device, _)) = crate::hardware::detect().ids() {
        // (No version of Windows to ask for: Proton shows the game an older one, whatever the card can do.)
        checks.extend(check_rebar(vendor, rebar::state(vendor, device, facts.vram_gb, None)));
    }
    checks.push(check_game_files(&config.paths.game_dir, &config.launch.advanced));
    checks.extend(check_drive(crate::drive::kind(&config.paths.game_dir)));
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
        "gamemode" => {
            let status = command("reg.exe").args(["add", GAME_BAR_KEY, "/v", "AutoGameModeEnabled", "/t", "REG_DWORD", "/d", "1", "/f"]).status()?;
            if !status.success() {
                bail!("Windows refused to turn Game Mode on.");
            }
            Ok("Game Mode turned on.".into())
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

/// Nothing is fixed from here on a Mac: what is missing there comes from Apple, CodeWeavers and Microsoft (docs/macos.md).
#[cfg(target_os = "macos")]
pub fn apply(id: &str, _config: &Config, _root: &Path, _base: &Path) -> Result<String> {
    bail!("Nothing to apply for {id}")
}

/// `say` and `canceled` are those of the long ones, which set Proton up (`proton_setup::ensure_ready`).
#[cfg(target_os = "linux")]
pub fn apply(
    id: &str,
    config: &Config,
    base: &Path,
    say: &mut dyn FnMut(crate::proton_setup::Step),
    canceled: &dyn Fn() -> bool,
) -> Result<String> {
    match id {
        "swap" => {
            let ram_gb = facts().ram_gb;
            let wanted_gb = pagefile_wanted_mb(ram_gb).div_ceil(1024).max(16);
            crate::linux::apply_swap_fix(wanted_gb)
        }
        "maxmap" => crate::linux::apply_max_map_count_fix(),
        "runner" | "d3dcompiler" => {
            let runner = crate::proton_setup::ensure_ready(config, base, say, canceled)?;
            Ok(format!("{} is ready.", runner.label))
        }
        "bc250" => crate::bc250::install(config, base, say, canceled),
        "bc250_own" => crate::bc250::remove(),
        other => bail!("Nothing to apply for {other}"),
    }
}

// ---------------------------------------------------------------------------
// Saves from other installs
// ---------------------------------------------------------------------------

const TITLE: &str = "7952987A";
const BACKUP_PREFIX: &str = "saves-backup-";
/// Beside `saves`: what the online sessions leave on disk, copies of the saves from before them among it
/// (`online\saves-2026-12-21_213005`, the PC's own time: crates/leonida-hle/src/online/copies.rs).
const ONLINE: &str = "online";
const ONLINE_PREFIX: &str = "saves-";
/// Beside `saves`: single saves the game took out of the way of a new one and kept as they were, each as
/// `<its container>.<a number>` (`set_aside` in crates/leonida-hle/src/modules/xgamesave.rs).
const ASIDE: &str = "saves-set-aside";
/// After the name of a copy that the game is making, or taking away.
const UNDER_WAY: &str = ".new";
/// The one user and the configuration the game saves for (`Provider::open` in crates/leonida-hle/src/modules/
/// xgamesave.rs): it shows what a saves folder holds under these two names, and nothing else in it.
const USER: &str = "0009000000000001";
const CONFIGURATION: &str = "00000000-0000-0000-0000-00007952987a";

/// The save containers of a saves folder that the game shows.
fn containers(saves: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(saves.join(USER).join(CONFIGURATION)).into_iter().flatten().flatten()
}

/// Where a source was found; the interface names it from this (and `label` for a folder).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveKind {
    /// `%LOCALAPPDATA%\Leonida\d3d12\data`.
    Mandy15,
    /// This launcher's own config folder's `data`, when the data folder is set elsewhere.
    Mandy2,
    /// A data folder Mandy used before, named by a launcher's config: `label` is its folder's name.
    Before,
    /// A `saves-backup-<time>` that an import set aside in Mandy's data folder.
    MandyCopy,
    /// An `online\saves-<date>` the game made before an online session: `label` is that date, as its folder writes it.
    BeforeOnline,
    /// A `saves-before-native\saves-<date>` made before a start with the native engine: `label` is that date.
    BeforeNative,
    /// One save of [`ASIDE`], which goes back by itself: the others stay as they are.
    SetAside,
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
    /// The folder that is copied: a `7952987A\saves`, or a copy of one (`saves-backup-<time>`, `online\saves-<date>`).
    /// Passed back to Import.
    pub saves_dir: PathBuf,
    pub kind: SaveKind,
    /// The folder's name (`Leonida-beta`, `Leonida-beta\data-dada`); empty for the named kinds.
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
    /// When a `MandyCopy` or a `BeforeOnline` was made, seconds since 1970; 0 otherwise.
    pub copied: u64,
    /// The size of a `SetAside`, in bytes; 0 otherwise.
    pub bytes: u64,
    /// The title the game shows for the newest story save, without its "(Auto)" prefix ("Prologue"), when its header
    /// reads.
    pub title: Option<String>,
    /// That save is an autosave: its title began with "(Auto)".
    pub auto: bool,
    /// The source holds the same story saves as Mandy's own (the newest version of each `SARC*` has the same
    /// content): it is the one in use now.
    pub current: bool,
    /// The data folder these saves are in, when it is one of Mandy's own: "Use this folder" can make it the data folder
    /// ([`usable_folder`]). Not another program's, which goes on writing in it.
    pub data_dir: Option<PathBuf>,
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

/// The story save slots (`SARC*` containers) of a saves folder the game shows: how many, the newest one's date (its newest
/// version's), its title when its header reads (without "(Auto)") and whether it is an autosave.
fn story_slots(saves: &Path) -> (usize, u64, Option<String>, bool) {
    let mut slots = 0;
    let mut newest = 0;
    let mut title = None;
    for item in containers(saves) {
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
    for item in containers(saves) {
        let name = item.file_name().to_string_lossy().into_owned();
        if !name.starts_with("SARC") {
            continue;
        }
        let data = newest_version(&item.path()).and_then(|(version, _)| fs::read(version.join("0")).ok());
        let digest = data.map_or([0; 32], |bytes| Sha256::digest(bytes).into());
        out.push((name, digest));
    }
    out.sort();
    out
}

/// A save the game set aside, in the folder `dir` of [`ASIDE`].
#[derive(Debug, PartialEq)]
struct Aside {
    /// Its container's name, without the number the game put after it.
    name: String,
    /// The folder of its newest whole version, and that version's number.
    version: PathBuf,
    number: u64,
    /// When it was saved, seconds since 1970.
    time: u64,
    bytes: u64,
}

/// The story save that `dir` keeps, when it is one the game set aside and a version of it is whole: a damaged one is set
/// aside too, and is no save to go back to.
fn set_aside_save(dir: &Path) -> Option<Aside> {
    let among = dir.parent()?.file_name()?.eq_ignore_ascii_case(ASIDE);
    let kept_as = dir.file_name()?.to_str()?;
    let (name, copy) = kept_as.rsplit_once('.')?;
    if !among || !name.starts_with("SARC") || copy.is_empty() || !copy.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let versions = fs::read_dir(dir).ok()?.flatten().filter_map(|entry| {
        let folder = entry.file_name().to_string_lossy().into_owned();
        // (`v7`, or `v7.old-<a mark>`: the one before the last, that the game keeps until the next.)
        let plain = folder.split_once(".old").map_or(&folder[..], |(version, _)| version);
        let number = is_version(plain).then(|| plain[1..].parse().ok())??;
        let version = entry.path();
        let bytes = whole_version(&version)?;
        let time = fs::read_dir(&version).ok()?.flatten().map(|file| modified_secs(&file.path())).max()?;
        Some(Aside { name: name.to_owned(), version, number, time, bytes })
    });
    versions.max_by_key(|save| (save.time, save.number))
}

/// The size of the save in the version folder `version` when it is whole, as the game sees it (`holds` in xgamesave.rs):
/// the manifest as it was written, and every file it names.
fn whole_version(version: &Path) -> Option<u64> {
    let manifest = fs::read(version.join("manifest")).ok()?;
    let hash = manifest.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    // (Neither is there in a save made before the game wrote them.)
    let says = |file: &str, bytes: &[u8]| match fs::read(version.join(file)) {
        Ok(there) => there == bytes,
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    // Its strings, each after its length: the container's name, the name shown, then one for each file `0`, `1`...
    let (mut strings, mut rest) = (0u32, &manifest[..]);
    while !rest.is_empty() {
        let (length, tail) = rest.split_first_chunk::<4>()?;
        rest = tail.get(u32::from_le_bytes(*length) as usize..)?;
        strings += 1;
    }
    let files = strings.checked_sub(2).filter(|&files| files > 0)?;
    if !says("hash", &hash.to_le_bytes()) || !says("blobs", &files.to_le_bytes()) {
        return None;
    }
    (0..files).map(|file| fs::metadata(version.join(file.to_string())).ok().filter(fs::Metadata::is_file).map(|m| m.len())).sum()
}

/// The saves set aside in the game's folder `title` of a data folder.
fn asides_in(title: &Path) -> Vec<PathBuf> {
    fs::read_dir(title.join(ASIDE)).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// The save set aside in `dir`, as the list shows it; `in_use` is Mandy's own story ([`story_content`]).
fn aside_source(dir: PathBuf, in_use: &[(String, [u8; 32])]) -> Option<SaveSource> {
    use sha2::{Digest, Sha256};
    let save = set_aside_save(&dir)?;
    let (title, auto) = without_auto(save_title(&save.version));
    let content: [u8; 32] = Sha256::digest(fs::read(save.version.join("0")).ok()?).into();
    let current = in_use.iter().any(|(name, now)| name.eq_ignore_ascii_case(&save.name) && *now == content);
    Some(SaveSource {
        saves_dir: dir,
        kind: SaveKind::SetAside,
        label: String::new(),
        slots: 1,
        newest: save.time,
        copied: 0,
        bytes: save.bytes,
        title,
        auto,
        current,
        data_dir: None,
    })
}

/// The places [`find_saves`] looks in. [`SaveSearch::of_this_pc`] fills them from this PC; the tests point them at
/// temporary folders (nothing of the PC they run on is read).
#[derive(Debug, Default)]
pub struct SaveSearch {
    /// The data folders Mandy used before ([`folders_before`]).
    pub before: Vec<PathBuf>,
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
    /// (OneDrive's too) and every drive's root (on Linux, that of each drive mounted beside the system's).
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
            before: Vec::new(),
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
        #[cfg(target_os = "linux")]
        roots.extend(crate::linux::other_drives());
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
            before: Vec::new(),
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
        let mut out: Vec<_> = self.before.iter().map(|dir| (dir.clone(), SaveKind::Before, folder_label(dir))).collect();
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

/// The date in the name of a copy made before an online session, `2026-12-21_213005` in `saves-2026-12-21_213005`; none
/// for any other name: the game gives that one to a whole copy only.
fn online_date(name: &str) -> Option<&str> {
    let date = name.strip_prefix(ONLINE_PREFIX)?;
    let shaped = date.len() == 17
        && date.bytes().enumerate().all(|(at, byte)| match at {
            4 | 7 => byte == b'-',
            10 => byte == b'_',
            _ => byte.is_ascii_digit(),
        });
    let number = |at: std::ops::Range<usize>| date[at].parse::<u32>().unwrap_or(u32::MAX);
    let real = shaped
        && (1..=12).contains(&number(5..7))
        && (1..=31).contains(&number(8..10))
        && number(11..13) < 24
        && number(13..15) < 60
        && number(15..17) < 60;
    real.then_some(date)
}

/// The folders of copies whose names are their dates, and what one in each is.
const DATED: [(&str, SaveKind); 2] = [(ONLINE, SaveKind::BeforeOnline), (crate::native_engine::COPIES, SaveKind::BeforeNative)];

/// Which of [`DATED`] `dir` is in.
fn dated_in(dir: &Path) -> Option<SaveKind> {
    let name = dir.parent().and_then(Path::file_name)?;
    DATED.iter().find(|(folder, _)| name.eq_ignore_ascii_case(folder)).map(|&(_, kind)| kind)
}

/// What a copy of the saves is, by its folder's name and place; `None` when it is no copy of Mandy's.
fn copy_kind(dir: &Path) -> Option<SaveKind> {
    let name = dir.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.starts_with(BACKUP_PREFIX) {
        Some(SaveKind::MandyCopy)
    } else {
        online_date(&name).and_then(|_| dated_in(dir))
    }
}

/// The copies in the game's folder `title` of a data folder: those an import set aside, then those made before an
/// online session and before a start with the native engine, the last one first (their names are their dates).
fn copies_in(title: &Path) -> Vec<PathBuf> {
    let folders = |dir: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
    };
    let dated = DATED.iter().flat_map(|(folder, _)| {
        let mut copies = folders(&title.join(folder));
        copies.sort_unstable_by(|a, b| b.cmp(a));
        copies
    });
    folders(title).into_iter().chain(dated).filter(|dir| copy_kind(dir).is_some()).collect()
}

/// Whether `dir` is a saves folder itself: it holds the game's user and its configuration. Its name says nothing of it,
/// but for what is left of a copy the game was making or taking away, wherever it was moved, and for whatever else is in
/// an `online` folder: half a save may be all there is in those.
fn is_saves(dir: &Path) -> bool {
    let name = dir.file_name().map(|name| name.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let half_made = name.strip_suffix(UNDER_WAY).is_some_and(|name| online_date(name).is_some());
    !half_made
        && (dated_in(dir).is_none() || copy_kind(dir) == dated_in(dir))
        && dir.join(USER).join(CONFIGURATION).is_dir()
}

/// The saves folder `dir` as a source: its kind, the label of the ones that have one, and when it was made.
fn copy_source(dir: PathBuf) -> (PathBuf, SaveKind, String, u64) {
    let (kind, label, made) = match copy_kind(&dir) {
        Some(kind @ (SaveKind::BeforeOnline | SaveKind::BeforeNative)) => {
            let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            (kind, name[ONLINE_PREFIX.len()..].to_owned(), modified_secs(&dir))
        }
        Some(kind) => (kind, String::new(), backup_time(&dir)),
        None => (SaveKind::Chosen, folder_label(&dir), 0),
    };
    (dir, kind, label, made)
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

/// The data folders Mandy used before: those the launcher configs in `configs` name, the folder in use of another
/// copy of the launcher (a portable one keeps its config beside it) and those they left. Only on this PC's own drives:
/// nobody asked for these, and a network share that is gone holds a search up.
pub fn folders_before(configs: &[PathBuf]) -> Vec<PathBuf> {
    // By the path's letters alone: asking Windows about a share would already wait for it.
    #[cfg(windows)]
    let here = {
        let drive = |path: &Path| path.to_string_lossy().replace('/', "\\").chars().take(3).collect::<String>().to_uppercase();
        let drives: Vec<String> = crate::selfinstall::fixed_drives().iter().map(|fixed| drive(&fixed.root)).collect();
        move |path: &Path| drives.contains(&drive(path))
    };
    #[cfg(target_os = "linux")]
    let here = {
        let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        move |path: &Path| path.is_absolute() && !crate::linux::on_network(&mounts, path)
    };
    #[cfg(target_os = "macos")]
    let here = {
        let shares = crate::mac::shares();
        move |path: &Path| path.is_absolute() && !shares.iter().any(|share| path.starts_with(share))
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    for config in configs.iter().filter_map(|folder| crate::config::Config::saved_in(folder)) {
        for dir in std::iter::once(config.paths.data_dir).chain(config.data_dirs_used) {
            if here(&dir) && !folders.contains(&dir) {
                folders.push(dir);
            }
        }
    }
    folders
}

/// The folders whose launcher-config.json tells of Mandy's data folders: this launcher's own (`base`), the one an
/// installed launcher keeps (`installed`), and those beside another copy of the launcher, next to the folder this one
/// runs from (`here`: a release unpacked beside the last one) or where Mandy installs itself (`nearby`).
pub fn launcher_configs(base: &Path, installed: Option<&Path>, here: Option<&Path>, nearby: &[PathBuf]) -> Vec<PathBuf> {
    const MOST: usize = 500;
    let mut out: Vec<PathBuf> = [Some(base), installed].into_iter().flatten().map(Path::to_owned).collect();
    let beside = here.and_then(Path::parent).into_iter().flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten());
    let beside = beside.take(MOST).filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path());
    out.extend(beside.chain(nearby.iter().cloned()).filter(|dir| dir.join("launcher-config.json").is_file()));
    out
}

/// Whether `data` is a data folder of Mandy's: the program is beside it, or in the `bin` beside it.
fn is_mandys(data: &Path) -> bool {
    data.parent().is_some_and(|dir| {
        [dir.to_owned(), dir.join("bin")]
            .iter()
            .any(|dir| ["mandy-launcher.exe", "leonida.exe"].iter().any(|exe| dir.join(exe).is_file()))
    })
}

/// What an import did.
#[derive(Debug)]
pub struct Imported {
    /// Where Mandy's saves of before are now; none when there was none.
    pub kept: Option<PathBuf>,
    /// [`find_saves`] lists them there: they hold a save of the story.
    pub listed: bool,
    /// One save went back ([`put_back`]), and `kept` is the one it replaced.
    pub one: bool,
}

/// Why saves were not imported, or a data folder not taken. Mandy's own saves are as they were, but for [`Self::SetAside`].
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// A game runs: it would write over them.
    GameRuns,
    /// There is no `saves` in the folder.
    NoSaves(PathBuf),
    /// No save of the story that the game shows.
    NoStory(PathBuf),
    /// They are Mandy's own already.
    Own,
    /// Another program had Mandy's saves, or their copy, open all along ([`settings::rename_patiently`]).
    Held,
    /// The copy could not be made or put in place: what Windows says of it.
    NotCopied(String),
    /// The new ones could not be put in place, and the old ones not back in theirs: they are whole in this folder.
    SetAside(PathBuf),
    /// It is the data folder in use.
    InUse,
    /// Mandy cannot write there.
    ReadOnly(PathBuf),
    /// The saves are not in a data folder.
    NoDataFolder(PathBuf),
}

impl Refusal {
    /// `error` of a folder that could not be renamed.
    fn renaming(error: &std::io::Error) -> Self {
        if crate::settings::is_held(error) { Self::Held } else { Self::NotCopied(error.to_string()) }
    }

    fn copying(error: &anyhow::Error) -> Self {
        Self::NotCopied(format!("{error:#}"))
    }
}

/// An answer about the saves as the window gets it: a code, which it has a sentence for in each language
/// (`src/lib/state/savesAnswer.ts`), and what goes in that sentence.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavesAnswer {
    pub code: &'static str,
    /// The folder the sentence names.
    pub folder: Option<PathBuf>,
    /// That folder is in the list of the saves found ([`Imported::listed`]).
    pub listed: bool,
    /// What Windows said, in its own language.
    pub detail: Option<String>,
}

impl From<std::result::Result<Imported, Refusal>> for SavesAnswer {
    fn from(done: std::result::Result<Imported, Refusal>) -> Self {
        match done {
            Ok(Imported { kept, listed, one: true }) => Self { code: "putBack", folder: kept, listed, detail: None },
            Ok(Imported { kept, listed, one: false }) => Self { code: "imported", folder: kept, listed, detail: None },
            Err(refusal) => refusal.into(),
        }
    }
}

impl From<std::result::Result<PathBuf, Refusal>> for SavesAnswer {
    fn from(folder: std::result::Result<PathBuf, Refusal>) -> Self {
        match folder {
            Ok(folder) => Self { code: "usable", folder: Some(folder), ..Self::default() },
            Err(refusal) => refusal.into(),
        }
    }
}

impl From<Refusal> for SavesAnswer {
    fn from(refusal: Refusal) -> Self {
        let (code, folder, detail) = match refusal {
            Refusal::GameRuns => ("gameRuns", None, None),
            Refusal::NoSaves(folder) => ("noSaves", Some(folder), None),
            Refusal::NoStory(folder) => ("noStory", Some(folder), None),
            Refusal::Own => ("own", None, None),
            Refusal::Held => ("held", None, None),
            Refusal::NotCopied(detail) => ("notCopied", None, Some(detail)),
            Refusal::SetAside(folder) => ("setAside", Some(folder), None),
            Refusal::InUse => ("inUse", None, None),
            Refusal::ReadOnly(folder) => ("readOnly", Some(folder), None),
            Refusal::NoDataFolder(folder) => ("noDataFolder", Some(folder), None),
        };
        Self { code, folder, listed: false, detail }
    }
}

/// The data folder to use instead of `data_dir` for the saves in `saves_dir` ("Use this folder"): refused without a story
/// save the game shows, for the folder in use, and where Mandy cannot write. Nothing is copied, moved or deleted.
pub fn usable_folder(saves_dir: &Path, data_dir: &Path) -> std::result::Result<PathBuf, Refusal> {
    let title = saves_dir.parent().filter(|_| saves_dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case("saves")));
    let data = title
        .filter(|title| title.file_name().is_some_and(|name| name.eq_ignore_ascii_case(TITLE)))
        .and_then(Path::parent)
        .ok_or_else(|| Refusal::NoDataFolder(saves_dir.to_owned()))?;
    if canonical(data) == canonical(data_dir) {
        return Err(Refusal::InUse);
    }
    let Some(slot) = containers(saves_dir).find(|item| item.file_name().to_string_lossy().starts_with("SARC")) else {
        return Err(Refusal::NoStory(data.to_owned()));
    };
    // Where the game writes: a container, its configuration, the user, `saves`, the game's id and the data folder.
    for dir in slot.path().ancestors().take(6) {
        tempfile::tempfile_in(dir).map_err(|_| Refusal::ReadOnly(dir.to_owned()))?;
    }
    Ok(data.to_owned())
}

/// Every source of story saves on this PC that Mandy can import: the folders it used before, Mandy 1.5's, VODKA's
/// (AppData and the game folder), Mandy 2's own config folder, the copies kept in `current` (set aside by an import, or
/// made before an online session), the single saves the game set aside there ([`ASIDE`]), the `data` folders on the disks
/// and the folder the player picked (`extra`: a data folder, a saves folder itself, the `online` one or [`ASIDE`]). Mandy's
/// data folder (`current`) is left out, a folder found twice is listed once (its first name wins), a source without a `SARC*`
/// slot the game shows is dropped; the newest save first.
pub fn find_saves(current: &Path, extra: Option<&Path>, search: &SaveSearch) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, SaveKind, String, u64)> =
        search.candidates().into_iter().map(|(dir, kind, label)| (dir.join(TITLE).join("saves"), kind, label, 0)).collect();
    candidates.extend(copies_in(&current.join(TITLE)).into_iter().map(copy_source));
    if let Some(extra) = extra {
        for dir in chosen_candidates(extra) {
            let label = folder_label(&dir);
            candidates.push((dir.join(TITLE).join("saves"), SaveKind::Chosen, label, 0));
        }
        // After them: the `saves` of a data folder is named by that folder.
        if is_saves(extra) {
            candidates.push(copy_source(extra.to_owned()));
        } else if extra.file_name().is_some_and(|name| DATED.iter().any(|(folder, _)| name.eq_ignore_ascii_case(folder))) {
            let copies = extra.parent().map(copies_in).unwrap_or_default();
            candidates.extend(copies.into_iter().filter(|dir| dir.starts_with(extra)).map(copy_source));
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
            let data = saves_dir.parent().and_then(Path::parent).map(Path::to_owned);
            let data_dir = data.filter(|data| match kind {
                SaveKind::Before | SaveKind::Mandy2 => true,
                SaveKind::Folder | SaveKind::Chosen => is_mandys(data),
                SaveKind::Mandy15 | SaveKind::Vodka | SaveKind::MandyCopy | SaveKind::BeforeOnline | SaveKind::BeforeNative | SaveKind::SetAside => {
                    false
                }
            });
            found.push(SaveSource { saves_dir, kind, label, slots, newest, copied, bytes: 0, title, auto, current, data_dir });
        }
    }
    let mut asides = asides_in(&current.join(TITLE));
    if let Some(extra) = extra.filter(|dir| dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case(ASIDE))) {
        asides.extend(extra.parent().map(asides_in).unwrap_or_default());
    }
    for dir in asides {
        let key = canonical(&dir);
        if !seen.contains(&key) {
            seen.push(key);
            found.extend(aside_source(dir, &in_use));
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.newest));
    found
}

/// Copies `from` into `to`. In a container (a folder holding `v<N>` version folders) only the newest version (by
/// its files' dates, [`newest_version`]) is copied: the game loads the highest number, which can be an older save.
/// The other versions stay at the source.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    let keep = newest_version(from).map(|(path, _)| path);
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            if keep.is_some() && is_version(&entry.file_name().to_string_lossy()) && keep.as_deref() != Some(&entry.path()) {
                continue;
            }
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The saves folder an Import copies: `source` itself when it is one (what [`find_saves`] gives: a `saves` of the game's
/// folder, or a copy of it), else `source\7952987A\saves` (a data folder).
fn saves_of(source: &Path) -> PathBuf {
    let name = source.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let in_title = source.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(TITLE));
    if is_saves(source) || in_title && (name == "saves" || name.starts_with(BACKUP_PREFIX)) {
        source.to_owned()
    } else {
        source.join(TITLE).join("saves")
    }
}

/// Puts `new` in the place of `to`, which goes to `kept` first where there is one: both, or neither ([`Moves`]).
fn swap(new: &Path, to: &Path, kept: Option<&Path>) -> std::result::Result<(), Refusal> {
    let mut moves = Moves::default();
    let done = kept.map_or(Ok(()), |kept| moves.put(to, kept)).and_then(|()| moves.put(new, to));
    if let Err(error) = done {
        return Err(match (moves.undo(), kept) {
            (Err(_), Some(kept)) => Refusal::SetAside(kept.to_owned()),
            _ => Refusal::renaming(&error),
        });
    }
    moves.finish();
    Ok(())
}

/// Puts the save the game set aside in `aside` back among Mandy's in `data_dir`: that one alone. The one it replaces is set
/// aside in its turn, and the folder it came from stays: nothing is ever deleted.
fn put_back(aside: &Path, data_dir: &Path) -> std::result::Result<Imported, Refusal> {
    let save = set_aside_save(aside).ok_or_else(|| Refusal::NoStory(aside.to_owned()))?;
    let title = data_dir.join(TITLE);
    let home = title.join("saves").join(USER).join(CONFIGURATION);
    let to = home.join(&save.name);
    let failed = |error: std::io::Error| Refusal::NotCopied(error.to_string());
    fs::create_dir_all(&home).map_err(failed)?;
    // Goes with what it still holds when anything below fails.
    let staged = tempfile::Builder::new().prefix("saves-import-").tempdir_in(&title).map_err(failed)?;
    let copy = staged.path().join(&save.name);
    copy_tree(&save.version, &copy.join(format!("v{}", save.number))).map_err(|error| Refusal::copying(&error))?;
    let mut kept = None;
    if to.exists() {
        let folder = title.join(ASIDE);
        fs::create_dir_all(&folder).map_err(failed)?;
        let free = (0..=u16::MAX).map(|n| folder.join(format!("{}.{n}", save.name))).find(|dir| !dir.exists());
        let free = free.ok_or_else(|| Refusal::NotCopied(folder.display().to_string()))?;
        kept = Some(free);
    }
    swap(&copy, &to, kept.as_deref())?;
    let listed = kept.as_deref().is_some_and(|dir| set_aside_save(dir).is_some());
    Ok(Imported { kept, listed, one: true })
}

/// Copies the saves of `source` (a saves folder or a data folder) into Mandy's `data_dir`, and keeps Mandy's own in a
/// `saves-backup-<time>` beside them. The copy is made whole first: one that fails (a full disk, a file held open)
/// leaves Mandy's saves as they are, and a folder that another program holds is waited for, then emptied one file after the
/// other ([`Moves`]). Nothing is ever deleted, at the source or in Mandy's folder. A single save the
/// game set aside goes back alone ([`put_back`]).
pub fn import_saves(source: &Path, data_dir: &Path) -> std::result::Result<Imported, Refusal> {
    if source.parent().and_then(Path::file_name).is_some_and(|name| name.eq_ignore_ascii_case(ASIDE)) {
        return put_back(source, data_dir);
    }
    let from = saves_of(source);
    if !from.is_dir() {
        return Err(Refusal::NoSaves(source.to_owned()));
    }
    let title = data_dir.join(TITLE);
    let to = title.join("saves");
    let from_real = canonical(&from);
    if (to.exists() && from_real.starts_with(canonical(&to))) || canonical(data_dir).starts_with(&from_real) {
        return Err(Refusal::Own);
    }
    if story_slots(&from).0 == 0 {
        return Err(Refusal::NoStory(source.to_owned()));
    }
    // Goes with what it still holds when anything below fails.
    let staged = fs::create_dir_all(&title)
        .and_then(|()| tempfile::Builder::new().prefix("saves-import-").tempdir_in(&title))
        .map_err(|error| Refusal::NotCopied(error.to_string()))?;
    let copy = staged.path().join("saves");
    copy_tree(&from, &copy).map_err(|error| Refusal::copying(&error))?;
    let mut kept = None;
    if to.exists() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut backup = title.join(format!("{BACKUP_PREFIX}{stamp}"));
        let mut n = 1;
        while backup.exists() {
            backup = title.join(format!("{BACKUP_PREFIX}{stamp}-{n}"));
            n += 1;
        }
        kept = Some(backup);
    }
    swap(&copy, &to, kept.as_deref())?;
    let listed = kept.as_ref().is_some_and(|dir| story_slots(dir).0 > 0);
    Ok(Imported { kept, listed, one: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn what_a_mac_lacks_to_run_windows_programs_is_named_and_nothing_else() {
        let of = |lines: &[&str]| check_mac_wine(Ok(lines.iter().map(|line| (*line).to_owned()).collect()));
        let names = |check: &Check| check.measured.as_ref().unwrap().vars.get("names").cloned();
        assert_eq!(of(&[]).status, Status::Ok);
        let game = "the game is missing: MANDY_GAME_DIR names no folder.";
        assert_eq!(of(&[game]).status, Status::Ok, "the game has a row of its own");
        let two = of(&["D3DMetal is missing: copy redist/lib", "Microsoft's d3dcompiler_47.dll is missing: put it into", game]);
        assert_eq!((two.status, names(&two).as_deref()), (Status::Bad, Some("D3DMetal, d3dcompiler_47.dll")));
        assert!(two.detail.contains("copy redist/lib") && !two.detail.contains("MANDY_GAME_DIR"));
        assert_eq!(check_mac_wine(Err(anyhow::anyhow!("no script"))).status, Status::Bad);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_that_saves_power_or_runs_on_its_battery_is_told() {
        let custom = |battery: &str, plugged: &str| format!("Battery Power:\n Sleep On Power Button 1\n {battery}\n standby              1\nAC Power:\n {plugged}\n ttyskeepawake        1\n");
        let on = |source: &str| format!("Now drawing from '{source}'\n -InternalBattery-0 (id=1)\t83%; discharging; 2:10 remaining present: true\n");
        let said = |batt: &str, custom: &str| check_power(batt, custom).map(|check| (check.status, check.measured.unwrap().text));
        let (battery, plugged) = (on("Battery Power"), on("AC Power"));
        let all_normal = custom("powermode            0", "powermode            0");
        assert_eq!(said(&plugged, &all_normal), Some((Status::Ok, "Plugged in".into())));
        assert_eq!(said(&battery, &all_normal), Some((Status::Warn, "On battery".into())));
        // Each source has a mode of its own: the one in use counts. Older Macs have another name for it.
        let saves_unplugged = custom("powermode            1", "powermode            2");
        assert_eq!(said(&plugged, &saves_unplugged), Some((Status::Ok, "Plugged in".into())));
        assert_eq!(said(&battery, &saves_unplugged), Some((Status::Warn, "Low Power Mode is on".into())));
        assert_eq!(said(&plugged, &custom("lowpowermode         0", "lowpowermode         1")), Some((Status::Warn, "Low Power Mode is on".into())));
        // A Mac without a battery has nothing to hear, but for that mode.
        let desk = "Now drawing from 'AC Power'\n";
        assert_eq!(said(desk, "AC Power:\n powermode            0\n"), None);
        assert_eq!(said(desk, "AC Power:\n lowpowermode         1\n"), Some((Status::Warn, "Low Power Mode is on".into())));
        assert_eq!(said("", ""), None, "nothing is known, nothing is said");
    }

    /// A layout is told only where the firmware names the channels.
    #[test]
    fn a_card_the_player_named_and_their_other_choices_stay() {
        assert_eq!(preference_to_write(None).as_deref(), Some("GpuPreference=2;"));
        assert_eq!(preference_to_write(Some("GpuPreference=1;")).as_deref(), Some("GpuPreference=2;"));
        assert_eq!(preference_to_write(Some("AutoHDREnable=2097;GpuPreference=0;")).as_deref(), Some("AutoHDREnable=2097;GpuPreference=2;"));
        assert_eq!(preference_to_write(Some("SwapEffectUpgradeEnable=1;")).as_deref(), Some("SwapEffectUpgradeEnable=1;GpuPreference=2;"));
        for stays in ["GpuPreference=2;", "GpuPreference=2", "SpecificAdapter=10DE&2684&889D1043;GpuPreference=1073741824;"] {
            assert_eq!(preference_to_write(Some(stays)), None, "{stays}");
        }
    }

    #[test]
    fn memory_channels_are_told_only_when_they_are_known() {
        let module = |locator: &str, bank: &str| crate::memory::MemoryModule {
            locator: locator.into(),
            bank: bank.into(),
            capacity_bytes: 16 << 30,
            memory_type: 0x1a,
            form_factor: 0x09,
            ..Default::default()
        };
        let told = |modules: &[crate::memory::MemoryModule]| {
            check_memory_channels(modules).map(|check| (check.status, check.measured.unwrap()))
        };
        assert_eq!(told(&[]), None);
        assert_eq!(told(&[module("DIMM 0", "BANK 0")]), None);
        assert_eq!(told(&[module("DIMM 0", "BANK 0"), module("DIMM 1", "BANK 0")]), None);
        let soldered = crate::memory::MemoryModule { form_factor: 0x0b, ..module("DIMM 0", "P0 CHANNEL A") };
        assert_eq!(told(&[soldered]), None);

        let single = told(&[module("DIMM 0", "P0 CHANNEL A")]).unwrap();
        assert_eq!(single, (Status::Info, fact("One memory module", [])));
        let same = told(&[module("DIMM_A1", "BANK 0"), module("DIMM_A2", "BANK 0")]).unwrap();
        let on = fact("{modules} modules on channel {channel} alone", [("modules", "2".into()), ("channel", "A".into())]);
        assert_eq!(same, (Status::Warn, on));
        let four = ["DIMM_A1", "DIMM_A2", "DIMM_B1", "DIMM_B2"].map(|slot| module(slot, "BANK 0"));
        let on = fact("{modules} modules on {channels} channels", [("modules", "4".into()), ("channels", "2".into())]);
        assert_eq!(told(&four).unwrap(), (Status::Ok, on));
    }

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
        assert!(matches!(check_preset(&card(8.0), "series-x", "").unwrap().status, Status::Info));
        assert!(matches!(check_preset(&card(8.0), "series-s", "").unwrap().status, Status::Ok));
        assert!(check_preset(&card(0.0), "series-s", "").is_none());
    }

    /// A big card left on Series S: the check advises and offers the change, and calls nothing wrong.
    #[test]
    fn a_big_card_on_series_s_is_offered_series_x() {
        let card = Facts { vram_gb: 24.0, ..Facts::default() };
        let check = check_preset(&card, "series-s", "default").unwrap();
        assert_eq!(check.status, Status::Info);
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

    /// The row says what PLAY warns of: a page file put right but not in use yet, and one its drive has no room for.
    #[test]
    fn the_page_file_row_agrees_with_play() {
        let facts = Facts { ram_gb: 16.0, ..Facts::default() };
        let row = |setting, why: Option<Why>| {
            let short = why.map(|why| Short::sample(why, "D:"));
            let check = check_pagefile(&facts, Some(setting), short.as_ref());
            (check.status, check.measured.map(|fact| fact.text), check.fix.is_some())
        };
        assert_eq!(row(Pagefile::Managed, None), (Status::Ok, Some("System managed"), false));
        assert_eq!(row(Pagefile::Managed, Some(Why::Restart)), (Status::Warn, None, false));
        let limited = "Limited by drive {drive}: {gb} GB at most with the RAM";
        assert_eq!(row(Pagefile::Managed, Some(Why::Drive)), (Status::Warn, Some(limited), false));
        assert_eq!(row(Pagefile::Custom(4096), Some(Why::Setting)), (Status::Bad, Some("Up to {gb} GB"), true));
        // Enough to play, and less than what keeps a long game at ease.
        assert_eq!(row(Pagefile::Custom(30 << 10), None), (Status::Bad, Some("Up to {gb} GB"), true));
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

    /// A card inside the processor has its memory from the PC's, and Windows shows what is left: an ROG Xbox Ally X with 10 GB
    /// for the card says 14 of its 24.
    #[test]
    fn what_the_card_has_of_the_pcs_memory_is_not_missing() {
        let told = |facts: Facts, free: Option<f64>| {
            let check = check_memory(&facts, Path::new("C:/cache"), |_| free);
            (check.status, check.measured.unwrap())
        };
        let row = |[installed_gb, ram_gb, vram_gb]: [f64; 3], free: Option<f64>| {
            told(Facts { installed_gb, ram_gb, vram_gb, adapters: 1, vendor: 0x1002, ..Facts::default() }, free)
        };
        let lent = |ram: &str, card: &str| {
            let vars = [("ram", ram.into()), ("card", card.into()), ("free", "363".into())];
            (Status::Ok, fact("{ram} GB RAM, {card} GB of it for the card · {free} GB free", vars))
        };
        assert_eq!(row([24.0, 13.7, 10.0], Some(363.0)), lent("24", "10"));
        assert_eq!(row([24.0, 15.7, 8.0], Some(363.0)), lent("24", "8"));
        let alone = fact("{ram} GB RAM, {card} GB of it for the card", [("ram", "24".into()), ("card", "10".into())]);
        assert_eq!(row([24.0, 13.7, 10.0], None), (Status::Ok, alone));

        // As before: too little is left, the card does not have what is missing, the firmware does not say, and a card of its own.
        let plain = |ram: &str| fact("{ram} GB RAM", [("ram", ram.into())]);
        assert_eq!(row([16.0, 11.7, 4.0], None), (Status::Warn, plain("12")));
        assert_eq!(row([24.0, 13.7, 16.0], None), (Status::Warn, plain("14")));
        assert_eq!(row([24.0, 13.7, 0.5], None), (Status::Warn, plain("14")));
        assert_eq!(row([0.0, 13.7, 10.0], None), (Status::Warn, plain("14")));
        assert_eq!(row([32.0, 31.8, 12.0], None), (Status::Ok, plain("32")));
        // Of 16 GB too little is left, however little the card has of them.
        assert_eq!(row([16.0, 13.7, 2.0], None), (Status::Warn, plain("14")));
        assert_eq!(row([16.0, 12.7, 3.0], None), (Status::Warn, plain("13")));
        // Half the memory is missing beside a card of its own, which happens to have as much.
        let own = Facts { installed_gb: 32.0, ram_gb: 15.9, vram_gb: 16.0, adapters: 1, vendor: 0x10de, ..Facts::default() };
        assert_eq!(told(own, None), (Status::Ok, plain("16")));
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
        assert!(matches!(files.status, Status::Bad), "PLAY starts nothing from there");
        assert!(check_game_files(Path::new(""), "").measured.is_none());
        assert!(matches!(check_game_files(Path::new("Z:/x"), "LEONIDA_SKIP_FILE_CHECK=1").status, Status::Info));
        // Serialized as the interface reads it: a template and its values.
        let json = serde_json::to_string(&fact("{gb} GB", [("gb", "8".into())])).unwrap();
        assert_eq!(json, r#"{"text":"{gb} GB","vars":{"gb":"8"}}"#);
    }

    /// A card of another maker is a note, never something to fix: its owner has no other.
    #[test]
    fn a_card_that_is_not_nvidias_is_no_problem_to_fix() {
        let row = |vendor, gpu: &str| check_gpu(&Facts { vendor, gpu: gpu.into(), vram_gb: 12.0, ..Facts::default() });
        assert_eq!(row(0x10de, "NVIDIA GeForce RTX 4070").status, Status::Ok);
        for (vendor, gpu, says) in [(0x1002, "AMD Radeon RX 7800 XT", "AMD support"), (0x8086, "Intel(R) Arc(TM) B580 Graphics", "Intel Arc support")] {
            let row = row(vendor, gpu);
            assert!(row.status == Status::Info && row.expected.is_none(), "{row:?}");
            assert!(row.measured.unwrap().text.contains(says), "{gpu}");
        }
    }

    /// Off is said with where it is turned on, never as a fault of the PC; a card without it has no row.
    #[test]
    fn a_hard_disk_under_the_game_is_told_and_an_unknown_drive_is_not() {
        use crate::drive::Kind;
        assert!(check_drive(None).is_none());
        assert_eq!(check_drive(Some(Kind::Ssd)).unwrap().status, Status::Ok);
        assert_eq!(check_drive(Some(Kind::Usb)).unwrap().status, Status::Info, "some are fast");
        let slow = check_drive(Some(Kind::HardDisk)).unwrap();
        assert!(slow.status == Status::Warn && slow.fix.is_none() && slow.measured == Some(fact("Hard disk", [])), "{slow:?}");
    }

    #[test]
    fn resizable_bar_is_told_and_accuses_nobody() {
        use rebar::State;
        assert!(check_rebar(0x10de, None).is_none() && check_rebar(0x8086, None).is_none());
        let row = |state| check_rebar(0x10de, Some(state)).unwrap();
        assert_eq!(row(State::On).status, Status::Ok);
        for (state, says) in [(State::Off, "Off. It is turned on in the PC's BIOS"), (State::Never, "This card does not have it"), (State::OldWindows, "On, but"), (State::Unknown, "Could not")] {
            let row = row(state);
            assert!(row.status == Status::Info && row.fix.is_none() && row.detail.starts_with(says), "{row:?}");
        }
        // An Arc card needs it: only there it is a warning, and only when it is off.
        let arc = |state| check_rebar(0x8086, Some(state)).unwrap();
        let off = arc(State::Off);
        assert!(off.status == Status::Warn && off.fix.is_none() && off.detail.starts_with("Off, and Arc cards need it"), "{off:?}");
        assert!(arc(State::On).status == Status::Ok && arc(State::Unknown).status == Status::Info);
    }

    /// The 24 models and no other, with an old microcode that was read; told, never as something to fix from here.
    #[test]
    fn an_intel_processor_with_the_faulty_microcode_is_told_and_no_other() {
        let mut listed = 0;
        for (family, models) in [("i9", &["900", "900F", "900K", "900KF", "900KS"][..]), ("i7", &["700", "700F", "700K", "700KF", "790F"]), ("i5", &["600K", "600KF"])] {
            for (model, name) in models.iter().flat_map(|m| [(m, "13th Gen Intel(R) Core(TM) %-13"), (m, "Intel(R) Core(TM) %-14")]) {
                let cpu = format!("{}{model}", name.replace('%', family));
                let row = check_microcode(Some(&cpu), Some(0x129)).unwrap_or_else(|| panic!("{cpu}"));
                assert!(row.status == Status::Info && row.fix.is_none(), "{row:?}");
                assert_eq!((row.measured.unwrap().vars["version"].as_str(), row.expected.unwrap().vars["version"].as_str()), ("0x129", "0x12B"));
                assert!([None, Some(0), Some(0x12B), Some(0x12F)].into_iter().all(|now| check_microcode(Some(&cpu), now).is_none()), "{cpu}");
                listed += 1;
            }
        }
        assert_eq!(listed, 24);
        assert!(check_microcode(Some("13th Gen Intel(R) Core(TM) i9-13900K @ 3.00GHz"), Some(0x11D)).is_some());
        for cpu in [
            "13th Gen Intel(R) Core(TM) i9-13980HX", "Intel(R) Core(TM) i9-14900HX", "13th Gen Intel(R) Core(TM) i9-13900T", "13th Gen Intel(R) Core(TM) i7-13700H",
            "13th Gen Intel(R) Core(TM) i5-13600", "13th Gen Intel(R) Core(TM) i5-13400F", "12th Gen Intel(R) Core(TM) i9-12900K", "Intel(R) Core(TM) Ultra 9 285K",
            "AMD Ryzen 9 7950X 16-Core Processor", "",
        ] {
            assert!(check_microcode(Some(cpu), Some(0x11D)).is_none(), "{cpu}");
        }
        assert!(check_microcode(None, Some(0x11D)).is_none());
        let line = "    Update Revision    REG_BINARY    000000002B010000";
        assert_eq!(parse_reg_value(line, "Update Revision").as_deref().and_then(microcode_of), Some(0x12B));
        assert_eq!(["1D010000", "", "2B01", "zz010000"].map(microcode_of), [Some(0x11D), None, None, None]);
    }

    #[test]
    fn timers_from_the_slow_clock_are_told_and_nothing_else_is() {
        for options in [" NOEXECUTE=OPTIN  FVEBOOT=2670592  NOVGA  USEPLATFORMTICK", "useplatformtick novga", "/USEPLATFORMTICK", "USEPLATFORMTICK=YES"] {
            let row = check_platform_tick(Some(options)).unwrap_or_else(|| panic!("{options}"));
            assert!(row.status == Status::Warn && row.fix.is_none(), "{row:?}");
        }
        for options in ["", " NOEXECUTE=OPTIN  FVEBOOT=2670592  NOVGA", "USEPLATFORMCLOCK", "NOUSEPLATFORMTICK"] {
            assert!(check_platform_tick(Some(options)).is_none(), "{options}");
        }
        assert!(check_platform_tick(None).is_none());
        let line = "    SystemStartOptions    REG_SZ     NOEXECUTE=OPTIN  NOVGA  USEPLATFORMTICK";
        assert!(parse_reg_value(line, "SystemStartOptions").is_some_and(|options| platform_tick(&options)));
    }

    #[test]
    fn game_mode_is_told_only_when_turned_off() {
        let off = game_mode_check(Some(0)).expect("a row");
        assert!(matches!(off.status, Status::Info) && off.fix.is_some() && !off.admin);
        assert!(game_mode_check(Some(1)).is_none() && game_mode_check(None).is_none(), "on, or Windows' default, which is on");
    }

    #[test]
    fn hags_warns_only_when_turned_off() {
        assert!(matches!(hags_check("t", Some(1)).status, Status::Warn));
        assert!(matches!(hags_check("t", Some(2)).status, Status::Ok));
        assert!(matches!(hags_check("t", None).status, Status::Ok));
    }

    /// The Linux driver has numbers of its own, and a card whose memory is not known has no "0 GB".
    #[cfg(target_os = "linux")]
    #[test]
    fn the_card_and_its_driver_are_told_as_linux_knows_them() {
        let nvidia = |driver| Facts {
            gpu: "NVIDIA GeForce RTX 3060".into(),
            vendor: 0x10de,
            vram_gb: 12.0,
            nvidia_driver: Some(driver),
            ..Facts::default()
        };
        for (driver, status) in [((580, 95), Status::Warn), ((595, 44), Status::Warn), ((595, 45), Status::Ok), ((620, 85), Status::Ok)] {
            let check = check_driver(&nvidia(driver)).unwrap();
            assert_eq!(check.status, status, "{driver:?}");
            assert_eq!(check.expected.unwrap().vars["version"], "595.45");
            assert!(!check.detail.contains("Frame Generation"), "{}", check.detail);
        }
        let shown = |facts: &Facts| check_gpu(facts).measured.unwrap();
        assert_eq!(shown(&nvidia((620, 85))).vars["gb"], "12");
        for (vendor, text) in [
            (0x10de, "{name}"),
            (0x8086, "{gpu} · Intel Arc support is experimental: the game can start, and your logs help us"),
            (0x1002, "{gpu} · AMD support is experimental: the game can start, and your logs help us"),
        ] {
            let card = Facts { gpu: "A card".into(), vendor, ..Facts::default() };
            assert_eq!(shown(&card).text, text);
            assert!(!check_gpu(&card).detail.contains("GB"), "{}", check_gpu(&card).detail);
        }
    }

    /// A Proton older than the game needs, chosen in Settings, is used, and the row says so.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_runner_check_warns_of_an_old_proton() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let chosen = |version: &str| {
            fs::create_dir_all(temp.path().join("files")).unwrap();
            fs::write(temp.path().join("version"), version).unwrap();
            fs::write(temp.path().join("proton"), "").unwrap();
            fs::set_permissions(temp.path().join("proton"), fs::Permissions::from_mode(0o755)).unwrap();
            let mut config = Config::default();
            config.launch.linux_runner = "proton".to_owned();
            config.paths.proton_path = temp.path().to_owned();
            check_runner(&config)
        };
        let old = chosen("1785139158 proton-10.0-4b\n");
        assert_eq!(old.status, Status::Warn);
        assert!(old.fix.is_none(), "a download would not change the player's choice");
        assert_eq!(old.expected.unwrap().vars["version"], "11");
        assert_eq!(chosen("1796087067 GE-Proton11-16\n").status, Status::Ok);
    }

    /// The row that offers the driver, the one that takes it away, and none on any other card.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_bc_250_is_offered_its_driver_and_can_give_it_back() {
        use crate::bc250::Driver;
        assert!(check_bc250(None, false).is_none() && check_bc250(None, true).is_none());
        let shown = |driver: Driver, installed| {
            let check = check_bc250(Some(&driver), installed).unwrap();
            (check.id, check.status, check.fix, check.admin)
        };
        assert_eq!(shown(Driver::Missing, false), ("bc250", Status::Bad, Some("Install the driver"), false));
        assert_eq!(shown(Driver::Ours("x".into()), true), ("bc250_own", Status::Ok, Some("Remove the driver"), false));
        // Not known is offered it too, and is not called wrong.
        assert_eq!(shown(Driver::Unknown, false), ("bc250", Status::Warn, Some("Install the driver"), false));
        // The PC's own has mesh shaders, or the player names one, even one without: nothing to install, and Mandy's can still go.
        for (driver, status) in [(Driver::Theirs, Status::Ok), (Driver::Chosen, Status::Info), (Driver::Unfit, Status::Bad)] {
            assert_eq!(shown(driver.clone(), false), ("bc250", status, None, false));
            assert_eq!(shown(driver, true), ("bc250_own", status, Some("Remove the driver"), false));
        }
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
        let dir = saves.join(USER).join(CONFIGURATION).join(format!("SARC{name}~x")).join(format!("v{v}"));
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

        let done = import_saves(&found[0].saves_dir, &mandy).unwrap();
        assert_eq!(everything_in(&saves_in(&mandy)), everything_in(&saves_in(&leonida)));
        // Nothing deleted: the source is whole, Mandy's own saves are set aside.
        assert!(saves_in(&leonida).join("0009000000000001").is_dir());
        let backups: Vec<_> = fs::read_dir(mandy.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(BACKUP_PREFIX))
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].path().join("old").is_dir());
        // Where they are is what the player is told.
        assert_eq!(done.kept, Some(backups[0].path()));
        // A data folder is still accepted as the source.
        assert!(import_saves(&leonida, &mandy).unwrap().kept.is_some());
        // With nothing of its own before, there is nothing to say of it.
        assert_eq!(import_saves(&leonida, &temp.path().join("new")).unwrap().kept, None);
        // What was set aside is only said to be in the list when it is: the first time it held no save of the story.
        assert!(!done.listed);
        assert!(!find_saves(&mandy, None, &SaveSearch::default()).iter().any(|source| Some(&source.saves_dir) == done.kept.as_ref()));
        let again = import_saves(&leonida, &mandy).unwrap();
        assert!(again.listed);
        assert!(find_saves(&mandy, None, &SaveSearch::default()).iter().any(|source| Some(&source.saves_dir) == again.kept.as_ref()));
    }

    /// Every place is found with its kind and name, the newest save first; Mandy's own folder is left out and a
    /// folder reached twice is listed once, under its first name.
    #[test]
    fn saves_are_found_in_every_place() {
        let temp = tempfile::tempdir().unwrap();
        let at = |p: &str| temp.path().join(p);
        let search = SaveSearch {
            before: Vec::new(),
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
        assert!(copy.join(USER).join(CONFIGURATION).join("SARC0001~x").is_dir());
        assert!(saves_in(&current).join(USER).join(CONFIGURATION).join("SARC0001~x").is_dir());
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

    /// The copies the game makes before an online session are listed with their date, the last one first at the same
    /// save, and one is put back as any other source: the saves of now are set aside, and no copy goes.
    #[test]
    fn a_copy_made_before_an_online_session_is_listed_and_imports_back() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join("data");
        let online = current.join(TITLE).join("online");
        version_with(&saves_in(&current), "0001", 1, 1_700_000_900, &header("After"), b"after");
        for date in ["2026-12-20_080000", "2026-12-21_213005"] {
            let copy = online.join(format!("saves-{date}"));
            version_with(&copy, "0001", 1, 1_700_000_100, &header("Before"), date.as_bytes());
        }
        // Not copies of the saves: a file, a folder with no story save, the sessions' own folders.
        fs::write(online.join("saves-list.txt"), b"x").unwrap();
        fs::create_dir_all(online.join("saves-2026-12-22_000000")).unwrap();
        slot(&online.join("reports"), "0001", 1_700_000_500);

        let found = find_saves(&current, None, &SaveSearch::default());
        let seen: Vec<_> = found.iter().map(|s| (s.kind, s.label.as_str(), s.title.as_deref(), s.copied > 0)).collect();
        assert_eq!(
            seen,
            [
                (SaveKind::BeforeOnline, "2026-12-21_213005", Some("Before"), true),
                (SaveKind::BeforeOnline, "2026-12-20_080000", Some("Before"), true),
            ]
        );
        assert!(found.iter().all(|source| source.data_dir.is_none()), "a copy is no data folder to use");

        let before = everything_in(&current);
        import_saves(&found[0].saves_dir, &current).unwrap();
        assert_eq!(current_save(&current).title.as_deref(), Some("Before"));
        let after = everything_in(&current);
        assert!(after.values().any(|bytes| bytes == b"after"), "the saves of before the import are set aside");
        for (path, bytes) in before.iter().filter(|(path, _)| path.starts_with(Path::new(TITLE).join("online"))) {
            assert_eq!(after.get(path), Some(bytes), "{}", path.display());
        }
    }

    /// Those the native engine makes before a start are the player's to put back in the same way, each kind by its folder.
    #[test]
    fn a_copy_made_before_the_native_engine_is_listed_and_imports_back() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join("data");
        let copies = current.join(TITLE).join("saves-before-native");
        version_with(&saves_in(&current), "0001", 1, 1_700_000_900, &header("After"), b"after");
        version_with(&copies.join("saves-2026-12-26_101500"), "0001", 1, 1_700_000_100, &header("Before"), b"before");
        version_with(&current.join(TITLE).join("online/saves-2026-12-20_080000"), "0001", 1, 1_700_000_050, &header("Online"), b"x");
        slot(&copies.join("saves-2026-12-26_111500.new"), "0001", 1_700_000_500);
        let found = find_saves(&current, None, &SaveSearch::default());
        let seen: Vec<_> = found.iter().map(|s| (s.kind, s.label.as_str())).collect();
        assert_eq!(seen, [(SaveKind::BeforeNative, "2026-12-26_101500"), (SaveKind::BeforeOnline, "2026-12-20_080000")]);
        assert_eq!(find_saves(&current, Some(&copies), &SaveSearch::default()).len(), 2);
        import_saves(&found[0].saves_dir, &current).unwrap();
        assert_eq!(current_save(&current).title.as_deref(), Some("Before"));
        assert!(found[0].saves_dir.is_dir(), "the copy stays");
    }

    /// The game makes a copy as `saves-<date>.new` and takes one away under that name too: what is left of one at its end is
    /// half a save. Only the exact name of a whole one is a copy, and nothing else of `online` is offered nor taken, picked
    /// by hand or not.
    #[test]
    fn only_a_whole_copy_of_before_an_online_session_is_offered() {
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("data");
        let online = mandy.join(TITLE).join("online");
        let whole = online.join("saves-2026-12-21_213005");
        slot(&whole, "0001", 1_700_000_000);
        let others = [
            "saves-2026-12-22_213005.new",
            "saves-2026-12-22_213005-2",
            "saves-2026-12-22",
            "saves-2026-13-41_990000",
            "saves-2026_12_22-213005",
            "saves-mine",
            "2026-12-22_213005",
        ];
        for name in others {
            slot(&online.join(name), "0002", 1_700_000_500);
        }
        let offered = |extra: Option<&Path>| -> Vec<PathBuf> {
            find_saves(&mandy, extra, &SaveSearch::default()).into_iter().map(|source| source.saves_dir).collect()
        };
        assert_eq!(offered(None), [whole.clone()]);
        assert_eq!(offered(Some(&online)), [whole.clone()]);
        for name in others {
            assert_eq!(offered(Some(&online.join(name))), [whole.clone()], "{name}");
            assert!(import_saves(&online.join(name), &mandy).is_err(), "{name}");
        }
        // Moved elsewhere, half a copy is still half a copy.
        let moved = temp.path().join("USB").join("saves-2026-12-22_213005.new");
        slot(&moved, "0002", 1_700_000_500);
        assert_eq!(offered(Some(&moved)), [whole.clone()]);
        assert!(import_saves(&moved, &mandy).is_err());
        assert!(!saves_in(&mandy).exists(), "nothing was imported");
        import_saves(&whole, &mandy).unwrap();
    }

    /// Writes the save the game set aside as `kept_as` in `data`, one version `v`, as the game writes it; its folder.
    fn aside(data: &Path, kept_as: &str, v: u32, secs: u64, title: &str, bytes: &[u8]) -> PathBuf {
        let dir = data.join(TITLE).join(ASIDE).join(kept_as);
        let version = dir.join(format!("v{v}"));
        fs::create_dir_all(&version).unwrap();
        let manifest: Vec<u8> = [kept_as.rsplit_once('.').unwrap().0, "shown", "data", "header"]
            .iter()
            .flat_map(|text| (text.len() as u32).to_le_bytes().into_iter().chain(text.bytes()))
            .collect();
        let hash = manifest.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        let files = [("0", bytes.to_vec()), ("1", header(title)), ("blobs", 2u32.to_le_bytes().to_vec()), ("hash", hash.to_le_bytes().to_vec()), ("manifest", manifest)];
        for (file, bytes) in files {
            fs::write(version.join(file), bytes).unwrap();
            fs::File::options().write(true).open(version.join(file)).and_then(|f| f.set_modified(time)).unwrap();
        }
        dir
    }

    /// A save the game set aside is listed with its date and size, and goes back alone: the others stay, the one it takes
    /// the place of is set aside in its turn, and nothing goes.
    #[test]
    fn a_save_the_game_set_aside_goes_back_alone() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        version_with(&saves_in(&data), "0001", 9, 1_700_000_900, &header("Now"), b"now");
        version_with(&saves_in(&data), "0002", 4, 1_700_000_800, &header("Other"), b"other");
        let kept = aside(&data, "SARC0001~x.0", 7, 1_700_000_500, "(Auto) Before", b"before");

        let found = find_saves(&data, None, &SaveSearch::default());
        let [source] = &found[..] else { panic!("{found:?}") };
        assert_eq!((source.kind, source.slots, source.newest), (SaveKind::SetAside, 1, 1_700_000_500));
        assert_eq!((source.title.as_deref(), source.auto, source.current), (Some("Before"), true, false));
        assert_eq!(source.bytes, 6 + 296, "the save's own files");
        assert_eq!(source.saves_dir, kept);

        let before = everything_in(&data);
        let done = import_saves(&kept, &data).unwrap();
        assert!(done.one && done.kept.as_ref().unwrap().ends_with("SARC0001~x.1"), "{done:?}");
        let after = everything_in(&data);
        let home = Path::new(TITLE).join("saves").join(USER).join(CONFIGURATION);
        assert_eq!(after.get(&home.join("SARC0001~x").join("v7").join("0")).map(Vec::as_slice), Some(&b"before"[..]));
        assert!(!after.contains_key(&home.join("SARC0001~x").join("v9").join("0")), "the later number would win");
        assert_eq!(after.get(&home.join("SARC0002~x").join("v4").join("0")).map(Vec::as_slice), Some(&b"other"[..]));
        for bytes in before.values() {
            assert!(after.values().any(|there| there == bytes), "nothing goes");
        }
        assert_eq!(SavesAnswer::from(Ok::<_, Refusal>(done)).code, "putBack");
        // It is the one in use now; and one whose place is free goes there.
        assert!(find_saves(&data, None, &SaveSearch::default()).iter().any(|source| source.saves_dir == kept && source.current));
        let new = aside(&data, "SARC0003~x.0", 1, 1_700_000_100, "Third", b"third");
        assert_eq!(import_saves(&new, &data).unwrap().kept, None);
        assert_eq!(current_save(&data).slots, 3);
    }

    /// The game sets damaged saves aside too: those are not offered, and are not put back when asked for all the same.
    #[test]
    fn a_damaged_save_set_aside_is_not_offered() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let spoil: [(&str, fn(&Path)); 5] = [
            ("SARC0001~x.0", |v| fs::write(v.join("hash"), [0; 8]).unwrap()),
            ("SARC0002~x.0", |v| fs::write(v.join("blobs"), 3u32.to_le_bytes()).unwrap()),
            ("SARC0003~x.0", |v| fs::remove_file(v.join("1")).unwrap()),
            ("SARC0004~x.0", |v| fs::remove_file(v.join("manifest")).unwrap()),
            ("SARC0005~x.0", |v| fs::write(v.join("manifest"), [9, 0, 0, 0, 1]).unwrap()),
        ];
        for (name, spoil) in spoil {
            spoil(&aside(&data, name, 1, 1_700_000_000, "Torn", b"torn").join("v1"));
        }
        // Not a story save, and not a name the game gives.
        aside(&data, "PROFILE~x.0", 1, 1_700_000_000, "Settings", b"x");
        aside(&data, "SARC0006~x.mine", 1, 1_700_000_000, "Mine", b"x");
        assert!(find_saves(&data, None, &SaveSearch::default()).is_empty());
        for dir in asides_in(&data.join(TITLE)) {
            assert_eq!(import_saves(&dir, &data).err(), Some(Refusal::NoStory(dir.clone())), "{}", dir.display());
        }
        assert!(!saves_in(&data).exists(), "nothing was touched");
        // One whole version beside a damaged one is the one that counts, a kept one (`.old-<mark>`) too.
        let both = aside(&data, "SARC0007~x.0", 3, 1_700_000_000, "Whole", b"whole");
        fs::rename(both.join("v3"), both.join("v3.old-0123456789abcdef")).unwrap();
        fs::create_dir_all(both.join("v4")).unwrap();
        assert_eq!(set_aside_save(&both).map(|save| save.number), Some(3));
        import_saves(&both, &data).unwrap();
        assert_eq!(current_save(&data).title.as_deref(), Some("Whole"));
    }

    /// The player may pick a copy itself, the `online` folder, or a saves folder moved elsewhere.
    #[test]
    fn a_saves_folder_picked_by_hand_is_taken_as_it_is() {
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        let old = temp.path().join("old").join("data").join(TITLE);
        let copy = old.join("online").join("saves-2026-12-21_213005");
        slot(&copy, "0001", 1_700_000_000);
        let backup = old.join("saves-backup-1700000500");
        slot(&backup, "0002", 1_700_000_000);
        let moved = temp.path().join("USB").join("my saves");
        slot(&moved, "0003", 1_700_000_000);
        let picked = |extra: &Path| -> Vec<(PathBuf, SaveKind, String)> {
            let found = find_saves(&mandy, Some(extra), &SaveSearch::default());
            found.into_iter().map(|source| (source.saves_dir, source.kind, source.label)).collect()
        };
        let online = (copy.clone(), SaveKind::BeforeOnline, "2026-12-21_213005".to_owned());
        assert_eq!(picked(&copy), [online.clone()]);
        assert_eq!(picked(&old.join("online")), [online]);
        assert_eq!(picked(&backup), [(backup.clone(), SaveKind::MandyCopy, String::new())]);
        assert_eq!(picked(&moved), [(moved.clone(), SaveKind::Chosen, r"USB\my saves".to_owned())]);
        // The `saves` of a data folder goes on being named by that folder.
        let own = old.join("saves");
        slot(&own, "0004", 1_700_000_000);
        assert_eq!(picked(&own), [(own.clone(), SaveKind::Chosen, "old".to_owned())]);
        for (at, source) in [&copy, &backup, &moved].into_iter().enumerate() {
            import_saves(source, &mandy).unwrap();
            assert!(saves_in(&mandy).join(USER).join(CONFIGURATION).join(format!("SARC000{}~x", at + 1)).is_dir());
            assert!(is_saves(source), "{} is still there", source.display());
        }
    }

    /// Everything in `dir`: the files' relative paths and bytes.
    fn everything_in(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    walk(root, &path, out);
                } else {
                    out.insert(path.strip_prefix(root).unwrap().to_owned(), fs::read(&path).unwrap_or_default());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    /// No copy of the player's saves is ever deleted by itself, however many there are and however old: after twenty-five
    /// imports, every earlier save is still there, and each can be imported back.
    #[test]
    fn no_copy_of_the_saves_is_ever_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        let other = temp.path().join("other");
        slot(&mandy.join(TITLE).join("saves-backup-1000000000"), "0000", 1_000_000_000);
        for n in 0..25 {
            version_with(&saves_in(&other), "0001", 1, 1_600_000_000, &header("Save"), format!("save {n}").as_bytes());
            import_saves(&other, &mandy).unwrap();
        }
        let copies: Vec<_> = find_saves(&mandy, None, &SaveSearch::default());
        assert_eq!(copies.len(), 25, "the oldest one and the twenty-four imports set aside");
        assert!(copies.iter().all(|copy| copy.kind == SaveKind::MandyCopy && copy.data_dir.is_none()));
        let kept = everything_in(&mandy);
        for n in 0..25 {
            assert!(kept.values().any(|bytes| bytes == format!("save {n}").as_bytes()), "save {n}");
        }
    }

    /// An import that cannot copy everything leaves Mandy's saves as they were, and nothing of its own behind.
    #[cfg(windows)]
    #[test]
    fn an_import_that_fails_leaves_mandys_saves_as_they_were() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        slot(&saves_in(&mandy), "0002", 1_700_000_900);
        let other = temp.path().join("other");
        slot(&saves_in(&other), "0001", 1_600_000_000);
        slot(&saves_in(&other), "0003", 1_600_000_000);
        let before = everything_in(&mandy);
        let held = saves_in(&other).join(USER).join(CONFIGURATION).join("SARC0003~x").join("v1").join("0");
        // Another program holds one of the files.
        let hold = fs::File::options().read(true).share_mode(0).open(&held).unwrap();
        assert!(import_saves(&other, &mandy).is_err());
        assert_eq!(everything_in(&mandy), before);
        assert_eq!(fs::read_dir(mandy.join(TITLE)).unwrap().count(), 1, "nothing half made is left");
        drop(hold);
        import_saves(&other, &mandy).unwrap();
        assert_eq!(current_save(&mandy).slots, 2);
    }

    /// As with a window of the Explorer on them: the folders keep their names, what is in them changes.
    #[cfg(windows)]
    #[test]
    fn saves_are_imported_into_folders_that_somebody_keeps_open() {
        use std::os::windows::fs::OpenOptionsExt;
        const FOLDERS_TOO: u32 = 0x0200_0000; // FILE_FLAG_BACKUP_SEMANTICS
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        slot(&saves_in(&mandy), "0002", 1_700_000_900);
        let before = everything_in(&saves_in(&mandy));
        let other = temp.path().join("other");
        slot(&saves_in(&other), "0001", 1_600_000_000);
        let keep = |path: PathBuf| fs::File::options().read(true).custom_flags(FOLDERS_TOO).share_mode(3).open(path).unwrap();
        let home = saves_in(&mandy).join(USER).join(CONFIGURATION);
        let held = [keep(saves_in(&mandy)), keep(home.clone())];
        let done = import_saves(&other, &mandy).unwrap();
        assert!(home.join("SARC0001~x").is_dir() && !home.join("SARC0002~x").exists());
        assert_eq!(everything_in(&done.kept.unwrap()), before, "the ones before are whole in their backup");
        // With a file of them in use besides, everything goes back.
        let before = everything_in(&mandy);
        let file = home.join("SARC0001~x").join("v1").join("0");
        let in_use = fs::File::options().read(true).share_mode(3).open(file).unwrap();
        slot(&saves_in(&other), "0003", 1_600_000_000);
        assert_eq!(import_saves(&other, &mandy).unwrap_err(), Refusal::Held);
        assert_eq!(everything_in(&mandy), before);
        drop((held, in_use));
        import_saves(&other, &mandy).unwrap();
        assert_eq!(current_save(&mandy).slots, 2);
    }

    /// An antivirus looks at Mandy's saves as they are to be set aside: they are waited for. One that never lets go of them
    /// leaves them as they were, with nothing half made beside them.
    #[cfg(windows)]
    #[test]
    fn saves_another_program_looks_at_are_waited_for() {
        use std::{os::windows::fs::OpenOptionsExt, time::Duration};
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        slot(&saves_in(&mandy), "0002", 1_700_000_900);
        let other = temp.path().join("other");
        slot(&saves_in(&other), "0001", 1_600_000_000);
        // (Nobody may move the file meanwhile. One that others may delete goes with the rest.)
        let look = || {
            let file = saves_in(&mandy).join(USER).join(CONFIGURATION).join("SARC0002~x").join("v1").join("0");
            fs::File::options().read(true).share_mode(3).open(file).unwrap()
        };
        let before = everything_in(&mandy);
        let hold = look();
        assert_eq!(import_saves(&other, &mandy).unwrap_err(), Refusal::Held);
        assert_eq!(everything_in(&mandy), before);
        assert_eq!(fs::read_dir(mandy.join(TITLE)).unwrap().count(), 1, "nothing half made is left");
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            drop(hold);
        });
        import_saves(&other, &mandy).unwrap();
        let_go.join().unwrap();
        assert!(saves_in(&mandy).join(USER).join(CONFIGURATION).join("SARC0001~x").is_dir());
    }

    /// The window has a sentence for each answer, by its code: what goes in it is there, and no English.
    #[test]
    fn an_answer_about_the_saves_is_a_code_and_its_values() {
        let json = |answer: SavesAnswer| serde_json::to_value(answer).unwrap();
        let done = Imported { kept: Some(PathBuf::from("aside")), listed: true, one: false };
        assert_eq!(
            json(Ok::<_, Refusal>(done).into()),
            serde_json::json!({ "code": "imported", "folder": "aside", "listed": true, "detail": null })
        );
        assert_eq!(
            json(Refusal::NoStory(PathBuf::from("empty")).into()),
            serde_json::json!({ "code": "noStory", "folder": "empty", "listed": false, "detail": null })
        );
        assert_eq!(json(Err::<PathBuf, _>(Refusal::GameRuns).into())["code"], "gameRuns");
    }

    /// The game shows the saves of one user and one configuration: those of another are neither counted, dated, offered
    /// nor imported in place of the player's own.
    #[test]
    fn only_the_saves_the_game_shows_count() {
        let temp = tempfile::tempdir().unwrap();
        let mandy = temp.path().join("mandy");
        slot(&saves_in(&mandy), "0001", 1_700_000_000);
        let foreign = temp.path().join("foreign");
        slot(&saves_in(&foreign), "0001", 1_800_000_000);
        let user = saves_in(&foreign).join(USER);
        fs::rename(&user, saves_in(&foreign).join("0009000000000002")).unwrap();
        assert_eq!(current_save(&foreign), CurrentSave::default());
        assert!(find_saves(&mandy, Some(&foreign), &SaveSearch::default()).is_empty());
        let before = everything_in(&mandy);
        assert_eq!(import_saves(&foreign, &mandy).unwrap_err(), Refusal::NoStory(foreign.clone()));
        assert_eq!(everything_in(&mandy), before);

        fs::create_dir_all(&user).unwrap();
        fs::rename(saves_in(&foreign).join("0009000000000002").join(CONFIGURATION), user.join("default")).unwrap();
        assert_eq!(current_save(&foreign), CurrentSave::default());
        fs::rename(user.join("default"), user.join(CONFIGURATION)).unwrap();
        assert_eq!(current_save(&foreign).slots, 1);
    }

    /// A release unpacked in a new folder finds the data folder of the last one: named by the config beside it, wherever
    /// that folder is, and by the folders that config had left. A folder of Mandy's can be used as it is; another
    /// program's can only be copied from.
    #[test]
    fn the_folders_mandy_used_before_are_found_and_can_be_used() {
        let temp = tempfile::tempdir().unwrap();
        let at = |p: &str| temp.path().join(p);
        let config = |folder: &Path, data: &Path, used: &[PathBuf]| {
            fs::create_dir_all(folder).unwrap();
            let json = serde_json::json!({ "paths": { "dataDir": data }, "dataDirsUsed": used });
            fs::write(folder.join("launcher-config.json"), format!("\u{feff}{json}")).unwrap();
        };
        // Deep enough that no walk of the disks reaches them.
        let (last, older) = (at("a/b/c/d/e/last"), at("a/b/c/d/e/older"));
        slot(&saves_in(&last), "0001", 1_700_000_500);
        slot(&saves_in(&older), "0001", 1_700_000_100);
        // The last two are not looked at: a share, and no drive at all.
        let away = [PathBuf::from(r"\\server\share\data"), PathBuf::from("data")];
        config(&at("Games/Mandy 2.1"), &last, &[&[older.clone(), at("gone")][..], &away].concat());
        fs::create_dir_all(at("Games/Holiday photos")).unwrap();
        let base = at("Roaming/app.mandy.launcher");
        let configs = launcher_configs(&base, None, Some(&at("Games/Mandy 2.2")), &[at("C/Mandy")]);
        assert_eq!(configs, [base.clone(), at("Games/Mandy 2.1")]);
        assert_eq!(folders_before(&configs), [last.clone(), older.clone(), at("gone")]);

        // Another program's data folder, and one with Mandy's program beside it.
        slot(&saves_in(&at("Documents/Port/data")), "0001", 1_700_000_400);
        slot(&saves_in(&at("Documents/Mandy old/data")), "0001", 1_700_000_300);
        fs::write(at("Documents/Mandy old/mandy-launcher.exe"), b"").unwrap();
        slot(&saves_in(&at("Local/Leonida/d3d12/data")), "0001", 1_700_000_200);
        let search = SaveSearch {
            before: folders_before(&configs),
            local_app_data: Some(at("Local")),
            roots: vec![at("Documents")],
            ..SaveSearch::default()
        };
        let current = at("new/data");
        let found = find_saves(&current, None, &search);
        let seen: Vec<_> = found.iter().map(|s| (s.kind, s.label.as_str(), s.data_dir.clone())).collect();
        assert_eq!(
            seen,
            [
                (SaveKind::Before, "e\\last", Some(last.clone())),
                (SaveKind::Folder, "Port", None),
                (SaveKind::Folder, "Mandy old", Some(at("Documents/Mandy old/data"))),
                (SaveKind::Mandy15, "", None),
                (SaveKind::Before, "e\\older", Some(older.clone())),
            ]
        );

        // Using one of them only says which folder it is.
        let before = everything_in(temp.path());
        assert_eq!(usable_folder(&found[0].saves_dir, &current).unwrap(), last);
        assert!(usable_folder(&saves_in(&last), &last).unwrap_err() == Refusal::InUse);
        let copy = last.join(TITLE).join("saves-backup-1");
        slot(&copy, "0001", 1);
        assert!(usable_folder(&copy, &current).is_err(), "a copy is not a data folder");
        fs::remove_dir_all(&copy).unwrap();
        fs::create_dir_all(saves_in(&at("empty")).join(USER).join(CONFIGURATION)).unwrap();
        assert!(usable_folder(&saves_in(&at("empty")), &current).unwrap_err() == Refusal::NoStory(at("empty")));
        assert_eq!(everything_in(temp.path()), before);
        assert!(!current.exists());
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
        let container = |data: &Path| saves_in(data).join(USER).join(CONFIGURATION).join("SARC0001~x");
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
