//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from a
//! Mandy install.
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

/// Recommended console profile, texture detail and upscaler mode (`upscaler_mode` in settings.ini) for a card with
/// `vram_gb` GB: Series S up to 10 GB, textures two levels down up to 6 GB; from 12 GB Series X with the upscaler in
/// Quality, so the picture is rendered at 2/3 of the output as on the console (Performance, the game's default,
/// renders below the console's resolution). Between 11 and 12 GB nothing is recommended. "default" leaves a part as
/// it is. Suggested, never forced: the Setup tab applies it on request.
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 7.0 {
        Some(("series-s", "2 levels down", "default"))
    } else if vram_gb < 11.0 {
        Some(("series-s", "default", "default"))
    } else if vram_gb < 12.0 {
        None
    } else {
        Some(("series-x", "default", "quality"))
    }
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
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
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

#[cfg(not(windows))]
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
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Warn,
            format!("{vram}. Mandy is tuned and tested on NVIDIA only; AMD cards often crash in the shader compiler. Mandy has a separate AMD build."),
        )
        .fix("Open Mandy releases", false, false),
        _ => Check::new("gpu", title, Status::Warn, format!("{vram}. Mandy is tuned and tested on NVIDIA only.")),
    };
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

/// The console and the upscaler mode as the preset check shows them, each mode with its own template so that the
/// interface translates its name ("" is the game's default, Performance).
fn upscaler_fact(console: String, mode: &str) -> Fact {
    let c = [("console", console)];
    match mode {
        "quality" => fact("{console} · upscaler Quality", c),
        "" | "default" | "performance" => fact("{console} · upscaler Performance", c),
        "native" => fact("{console} · upscaler Native", c),
        "ultra quality" => fact("{console} · upscaler Ultra quality", c),
        "balanced" => fact("{console} · upscaler Balanced", c),
        "ultra performance" => fact("{console} · upscaler Ultra performance", c),
        other => {
            let [(_, console)] = c;
            fact("{console} · upscaler {mode}", [("console", console), ("mode", other.to_owned())])
        }
    }
}

fn check_preset(facts: &Facts, console: &str, texture: &str, upscaler: &str) -> Option<Check> {
    let (want_console, want_texture, want_upscaler) = recommended_preset(facts.vram_gb)?;
    let title = "Settings for your VRAM";
    let ok = console == want_console
        && (want_texture == "default" || texture == want_texture)
        && (want_upscaler == "default" || upscaler == want_upscaler);
    let console_label = |c: &str| if c == "series-s" { "Series S".to_owned() } else if c == "series-x" { "Series X".to_owned() } else { c.to_owned() };
    let wanted = if want_upscaler != "default" {
        format!("{} and upscaler Quality (renders at 2/3 of the output, as the console does)", console_label(want_console))
    } else if want_texture == "default" {
        "Series S".to_owned()
    } else {
        "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
    };
    let (measured, expected) = if want_upscaler != "default" {
        (upscaler_fact(console_label(console), upscaler), upscaler_fact(console_label(want_console), want_upscaler))
    } else if want_texture == "default" {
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
            Status::Bad,
            format!("Missing or of another size: {}{more}. PLAY refuses this folder: copy the whole game again from your Xbox.", names.join(", ")),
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

#[cfg(not(windows))]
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

/// Every check, for the launcher's config and the settings it read (`upscaler` is settings.ini's `upscaler_mode`).
pub fn run_checks(config: &Config, root: &Path, console: &str, texture: &str, upscaler: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let exe = &config.paths.leonida_exe;
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture, upscaler));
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

/// Applies the system fix of check `id` (the preset is the frontend's).
pub fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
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

// ---------------------------------------------------------------------------
// Saves from Mandy
// ---------------------------------------------------------------------------

const TITLE: &str = "7952987A";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The `data` folder holding `7952987A\saves`.
    pub data_dir: PathBuf,
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
}

fn story_slots(saves: &Path) -> (usize, u64) {
    let mut slots = 0;
    let mut newest = 0;
    let Ok(profiles) = fs::read_dir(saves) else { return (0, 0) };
    for profile in profiles.flatten() {
        let Ok(titles) = fs::read_dir(profile.path()) else { continue };
        for title in titles.flatten() {
            let Ok(items) = fs::read_dir(title.path()) else { continue };
            for item in items.flatten() {
                if item.file_name().to_string_lossy().starts_with("SARC") {
                    slots += 1;
                    let time = item
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    newest = newest.max(time);
                }
            }
        }
    }
    (slots, newest)
}

/// Mandy's data folders: `%LOCALAPPDATA%\leonida\data`, the folders its
/// launchers keep beside `leonida.exe` under `%LOCALAPPDATA%` (two levels), and
/// `extra` (a folder the user picked). Mandy's own `current` is left out.
pub fn find_saves(current: &Path, extra: Option<&Path>) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        candidates.push((local.join("leonida").join("data"), "Mandy (AppData)".into()));
        for entry in fs::read_dir(&local).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(name.contains("leonida") || name.contains("americas") || name.contains("gta")) {
                continue;
            }
            for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                candidates.push((sub.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                for deeper in fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                    candidates.push((deeper.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                }
            }
        }
    }
    if let Some(extra) = extra {
        let label = "Chosen folder".to_owned();
        candidates.push((extra.to_owned(), label.clone()));
        candidates.push((extra.join("data"), label));
    }
    let current = fs::canonicalize(current).unwrap_or_else(|_| current.to_owned());
    let mut found: Vec<SaveSource> = Vec::new();
    for (dir, label) in candidates {
        let saves = dir.join(TITLE).join("saves");
        if !saves.is_dir() {
            continue;
        }
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if canonical == current || found.iter().any(|f| fs::canonicalize(&f.data_dir).ok().as_ref() == Some(&canonical)) {
            continue;
        }
        let (slots, newest) = story_slots(&saves);
        if slots > 0 {
            found.push(SaveSource { data_dir: dir, label, slots, newest });
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.newest));
    found
}

fn copy_tree(from: &Path, to: &Path) -> Result<u64> {
    fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Copies the saves of `source` (a `data` folder) into Mandy's `data_dir`,
/// after moving Mandy's own saves to `saves-backup-<time>` beside them.
pub fn import_saves(source: &Path, data_dir: &Path) -> Result<String> {
    let from = source.join(TITLE).join("saves");
    if !from.is_dir() {
        bail!("No saves in {}", source.display());
    }
    let title = data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let to = title.join("saves");
    let mut note = String::new();
    if to.exists() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let backup = title.join(format!("saves-backup-{stamp}"));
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
        assert_eq!(recommended_preset(5.9), Some(("series-s", "2 levels down", "default")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default", "default")));
        assert_eq!(recommended_preset(10.0), Some(("series-s", "default", "default")));
        assert_eq!(recommended_preset(11.0), None);
        assert_eq!(recommended_preset(11.9), None);
        assert_eq!(recommended_preset(12.0), Some(("series-x", "default", "quality")));
        assert_eq!(recommended_preset(16.0), Some(("series-x", "default", "quality")));
        assert_eq!(recommended_preset(24.0), Some(("series-x", "default", "quality")));
        assert_eq!(recommended_preset(0.0), None);
    }

    /// From 12 GB the check asks for Series X with the upscaler in Quality; below, the upscaler is not looked at.
    #[test]
    fn the_preset_check_wants_quality_from_12_gb() {
        let card = |gb: f64| Facts { vram_gb: gb, ..Facts::default() };
        assert!(check_preset(&card(11.9), "series-x", "", "").is_none());
        for gb in [12.0, 16.0, 24.0] {
            // The game's default (Performance) and Series S: a warning with the Apply button.
            let unset = check_preset(&card(gb), "series-x", "", "").unwrap();
            assert!(matches!(unset.status, Status::Warn));
            assert_eq!(unset.fix, Some("Apply recommended"));
            assert_eq!(unset.measured, Some(fact("{console} · upscaler Performance", [("console", "Series X".into())])));
            assert_eq!(unset.expected, Some(fact("{console} · upscaler Quality", [("console", "Series X".into())])));
            assert!(matches!(check_preset(&card(gb), "series-s", "", "quality").unwrap().status, Status::Warn));
            assert!(matches!(check_preset(&card(gb), "series-x", "", "balanced").unwrap().status, Status::Warn));
            let done = check_preset(&card(gb), "series-x", "", "quality").unwrap();
            assert!(matches!(done.status, Status::Ok));
            assert_eq!(done.fix, None);
            assert!(done.detail.starts_with("Matches the recommendation"), "{}", done.detail);
        }
        // Up to 10 GB only the console (and the textures) count.
        assert!(matches!(check_preset(&card(8.0), "series-s", "", "").unwrap().status, Status::Ok));
        assert!(matches!(check_preset(&card(8.0), "series-s", "", "quality").unwrap().status, Status::Ok));
        // A mode the launcher does not know is shown as it is.
        let odd = check_preset(&card(16.0), "series-x", "", "0.7").unwrap();
        assert_eq!(odd.measured, Some(fact("{console} · upscaler {mode}", [("console", "Series X".into()), ("mode", "0.7".into())])));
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
        assert!(matches!(files.status, Status::Bad));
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

    #[test]
    fn saves_import_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let leonida = temp.path().join("leonida").join("data");
        let slot = leonida.join(TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        let mandy = temp.path().join("mandy");
        let own = mandy.join(TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        // The real %LOCALAPPDATA% may hold other data folders of this PC: only the one given is checked.
        let found = find_saves(&mandy, Some(&leonida));
        let given: Vec<_> = found.iter().filter(|f| f.data_dir == leonida).collect();
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].slots, 1);

        let message = import_saves(&leonida, &mandy).unwrap();
        assert!(message.contains("Imported 1"), "{message}");
        assert!(mandy.join(TITLE).join("saves").join("0009000000000001").is_dir());
        let backups = fs::read_dir(mandy.join(TITLE)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-")).count();
        assert_eq!(backups, 1);
    }
}
