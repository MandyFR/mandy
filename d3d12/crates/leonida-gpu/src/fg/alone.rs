//! Reflex without frame generation: `LEONIDA_REFLEX=off|on|boost` (off by default).
//!
//! With no `LEONIDA_FRAME_GEN`, [`super::start`] leaves the swap chain native; here Streamline is started for
//! Reflex and PCL alone (`slInit` with sl.reflex, `slSetD3DDevice`, `slReflexSetOptions`) from the same
//! `LEONIDA_STREAMLINE_DIR`, and the host's present sends the markers a frame owes and takes Reflex's sleep, as
//! [`super::present_start`] and [`super::present_end`] do without `LEONIDA_FG_MARKERS`: SimulationStart to
//! RenderSubmitEnd and PresentStart before the present, PresentEnd after it, then `slReflexSleep` for the next
//! frame, so that the card's queue stays short and the title's thread waits instead of the card.
//!
//! With frame generation on none of this runs: `LEONIDA_FG_REFLEX` (and its markers at the title's events) are
//! the settings there. After Darner #159 (`DARNER_REFLEX`, `streamline.rs` `ReflexMode`, `sync_reflex`,
//! `call_reflex_sleep`), GPL-3.0, commit 75441c1b5a84ecfe1592ec11eb3f789fc47c50ec; a smaller form that goes
//! through this crate's own `Sl` wrapper and has no menu.

use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::Interface;

use super::{WideZ, sl};

/// The mode a `LEONIDA_REFLEX` value names: `on` (or `1`, `true`), `boost` (On + Boost), anything else off.
pub(super) fn mode_for(value: Option<&str>) -> sl::ReflexMode {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("on" | "1" | "true") => sl::ReflexMode::eLowLatency,
        Some("boost") => sl::ReflexMode::eLowLatencyWithBoost,
        _ => sl::ReflexMode::eOff,
    }
}

/// What `LEONIDA_REFLEX` asks for, read once.
fn asked() -> sl::ReflexMode {
    static MODE: OnceLock<sl::ReflexMode> = OnceLock::new();
    *MODE.get_or_init(|| mode_for(std::env::var("LEONIDA_REFLEX").ok().as_deref()))
}

/// The mode's name in the log.
pub(super) fn name(mode: sl::ReflexMode) -> &'static str {
    match mode {
        sl::ReflexMode::eOff => "off",
        sl::ReflexMode::eLowLatencyWithBoost => "boost",
        _ => "on",
    }
}

/// Streamline started for Reflex alone; `None`: not asked, or it did not start.
static STATE: OnceLock<Option<sl::Sl>> = OnceLock::new();

/// The frame being made (the index of the tokens), counted from the first present.
static FRAME: AtomicU64 = AtomicU64::new(1);
/// Markers sent, Reflex sleeps taken, and how long they took in all (microseconds), since the start.
static MARKERS: AtomicU64 = AtomicU64::new(0);
static SLEEPS: AtomicU64 = AtomicU64::new(0);
static SLEPT_US: AtomicU64 = AtomicU64::new(0);

/// A sleep longer than this (microseconds) is a slow one; [`SLOW_SLEEPS_RUNNING`] of them in a row (a sleep
/// that is not slow resets the count) turn the sleeps off for the run: Reflex would be holding the frame.
const SLEEP_TOO_LONG_US: u64 = 2_000_000;
const SLOW_SLEEPS_RUNNING: u32 = 3;
static SLOW_SLEEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static SLEEP_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Before the swap chain is made, without frame generation: starts Streamline for Reflex if `LEONIDA_REFLEX`
/// asks (once).
pub(super) fn start(device: &ID3D12Device) {
    if asked() == sl::ReflexMode::eOff {
        return;
    }
    STATE.get_or_init(|| match init(device) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "Reflex: Streamline did not start; no Reflex (LEONIDA_REFLEX)");
            None
        }
    });
}

fn init(device: &ID3D12Device) -> anyhow::Result<sl::Sl> {
    let dir = std::env::var_os("LEONIDA_STREAMLINE_DIR")
        .ok_or_else(|| anyhow::anyhow!("LEONIDA_STREAMLINE_DIR is not set"))?;
    // SAFETY: NVIDIA's signed interposer from the SDK folder the launcher names.
    let mut s = unsafe { sl::Sl::load(std::path::Path::new(&dir)) }?;
    let features = sl::REFLEX_FEATURES;
    static ENGINE: OnceLock<(CString, CString)> = OnceLock::new();
    let (version, project) = ENGINE.get_or_init(|| {
        (CString::new("1.0").unwrap_or_default(), CString::new("5e2f9a3c-1b7d-4c8e-9a6f-0d3b2c1e4f57").unwrap_or_default())
    });
    let logs: Vec<u16> = std::env::temp_dir().join("leonida-sl").as_os_str().encode_wide_z();
    let _ = std::fs::create_dir_all(std::env::temp_dir().join("leonida-sl"));
    // (The plugins' folder, as the frame generation start has it, with DLSS's own as well: NGX looks in the
    // folders Streamline started it with.)
    // (As `crate::dlss::init` names it: `LEONIDA_DLSS_DIR`, else the folder of the executable; without that
    // one NGX would not find DLSS placed beside the executable, "feature not found" 0xBAD00004.)
    let dlss_dir = std::env::var_os("LEONIDA_DLSS_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok()?.parent().map(std::path::Path::to_path_buf));
    let folders: Vec<Vec<u16>> = [Some(std::path::PathBuf::from(&dir)), dlss_dir]
        .into_iter()
        .flatten()
        .map(|d| d.as_os_str().encode_wide_z())
        .collect();
    let folder_pointers: Vec<*const u16> = folders.iter().map(|f| f.as_ptr()).collect();
    let pref = sl::Preferences {
        logLevel: sl::LogLevel::eDefault,
        pathsToPlugins: folder_pointers.as_ptr(),
        numPathsToPlugins: folder_pointers.len() as u32,
        pathToLogsAndData: logs.as_ptr(),
        logMessageCallback: Some(sl::log_to_tracing),
        flags: sl::PreferenceFlags::MANUAL_HOOKING_FRAME_TAGS,
        featuresToLoad: features.as_ptr(),
        numFeaturesToLoad: features.len() as u32,
        engine: sl::EngineType::eCustom,
        engineVersion: version.as_ptr(),
        projectId: project.as_ptr(),
        renderAPI: sl::RenderAPI::eD3D12,
        ..Default::default()
    };
    // SAFETY: every pointer in `pref` lives through the call (SL copies them); the log callback is a static function.
    unsafe { s.init(&pref) }.ok().map_err(|e| anyhow::anyhow!("slInit: {e}"))?;
    // slInit succeeded: whatever fails after it shuts Streamline down again.
    let started = (|| -> anyhow::Result<()> {
        // SAFETY: the host's live native device.
        unsafe { s.set_d3d_device(device.as_raw()) }.ok().map_err(|e| anyhow::anyhow!("slSetD3DDevice: {e}"))?;
        // SAFETY: a plain query of a live device.
        let luid = unsafe { device.GetAdapterLuid() };
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&luid.LowPart.to_le_bytes());
        bytes[4..].copy_from_slice(&luid.HighPart.to_le_bytes());
        let supported = s.is_feature_supported(sl::kFeatureReflex, Some(&bytes));
        if !supported.is_ok() {
            anyhow::bail!("Reflex is not supported here: {supported}");
        }
        s.resolve_reflex_functions()?;
        let r = s.reflex_set_options(&sl::ReflexOptions { mode: asked(), frameLimitUs: 0, ..Default::default() });
        if !r.is_ok() {
            anyhow::bail!("slReflexSetOptions: {r}");
        }
        Ok(())
    })();
    if let Err(e) = started {
        let _ = s.shutdown();
        return Err(e);
    }
    let mode = asked();
    tracing::info!(mode = name(mode), "Reflex: on without frame generation (LEONIDA_REFLEX=off|on|boost); markers at each present, its sleep after it");
    Ok(s)
}

/// Right before the host's `Present`: the markers the frame owes up to PresentStart.
pub(super) fn present_start() {
    let Some(Some(s)) = STATE.get() else { return };
    let index = FRAME.load(Ordering::Relaxed) as u32;
    let Ok(token) = s.new_frame_token(Some(index)) else { return };
    for marker in [
        sl::PCLMarker::eSimulationStart,
        sl::PCLMarker::eSimulationEnd,
        sl::PCLMarker::eRenderSubmitStart,
        sl::PCLMarker::eRenderSubmitEnd,
        sl::PCLMarker::ePresentStart,
    ] {
        let _ = s.pcl_set_marker(marker, token);
        MARKERS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Right after the host's `Present`: PresentEnd, then Reflex's sleep for the next frame.
pub(super) fn present_end() {
    let Some(Some(s)) = STATE.get() else { return };
    let index = FRAME.load(Ordering::Relaxed);
    if let Ok(token) = s.new_frame_token(Some(index as u32)) {
        let _ = s.pcl_set_marker(sl::PCLMarker::ePresentEnd, token);
        MARKERS.fetch_add(1, Ordering::Relaxed);
    }
    let next = index + 1;
    FRAME.store(next, Ordering::Relaxed);
    if !SLEEP_OFF.load(Ordering::Relaxed)
        && let Ok(token) = s.new_frame_token(Some(next as u32))
    {
        let began = std::time::Instant::now();
        let _ = s.reflex_sleep(token);
        let took = began.elapsed().as_micros() as u64;
        SLEEPS.fetch_add(1, Ordering::Relaxed);
        SLEPT_US.fetch_add(took, Ordering::Relaxed);
        if took > SLEEP_TOO_LONG_US {
            let running = SLOW_SLEEPS.fetch_add(1, Ordering::Relaxed) + 1;
            if running >= SLOW_SLEEPS_RUNNING {
                SLEEP_OFF.store(true, Ordering::Relaxed);
                tracing::warn!(ms = took / 1000, index, "Reflex: its sleep took over 2 s three times running; no further sleep this run (its markers go on)");
            }
        } else {
            SLOW_SLEEPS.store(0, Ordering::Relaxed);
        }
    }
    if index.is_multiple_of(300) {
        tracing::info!(
            "{}",
            line(name(asked()), MARKERS.load(Ordering::Relaxed), SLEEPS.load(Ordering::Relaxed), SLEPT_US.load(Ordering::Relaxed), index)
        );
    }
}

/// `Reflex alone (mode): markers sent, sleeps and their mean`, in the log every 300 presents.
fn line(mode: &str, markers: u64, sleeps: u64, slept_us: u64, presents: u64) -> String {
    let mean = if sleeps == 0 { 0.0 } else { slept_us as f64 / sleeps as f64 / 1000.0 };
    format!("Reflex without frame generation (mode {mode}): {markers} markers sent, {sleeps} sleeps taken (mean {mean:.2} ms), {presents} presents")
}

#[cfg(test)]
mod tests {
    use super::{line, mode_for, sl::ReflexMode};

    #[test]
    fn the_switch_is_off_unless_asked_for() {
        assert_eq!(mode_for(None), ReflexMode::eOff);
        assert_eq!(mode_for(Some("")), ReflexMode::eOff);
        assert_eq!(mode_for(Some("off")), ReflexMode::eOff);
        assert_eq!(mode_for(Some("0")), ReflexMode::eOff);
        assert_eq!(mode_for(Some("nonsense")), ReflexMode::eOff);
    }

    #[test]
    fn on_and_boost_are_told_apart() {
        assert_eq!(mode_for(Some("on")), ReflexMode::eLowLatency);
        assert_eq!(mode_for(Some(" ON ")), ReflexMode::eLowLatency);
        assert_eq!(mode_for(Some("1")), ReflexMode::eLowLatency);
        assert_eq!(mode_for(Some("boost")), ReflexMode::eLowLatencyWithBoost);
        assert_eq!(mode_for(Some("Boost")), ReflexMode::eLowLatencyWithBoost);
    }

    #[test]
    fn the_log_line_names_the_mode_and_the_counts() {
        let text = line("boost", 1500, 300, 600_000, 300);
        assert!(text.contains("mode boost") && text.contains("1500 markers sent") && text.contains("300 sleeps taken (mean 2.00 ms)"), "{text}");
        assert!(line("on", 0, 0, 0, 0).contains("mean 0.00 ms"));
    }
}
