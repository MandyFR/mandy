//! DLSS Ray Reconstruction (`LEONIDA_DLSS_RR=1`, off by default): NVIDIA's NGX feature `RayReconstruction`
//! (`nvngx_dlssd.dll`) in place of DLSS Super Resolution for the title's upscale (`crate::dlss`), denoising the ray
//! traced light as it upscales, guided by the title's G-buffer (`crate::gbuffer`, decoded by `crate::rrdecode`).
//! After the dilih fork (GPL), their gpu crate's `src/dlss.rs` (the ray reconstruction path: availability, presets,
//! the creation hints of NVIDIA's `NGX_D3D12_CREATE_DLSSD_EXT`, the fallback to Super Resolution).
//!
//! It runs only where it means something: a build with DLSS, an NVIDIA card, the DLSS upscaler on
//! (`LEONIDA_UPSCALE=dlss`), hardware ray tracing running (`LEONIDA_HW_RT=1`, `crate::hwrt::active`),
//! `nvngx_dlssd.dll` beside `nvngx_dlss.dll` (`LEONIDA_DLSS_DIR`, else beside the executable) and NGX saying the
//! feature is there for this driver. Anything else: DLSS Super Resolution, with the reason logged once and shown on
//! the F1 menu's Ray Reconstruction row ([`menu_reason`]). A frame without guides (no G-buffer bound lately, the
//! decode pass not made yet) is upscaled by Super Resolution too; a failed creation or evaluation of the ray
//! reconstruction feature turns it off for the rest of the run (Super Resolution from the next frame), never DLSS
//! itself.
//!
//! Switches: `LEONIDA_DLSS_RR=1`; `LEONIDA_DLSS_RR_PRESET=default|D|E|F` (NGX's ray reconstruction model hint;
//! unset: the DLL's own).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The DLL NGX loads ray reconstruction from.
pub(crate) const DLL: &str = "nvngx_dlssd.dll";

/// `LEONIDA_DLSS_RR=1`: ray reconstruction asked for. Read once.
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| asked(std::env::var("LEONIDA_DLSS_RR").ok().as_deref()))
}

fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Why ray reconstruction does not run, first reason first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    /// This executable was built without the `dlss` feature.
    NoDlssBuild,
    /// Not an NVIDIA RTX card (another vendor, or NGX has no Super Resolution for it: a GTX card).
    NotRtx,
    /// The upscaler is not DLSS.
    DlssOff,
    /// Hardware ray tracing does not run (not asked for, or the card has no DXR 1.1).
    NoHardwareRt,
    /// `nvngx_dlssd.dll` is not in the folder NGX loads its features from.
    NoDll,
    /// NGX says the driver is too old for ray reconstruction.
    OldDriver,
    /// NGX does not offer it for another reason (its result code is logged).
    NotOffered,
}

impl Unavailable {
    /// The log's words.
    pub(crate) fn why(self) -> &'static str {
        match self {
            Unavailable::NoDlssBuild => "this build has no DLSS (build-nvidia.ps1 with NVIDIA's DLSS files)",
            Unavailable::NotRtx => "not an NVIDIA RTX card",
            Unavailable::DlssOff => "the upscaler is not DLSS (LEONIDA_UPSCALE=dlss)",
            Unavailable::NoHardwareRt => "hardware ray tracing is off (LEONIDA_HW_RT=1 on a card with DXR 1.1)",
            Unavailable::NoDll => "nvngx_dlssd.dll is missing beside nvngx_dlss.dll (Get-NVIDIA-DLSS.cmd fetches it)",
            Unavailable::OldDriver => "the NVIDIA driver is too old for it",
            Unavailable::NotOffered => "NGX does not offer it on this card and driver",
        }
    }

    /// The F1 menu's words (in `leonida_menu`'s table: translated).
    pub(crate) fn menu(self) -> &'static str {
        match self {
            Unavailable::NoDlssBuild => "Unavailable: this build has no DLSS",
            Unavailable::NotRtx => "Unavailable: needs an NVIDIA RTX card",
            Unavailable::DlssOff => "Unavailable: needs the DLSS upscaler",
            Unavailable::NoHardwareRt => "Unavailable: needs hardware ray tracing",
            Unavailable::NoDll => "Unavailable: nvngx_dlssd.dll is missing",
            Unavailable::OldDriver => "Unavailable: the NVIDIA driver is too old",
            Unavailable::NotOffered => "Unavailable: NGX does not offer it here",
        }
    }
}

/// What NGX's capability parameters say of ray reconstruction (`SuperSamplingDenoising.*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NgxSays {
    pub available: i32,
    pub needs_updated_driver: i32,
    pub init_result: i32,
    pub min_driver: [i32; 2],
}

/// What the availability is decided from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    pub dlss_build: bool,
    /// An NVIDIA card (`None`: not known yet).
    pub nvidia: Option<bool>,
    /// DLSS Super Resolution started (`None`: not tried yet, `Some(false)`: NGX refused it).
    pub dlss_started: Option<bool>,
    pub dlss_on: bool,
    pub hw_rt: bool,
    pub dll: bool,
    /// NGX's words, once DLSS started.
    pub ngx: Option<NgxSays>,
}

/// Why ray reconstruction cannot run with `facts`, or `None` where it can (as far as is known: NGX is asked only
/// once DLSS starts).
pub(crate) fn why_not(f: &Facts) -> Option<Unavailable> {
    if !f.dlss_build {
        return Some(Unavailable::NoDlssBuild);
    }
    if f.nvidia == Some(false) || f.dlss_started == Some(false) {
        return Some(Unavailable::NotRtx);
    }
    if !f.dlss_on {
        return Some(Unavailable::DlssOff);
    }
    if !f.hw_rt {
        return Some(Unavailable::NoHardwareRt);
    }
    if !f.dll {
        return Some(Unavailable::NoDll);
    }
    match f.ngx {
        Some(n) if n.needs_updated_driver != 0 => Some(Unavailable::OldDriver),
        Some(n) if n.available != 1 => Some(Unavailable::NotOffered),
        _ => None,
    }
}

/// NGX's words, set when DLSS starts (`crate::dlss`).
static NGX: OnceLock<NgxSays> = OnceLock::new();
/// Whether DLSS Super Resolution started: unset until tried.
static DLSS_STARTED: OnceLock<bool> = OnceLock::new();
/// A ray reconstruction creation or evaluation failed: Super Resolution for the rest of the run.
static BROKEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn note_dlss_started(started: bool) {
    let _ = DLSS_STARTED.set(started);
}

pub(crate) fn note_ngx(says: NgxSays) {
    let _ = NGX.set(says);
}

/// Ray reconstruction failed (`why`): Super Resolution from now on, said once.
pub(crate) fn broke(why: &str) {
    if !BROKEN.swap(true, Relaxed) {
        tracing::warn!("DLSS Ray Reconstruction failed ({why}); DLSS Super Resolution does the upscaling from now on");
    }
}

pub(crate) fn broken() -> bool {
    BROKEN.load(Relaxed)
}

/// The folder NGX loads its feature DLLs from, as `crate::dlss` names it to NGX.
pub(crate) fn dll_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("LEONIDA_DLSS_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf()))
}

fn dll_there() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| dll_dir().is_some_and(|d| d.join(DLL).is_file()))
}

/// Whether the upscaler asked for is DLSS (`LEONIDA_UPSCALE=dlss`, as play-nvidia.ps1 and the F1 menu set it).
fn dlss_asked() -> bool {
    std::env::var("LEONIDA_UPSCALE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("dlss"))
}

/// This run's facts.
#[cfg(windows)]
fn facts() -> Facts {
    Facts {
        dlss_build: cfg!(feature = "dlss"),
        nvidia: crate::host::host().and_then(|h| h.adapter_vendor_id()).map(|v| v == 0x10DE),
        dlss_started: DLSS_STARTED.get().copied(),
        dlss_on: dlss_asked(),
        hw_rt: crate::hwrt::active(),
        dll: dll_there(),
        ngx: NGX.get().copied(),
    }
}

/// Why ray reconstruction does not run in this run (`None`: it may), for the upscale and the menu.
#[cfg(windows)]
pub(crate) fn unavailable() -> Option<Unavailable> {
    why_not(&facts())
}

/// The F1 row's help line when ray reconstruction cannot run, else `None` (the row's own help).
#[cfg(windows)]
pub(crate) fn menu_reason() -> Option<&'static str> {
    unavailable().map(Unavailable::menu)
}

/// Why the last upscale did not use ray reconstruction (`None`: it did, or it was not asked); a line when it changes.
static FELL_BACK: Mutex<Option<&'static str>> = Mutex::new(None);

pub(crate) fn fell_back(why: Option<&'static str>) {
    let was = std::mem::replace(&mut *FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()), why);
    if was != why {
        match why {
            Some(why) => tracing::info!("DLSS Ray Reconstruction: Super Resolution in its place ({why})"),
            None => tracing::info!("DLSS Ray Reconstruction: it does the upscaling"),
        }
    }
}

/// `LEONIDA_DLSS_RR_PRESET`: ray reconstruction's model (`NVSDK_NGX_RayReconstruction_Hint_Render_Preset`: default,
/// D, E, F; A to C are gone, G on revert to the default). `None`: not a preset this knows.
pub(crate) fn preset(name: &str) -> Option<u32> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "" | "default" | "0" => 0,
        "d" | "4" => 4,
        "e" | "5" => 5,
        "f" | "6" => 6,
        _ => return None,
    })
}

/// The preset asked for, said once when it is not one [`preset`] knows (the DLL's default then).
pub(crate) fn preset_asked() -> u32 {
    static PRESET: OnceLock<u32> = OnceLock::new();
    *PRESET.get_or_init(|| match std::env::var("LEONIDA_DLSS_RR_PRESET") {
        Ok(name) => preset(&name).unwrap_or_else(|| {
            tracing::warn!("LEONIDA_DLSS_RR_PRESET={name}: not one of default, D, E, F; the DLL's default taken");
            0
        }),
        Err(_) => 0,
    })
}

/// The field of view taken when the title's upscale gives none (as `crate::fg`'s constants).
const FOV_FALLBACK_DEGREES: f32 = 60.0;

/// The camera handed to ray reconstruction: world to view, view to clip, row-major with row vectors (translation in
/// the fourth row, as the title and NGX's samples have them).
///
/// The view space is right-handed, the camera looking down its negative third axis, as the title's camera record
/// has it and as the working port hands it to NGX (after the dilih fork (GPL): their `dlssfg.rs` `View::of`, whose
/// `to_clip` has `-1` in `[2][3]`). With `DLSS.Use.HW.Depth` NGX takes a pixel's view position back from the depth
/// through this matrix: a left-handed one (`+1` there, as this was first) puts every pixel behind the camera for
/// NGX, against the right-handed normals and view it reasons with.
///
/// The title gives its upscale no camera matrices (`crate::fg`'s note): the view is the identity and the projection
/// is made from the dispatch's vertical field of view, near and far planes and the render size's aspect. Their port
/// reads the title's camera record from its memory and falls back to Super Resolution without it; this layer has no
/// such hook yet, so the identity view means the G-buffer's world normals are taken as view-space normals.
/// Unverified in game: see `d3d12/docs/switches.md`'s `LEONIDA_DLSS_RR`.
pub(crate) fn camera(near: f32, far: f32, fov: f32, render: [u32; 2]) -> [[[f32; 4]; 4]; 2] {
    let inverted = near > far;
    let (n, f) = (near.min(far).max(1e-3), near.max(far).min(1e6).max(near.min(far) + 1.0));
    let fov = if fov.is_finite() && fov > 0.01 && fov < 3.1 { fov } else { FOV_FALLBACK_DEGREES.to_radians() };
    let (w, h) = (render[0].max(1) as f32, render[1].max(1) as f32);
    let ys = 1.0 / (fov / 2.0).tan();
    let xs = ys / (w / h);
    // Depth from 0 at the near plane to 1 at the far one, or the other way round (`z` negative in front).
    let (a, b) = if inverted { (n / (f - n), n * f / (f - n)) } else { (f / (n - f), n * f / (n - f)) };
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let to_clip = [[xs, 0.0, 0.0, 0.0], [0.0, ys, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
    [identity, to_clip]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_there() -> Facts {
        Facts {
            dlss_build: true,
            nvidia: Some(true),
            dlss_started: Some(true),
            dlss_on: true,
            hw_rt: true,
            dll: true,
            ngx: Some(NgxSays { available: 1, ..NgxSays::default() }),
        }
    }

    #[test]
    fn only_the_switch_one_asks_for_it() {
        assert!(asked(Some("1")));
        assert!(asked(Some(" 1 ")));
        for v in [None, Some(""), Some("0"), Some("on"), Some("2")] {
            assert!(!asked(v), "{v:?}");
        }
    }

    #[test]
    fn it_runs_only_with_everything_there() {
        assert_eq!(why_not(&all_there()), None);
        // Before DLSS starts NGX has not been asked: nothing known against it yet.
        assert_eq!(why_not(&Facts { ngx: None, dlss_started: None, nvidia: None, ..all_there() }), None);
    }

    #[test]
    fn each_missing_piece_gives_its_reason() {
        let f = all_there();
        assert_eq!(why_not(&Facts { dlss_build: false, ..f }), Some(Unavailable::NoDlssBuild));
        assert_eq!(why_not(&Facts { nvidia: Some(false), ..f }), Some(Unavailable::NotRtx));
        // An NVIDIA card NGX has no Super Resolution for (a GTX): not RTX.
        assert_eq!(why_not(&Facts { dlss_started: Some(false), ..f }), Some(Unavailable::NotRtx));
        assert_eq!(why_not(&Facts { dlss_on: false, ..f }), Some(Unavailable::DlssOff));
        assert_eq!(why_not(&Facts { hw_rt: false, ..f }), Some(Unavailable::NoHardwareRt));
        assert_eq!(why_not(&Facts { dll: false, ..f }), Some(Unavailable::NoDll));
        let old = NgxSays { available: 0, needs_updated_driver: 1, init_result: 0, min_driver: [560, 0] };
        assert_eq!(why_not(&Facts { ngx: Some(old), ..f }), Some(Unavailable::OldDriver));
        let refused = NgxSays { available: 0, ..NgxSays::default() };
        assert_eq!(why_not(&Facts { ngx: Some(refused), ..f }), Some(Unavailable::NotOffered));
    }

    #[test]
    fn the_first_reason_wins() {
        // An AMD card with nothing else: the card is what the player can do nothing about here.
        let amd = Facts { nvidia: Some(false), dlss_on: false, hw_rt: false, dll: false, ngx: None, ..all_there() };
        assert_eq!(why_not(&amd), Some(Unavailable::NotRtx));
        // An RTX card with DLSS on, ray tracing off and no DLL: ray tracing first.
        let f = Facts { hw_rt: false, dll: false, ..all_there() };
        assert_eq!(why_not(&f), Some(Unavailable::NoHardwareRt));
    }

    #[test]
    fn every_reason_has_menu_words() {
        for u in [
            Unavailable::NoDlssBuild,
            Unavailable::NotRtx,
            Unavailable::DlssOff,
            Unavailable::NoHardwareRt,
            Unavailable::NoDll,
            Unavailable::OldDriver,
            Unavailable::NotOffered,
        ] {
            assert!(u.menu().starts_with("Unavailable: "), "{u:?}");
            assert!(leonida_menu::i18n::known(u.menu()), "{u:?}: not in the menu's table");
            assert!(!u.why().is_empty());
        }
    }

    #[test]
    fn rr_presets_follow_the_header() {
        assert_eq!(preset("default"), Some(0));
        assert_eq!(preset(""), Some(0));
        assert_eq!(preset("D"), Some(4));
        assert_eq!(preset(" e "), Some(5));
        assert_eq!(preset("f"), Some(6));
        // A to C are gone, G on revert to the default: refused.
        for gone in ["a", "c", "g", "K"] {
            assert_eq!(preset(gone), None, "{gone}");
        }
    }

    #[test]
    fn the_camera_is_right_handed_as_the_working_port() {
        let [view, clip] = camera(0.1, 1000.0, 60f32.to_radians(), [1920, 1080]);
        for (i, row) in view.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                assert_eq!(*v, if i == j { 1.0 } else { 0.0 });
            }
        }
        let ys = 1.0 / 30f32.to_radians().tan();
        assert!((clip[1][1] - ys).abs() < 1e-5);
        assert!((clip[0][0] - ys * 1080.0 / 1920.0).abs() < 1e-5);
        // Right-handed, as the working port's: w is minus the view z.
        assert_eq!((clip[2][3], clip[3][3]), (-1.0, 0.0));
        // A point in front of the camera (z negative) on the near plane lands at depth 0, on the far plane at 1
        // (z * a + b over w), with a positive w.
        let w = |z: f32, m: &[[f32; 4]; 4]| z * m[2][3] + m[3][3];
        let depth = |z: f32, m: &[[f32; 4]; 4]| (z * m[2][2] + m[3][2]) / w(z, m);
        assert!(w(-0.1, &clip) > 0.0);
        assert!(depth(-0.1, &clip).abs() < 1e-4);
        assert!((depth(-1000.0, &clip) - 1.0).abs() < 1e-4);
        assert!(depth(-10.0, &clip) > 0.0 && depth(-10.0, &clip) < 1.0);
        // Inverted depth (near > far, as the title passes it then): near at 1, far at 0.
        let [_, inv] = camera(1000.0, 0.1, 60f32.to_radians(), [1920, 1080]);
        assert!((depth(-0.1, &inv) - 1.0).abs() < 1e-4);
        assert!(depth(-1000.0, &inv).abs() < 1e-4);
        assert_eq!(inv[2][3], -1.0);
        // The working port's matrix for its camera (`View::of`), entry by entry.
        let (n, f) = (0.1f32, 1000.0f32);
        assert!((clip[2][2] - f / (n - f)).abs() < 1e-6 && (clip[3][2] - n * f / (n - f)).abs() < 1e-3);
        assert!((inv[2][2] - n / (f - n)).abs() < 1e-6 && (inv[3][2] - n * f / (f - n)).abs() < 1e-3);
        // No field of view given: 60 degrees, as frame generation takes it.
        assert_eq!(camera(0.1, 1000.0, 0.0, [1920, 1080])[1], clip);
        assert_eq!(camera(0.1, 1000.0, f32::NAN, [1920, 1080])[1], clip);
    }
}
