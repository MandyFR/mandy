//! Which path DLSS frame generation takes when nobody named one: NVIDIA
//! Streamline on an RTX 40 or 50 that has its files, leonida's own path
//! (NGX, [`crate::dlssfg`]) everywhere else and wherever Streamline gives
//! way; and what is said, and kept for the next start, when it does.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::*};

use crate::mfg::Arch;

/// A path of DLSS frame generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// NVIDIA Streamline (with leonida's own path behind it).
    Streamline,
    /// leonida's own path (NGX) alone.
    Own,
}

/// What an RTX 40 takes where nothing is named. `Way::Own` here goes back to
/// leonida's own path on all of them; nothing else has to change.
const RTX_40: Way = Way::Streamline;
/// The same for an RTX 50.
const RTX_50: Way = Way::Streamline;
/// What an RTX 40 takes for 3x and up, with the built-in MFG Unlocker, where
/// [`RTX_40`] is Streamline. Through Streamline it needs a number raised in
/// NVIDIA's model ([`crate::mfg::raise_streamline_most`]): an RTX 4070 Laptop
/// at 1440p showed 61 frames a second so, 1.7 ms from one interval to the next,
/// against 60 and 14.2 ms on leonida's own path (2026-12-16, one run each).
/// Taken up at the start: one path has the whole run.
const RTX_40_PAST_2X: Way = Way::Streamline;

/// What [`choose`] goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// `LEONIDA_FG_BACKEND` names a backend: the environment's, or one picked
    /// in the settings menu (its "auto" is kept nowhere and names none).
    pub named: bool,
    /// OptiScaler is next to `leonida.exe`: `leonida run`'s own rule stands.
    pub optiscaler: bool,
    /// Streamline's files are all there ([`super::find_runtime`]).
    pub files: bool,
    pub arch: Arch,
    pub wine: bool,
    /// Streamline showed no generated frame at an earlier start with this
    /// driver and these files ([`remember`]).
    pub remembered: bool,
}

/// The path picked by itself at the start ([`choose`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Nothing is picked here: a backend is named, or the rules that were
    /// there before stand (MFG Unlocker, OptiScaler), else NGX.
    AsBefore,
    Streamline,
    /// The card would have Streamline, whose files are not all there.
    MissingFiles,
    /// The card would have Streamline, which made nothing last time.
    Remembered,
}

/// The rule: Streamline on an RTX 40 or 50 with its files ([`RTX_40`],
/// [`RTX_50`]), unless a backend is named. Elsewhere nothing changes.
pub fn choose(facts: Facts) -> Choice {
    choose_with(facts, RTX_40, RTX_50)
}

fn choose_with(facts: Facts, rtx_40: Way, rtx_50: Way) -> Choice {
    let way = match facts.arch {
        Arch::Ada => rtx_40,
        Arch::Blackwell => rtx_50,
        Arch::AmpereTuring | Arch::Other => Way::Own,
    };
    if facts.named || facts.optiscaler || facts.wine || way == Way::Own {
        Choice::AsBefore
    } else if !facts.files {
        Choice::MissingFiles
    } else if facts.remembered {
        Choice::Remembered
    } else {
        Choice::Streamline
    }
}

/// [`choose`] for this process and PC; nothing is picked or kept.
pub fn facts(named: bool, optiscaler: bool) -> Facts {
    let arch = crate::mfg::arch();
    let folder = super::find_runtime().ok();
    Facts {
        named,
        optiscaler,
        files: folder.is_some(),
        arch,
        wine: crate::host::on_wine(),
        remembered: folder.is_some_and(|dir| kept_file().is_some_and(|file| is_kept(&file, &versions(&dir)))),
    }
}

/// The path was picked by [`pick`], not named nor asked for by a tool.
static AUTOMATIC: AtomicBool = AtomicBool::new(false);
/// This process runs the title ([`pick`]): only then is Streamline loaded
/// (not by the processes that only make pipelines).
static TITLE: AtomicBool = AtomicBool::new(false);

/// `LEONIDA_FG_BACKEND` names a backend: the player's choice stands.
pub(super) fn named() -> bool {
    // (Asked at every present; the variable is set before the first.)
    static NAMED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NAMED.get_or_init(|| std::env::var("LEONIDA_FG_BACKEND").is_ok_and(|v| !v.trim().is_empty()))
}

pub(super) fn automatic() -> bool {
    AUTOMATIC.load(Acquire)
}

pub(super) fn runs_the_title() -> bool {
    TITLE.load(Acquire)
}

/// `leonida run`'s pick at the start of a game, after its rules for MFG
/// Unlocker and OptiScaler (`optiscaler`: it is next to `leonida.exe`) and
/// before the host device. `named`: `LEONIDA_FG_BACKEND` names a backend.
pub fn pick(named: bool, optiscaler: bool) -> Choice {
    TITLE.store(true, Release);
    if super::preferred() {
        // Picked for a tool already.
        return Choice::AsBefore;
    }
    let choice = choose(facts(named, optiscaler));
    match choice {
        Choice::AsBefore => {}
        Choice::Streamline => {
            AUTOMATIC.store(true, Release);
            super::prefer();
        }
        Choice::MissingFiles => {
            let file = super::find_runtime().err().map_or(super::INTERPOSER, |m| m.file);
            fell_back(Fallback::Missing(file));
        }
        Choice::Remembered => fell_back(Fallback::Remembered),
    }
    choice
}

/// The line the log and `leonida fg-tools` have for a choice; none where
/// nothing is picked.
pub fn line(choice: Choice) -> Option<String> {
    Some(match choice {
        Choice::AsBefore => return None,
        Choice::Streamline => {
            "frame generation: NVIDIA Streamline picked for DLSS on this RTX 40/50 (LEONIDA_FG_BACKEND not set)".to_owned()
        }
        Choice::MissingFiles => {
            let missing = super::find_runtime().err();
            let file = missing.as_ref().map_or(super::INTERPOSER, |m| m.file);
            let searched: Vec<String> =
                missing.iter().flat_map(|m| &m.searched).map(|p| p.display().to_string()).collect();
            format!(
                "frame generation: Streamline's {file} was not found (looked in: {}), so DLSS frame generation goes \
                 through leonida's own path, whose frames are shown less evenly; the launcher's PC SETUP installs it",
                if searched.is_empty() { "no folder".to_owned() } else { searched.join(", ") }
            )
        }
        Choice::Remembered => format!(
            "frame generation: Streamline showed no generated frame at an earlier start with this driver and these \
             files, so DLSS frame generation goes through leonida's own path until one of them changes \
             (LEONIDA_FG_BACKEND=streamline, or Streamline in the menu, tries it again{})",
            kept_file().map_or(String::new(), |f| format!("; kept in {}", f.display()))
        ),
    })
}

/// Whether `count` frames generated to each are meant for leonida's own path
/// though Streamline was picked by itself ([`RTX_40_PAST_2X`]).
pub(crate) fn past_2x_is_own(count: u32) -> bool {
    count >= 2
        && automatic()
        && past_2x_rule(RTX_40_PAST_2X, crate::mfg::arch(), crate::mfg::enabled(), crate::mfg::external_loaded())
}

/// The rule of [`past_2x_is_own`]. (An external MFG Unlocker generates through
/// Streamline alone; without one the card has no 3x on either path.)
fn past_2x_rule(way: Way, arch: Arch, unlocker: bool, external: bool) -> bool {
    way == Way::Own && arch == Arch::Ada && unlocker && !external
}

/// Whether Streamline's most generated frames are raised before it reads them:
/// only where the player chose Streamline (`LEONIDA_FG_BACKEND`, the menu), or
/// where 3x and up are meant to go through it on an RTX 40.
pub(super) fn raises_most() -> bool {
    super::asks_streamline(std::env::var_os("LEONIDA_FG_BACKEND").as_deref()) || RTX_40_PAST_2X == Way::Streamline
}

/// Whether Streamline is loaded at this start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Load {
    Now,
    /// Another generator than DLSS is chosen: nothing of Streamline runs.
    OtherGenerator,
    /// 3x or more is asked for on an RTX 40 ([`past_2x_is_own`]): as without
    /// Streamline, on leonida's own swap chain.
    Past2x,
    /// No frame generation asked for at the start, nor `LEONIDA_SL_PRELOAD=1`.
    NotAsked,
}

/// The rule of [`loads`]: a path named or asked for by a tool is always
/// loaded; the automatic one only with DLSS as the generator (`generator`, as
/// [`crate::dlssfg::asked_generator`]: 0 none named, 1 DLSS), and, without
/// `preload`, only where frames are asked for (`count`) at the start.
fn load_rule(automatic: bool, generator: u32, count: u32, preload: bool, past_2x: bool) -> Load {
    if !automatic {
        Load::Now
    } else if generator > 1 {
        Load::OtherGenerator
    } else if past_2x {
        Load::Past2x
    } else if count == 0 && !preload {
        Load::NotAsked
    } else {
        Load::Now
    }
}

/// Whether Streamline is loaded at this start: where frame generation is on
/// then. With `LEONIDA_SL_PRELOAD=1` (off unless asked) it is even where it
/// starts off, so that the menu can turn it on later: the swap chain has to be
/// Streamline's from the start. Off, because a game without frame generation
/// would start some four seconds later (an RTX 4070 Laptop) and present through
/// its proxy for nothing. As skuza-oss/vodka (`streamline::init`, every run whose folder
/// has the files), GPL-3.0-or-later.
pub(crate) fn loads() -> Load {
    let preload = std::env::var("LEONIDA_SL_PRELOAD").is_ok_and(|v| v.trim() == "1");
    let count = crate::dlssfg::asked_count();
    load_rule(automatic(), crate::dlssfg::asked_generator(), count, preload, past_2x_is_own(count))
}

/// Why DLSS frame generation goes through leonida's own path though
/// Streamline was meant for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fallback {
    /// A file of Streamline's is not there.
    Missing(&'static str),
    Remembered,
    /// It was not loaded at this start ([`Load`]); it is at the next.
    NextStart,
    /// It did not start: the reason.
    Failed(String),
    /// It ran and showed no generated frame.
    NoFrames,
    /// It ran and its frame generation was never on: a call refused.
    NeverOn,
    /// Streamline refused: Windows' hardware-accelerated GPU scheduling (HAGS) is off.
    NoHardwareScheduling,
}

impl Fallback {
    /// What Streamline's refusal comes to: `code` is its answer when it named
    /// one, `reason` the words of the failure when the player cannot mend it.
    pub(crate) fn for_refusal(code: Option<i32>, reason: String) -> Fallback {
        match code {
            Some(super::abi::RESULT_OS_DISABLED_HWS) => Fallback::NoHardwareScheduling,
            _ => Fallback::Failed(reason),
        }
    }
}

static FALLBACK: Mutex<Option<Fallback>> = Mutex::new(None);

/// Streamline gives way to leonida's own path, for the reason `why`: said in
/// the log and kept for the menu ([`note`]).
pub(crate) fn fell_back(why: Fallback) {
    match &why {
        Fallback::Failed(reason) => tracing::warn!(
            "frame generation: Streamline is not used in this run ({reason}); DLSS frame generation goes through leonida's own path (NGX)"
        ),
        Fallback::NoFrames => tracing::warn!(
            "frame generation: Streamline showed no generated frame, off-and-on cycles included; DLSS frame generation goes through leonida's own path (NGX) from here on"
        ),
        Fallback::NeverOn => tracing::warn!(
            "frame generation: Streamline's never turned on though the frames had its inputs (its lines above say why); DLSS frame generation goes through leonida's own path (NGX) until the next start"
        ),
        Fallback::NoHardwareScheduling => tracing::warn!(
            "frame generation: Streamline refused it because hardware-accelerated GPU scheduling (HAGS) is off in Windows; turn it on in Settings > System > Display > Graphics > Change default graphics settings, restart the PC, and DLSS frame generation goes through Streamline again. Until then it goes through leonida's own path (NGX)"
        ),
        // Their lines are [`line`]'s and the host's.
        Fallback::Missing(_) | Fallback::Remembered | Fallback::NextStart => {}
    }
    *FALLBACK.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
}

/// For the player's notice (`crate::fg_notice`): Streamline was meant for
/// DLSS's frames and does not make them in this run.
pub(crate) fn gave_way() -> Option<crate::fg_notice::Why> {
    use crate::fg_notice::Why;
    match FALLBACK.lock().unwrap_or_else(|e| e.into_inner()).as_ref()? {
        Fallback::Missing(_) => Some(Why::NoFiles),
        Fallback::NoHardwareScheduling => Some(Why::NoHardwareScheduling),
        Fallback::Failed(_) | Fallback::NoFrames | Fallback::NeverOn => Some(Why::GaveWay),
        // Nothing is wrong: said in the menu alone.
        Fallback::Remembered | Fallback::NextStart => None,
    }
}

/// For the menu's status: why Streamline does not make DLSS's frames, where
/// it was meant to.
pub(crate) fn note() -> Option<String> {
    use leonida_core::i18n::{format, text};
    // Where the menu has the path chosen by hand (`leonida_hle`'s tests: it is there).
    let row = ["look.tab.advanced", "look.start.fg_backend.label"].map(text);
    if past_2x_is_own(crate::dlssfg::asked_count()) {
        return Some(text("status.fg_sl_past_2x").to_owned());
    }
    let why = FALLBACK.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    Some(match why {
        Fallback::Missing(file) => format("status.fg_sl_missing", &[&file]),
        Fallback::Remembered => format("status.fg_sl_remembered", &[&row[0], &row[1]]),
        Fallback::NextStart => text("status.fg_sl_next_start").to_owned(),
        Fallback::Failed(reason) => format("status.fg_sl_failed", &[&reason]),
        Fallback::NoFrames => format("status.fg_sl_no_frames", &[&row[0], &row[1]]),
        Fallback::NeverOn => format("status.fg_sl_failed", &[&"its frame generation never turned on"]),
        Fallback::NoHardwareScheduling => format(
            "status.fg_sl_failed",
            &[&"hardware-accelerated GPU scheduling is off in Windows (Settings > System > Display > Graphics)"],
        ),
    })
}

/// Where a Streamline that made nothing is kept for the next start: a file of
/// the user's data folder.
fn kept_file() -> Option<PathBuf> {
    let config = leonida_core::Config::load().ok()?;
    Some(config.data_subdir("streamline").ok()?.join("no-frames.txt"))
}

/// What a kept failure holds for: the card's driver, Streamline's files in
/// `dir` and this build. Another of any of them, and it is forgotten.
fn versions(dir: &Path) -> String {
    // (The version too: released builds have all been "dev".)
    let version = option_env!("LEONIDA_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    let mut out = format!("build {} {version}\ndriver {}\n", crate::host::build_name(), super::driver().unwrap_or_default());
    for file in [super::INTERPOSER, super::PLUGINS[1], crate::dlssfg::DLSSG_FILE] {
        let version = crate::dlssfg::file_version_at(&dir.join(file)).unwrap_or_default();
        out.push_str(&format!("{file} {}.{}.{}.{}\n", version[0], version[1], version[2], version[3]));
    }
    out
}

/// `file` keeps a failure of exactly `versions`.
fn is_kept(file: &Path, versions: &str) -> bool {
    std::fs::read_to_string(file).is_ok_and(|kept| kept == versions)
}

/// Streamline ran and showed no generated frame: kept, so the next start
/// takes leonida's own path at once.
pub(super) fn remember() {
    let (Some(file), Ok(dir)) = (kept_file(), super::find_runtime()) else { return };
    match std::fs::write(&file, versions(&dir)) {
        Ok(()) => tracing::info!(
            file = %file.display(),
            "Streamline: kept that it showed no generated frame, until the driver, Streamline or this build changes"
        ),
        Err(error) => tracing::warn!(%error, file = %file.display(), "Streamline: its failure was not kept; the next start tries it again"),
    }
}

/// Streamline showed a generated frame: what was kept against it goes.
pub(super) fn forget() {
    if let Some(file) = kept_file().filter(|f| f.is_file())
        && std::fs::remove_file(&file).is_ok()
    {
        tracing::info!("Streamline: it generates again; the failure kept from an earlier start is forgotten");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_for_hardware_scheduling_is_told_to_the_player() {
        let why = || "DLSS Frame Generation or Reflex is not supported on this adapter (see above)".to_owned();
        let fell = Fallback::for_refusal(Some(super::super::abi::RESULT_OS_DISABLED_HWS), why());
        assert_eq!(fell, Fallback::NoHardwareScheduling);
        *FALLBACK.lock().unwrap_or_else(|e| e.into_inner()) = Some(fell);
        assert_eq!(gave_way(), Some(crate::fg_notice::Why::NoHardwareScheduling));
        *FALLBACK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // Any other answer stays the generic one.
        let other = Fallback::for_refusal(Some(super::super::abi::RESULT_ADAPTER_NOT_SUPPORTED), why());
        assert_eq!(other, Fallback::Failed(why()));
        assert_eq!(Fallback::for_refusal(None, why()), Fallback::Failed(why()));
    }

    /// With Streamline as both families' default, whatever it is now.
    fn on_both(facts: Facts) -> Choice {
        choose_with(facts, Way::Streamline, Way::Streamline)
    }

    const CARD: Facts =
        Facts { named: false, optiscaler: false, files: true, arch: Arch::Ada, wine: false, remembered: false };

    #[test]
    fn rtx_40_and_50_with_the_files_take_streamline() {
        assert_eq!(on_both(CARD), Choice::Streamline);
        assert_eq!(on_both(Facts { arch: Arch::Blackwell, ..CARD }), Choice::Streamline);
        assert_eq!(on_both(Facts { files: false, ..CARD }), Choice::MissingFiles);
        assert_eq!(on_both(Facts { remembered: true, ..CARD }), Choice::Remembered);
    }

    /// Each family's default turns over alone, whatever the two are now.
    #[test]
    fn each_family_has_its_own_default() {
        let ada = CARD;
        let blackwell = Facts { arch: Arch::Blackwell, ..CARD };
        assert_eq!(choose_with(ada, Way::Own, Way::Streamline), Choice::AsBefore);
        assert_eq!(choose_with(blackwell, Way::Own, Way::Streamline), Choice::Streamline);
        assert_eq!(choose_with(ada, Way::Streamline, Way::Own), Choice::Streamline);
        assert_eq!(choose_with(blackwell, Way::Streamline, Way::Own), Choice::AsBefore);
        // Back to leonida's own path: not even a missing file is said.
        assert_eq!(choose_with(Facts { files: false, ..ada }, Way::Own, Way::Own), Choice::AsBefore);
    }

    /// With [`RTX_40_PAST_2X`] turned over, 3x and up on an RTX 40 stay on
    /// leonida's own path while 2x is Streamline's; not without the unlocker, with an external one, or on
    /// an RTX 50, whose 3x and 4x are its own.
    #[test]
    fn past_2x_an_rtx_40_takes_the_path_of_its_constant() {
        assert!(past_2x_rule(Way::Own, Arch::Ada, true, false));
        assert!(!past_2x_rule(Way::Own, Arch::Ada, false, false));
        assert!(!past_2x_rule(Way::Own, Arch::Ada, true, true));
        assert!(!past_2x_rule(Way::Own, Arch::Blackwell, true, false));
        assert!(!past_2x_rule(Way::Streamline, Arch::Ada, true, false));
        assert_eq!(load_rule(true, 1, 2, true, true), Load::Past2x);
        assert_eq!(load_rule(false, 1, 2, true, true), Load::Now, "named");
    }

    #[test]
    fn a_named_backend_other_cards_wine_and_optiscaler_change_nothing() {
        for facts in [
            Facts { named: true, ..CARD },
            Facts { named: true, files: false, ..CARD },
            Facts { arch: Arch::AmpereTuring, ..CARD },
            Facts { arch: Arch::Other, ..CARD },
            Facts { arch: Arch::Other, files: false, ..CARD },
            Facts { wine: true, ..CARD },
            Facts { optiscaler: true, ..CARD },
        ] {
            assert_eq!(on_both(facts), Choice::AsBefore, "{facts:?}");
        }
    }

    #[test]
    fn the_automatic_path_loads_only_for_dlss_and_before_it_is_asked_with_the_preload() {
        // Frame generation off at the start: loaded all the same, unless told not to.
        assert_eq!(load_rule(true, 0, 0, true, false), Load::Now);
        assert_eq!(load_rule(true, 1, 0, true, false), Load::Now);
        assert_eq!(load_rule(true, 0, 0, false, false), Load::NotAsked);
        assert_eq!(load_rule(true, 0, 1, false, false), Load::Now);
        // FSR, MVFG, DittoSR and XeSS: nothing of Streamline.
        for generator in 2..=5 {
            for count in [0, 1] {
                assert_eq!(load_rule(true, generator, count, true, false), Load::OtherGenerator);
                // Named, or asked for by a tool: as before.
                assert_eq!(load_rule(false, generator, count, false, false), Load::Now);
            }
        }
    }

    #[test]
    fn a_kept_failure_holds_for_the_same_versions_only() {
        let file = std::env::temp_dir().join(format!("leonida-no-frames-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let with = |driver: u32, streamline: &str| format!("build v\ndriver {driver}\nsl.interposer.dll {streamline}\n");
        assert!(!is_kept(&file, &with(1, "2.14.16.0")));
        std::fs::write(&file, with(1, "2.14.16.0")).unwrap();
        assert!(is_kept(&file, &with(1, "2.14.16.0")));
        assert!(!is_kept(&file, &with(2, "2.14.16.0")), "another driver");
        assert!(!is_kept(&file, &with(1, "2.15.0.0")), "another Streamline");
        let _ = std::fs::remove_file(&file);
    }
}
