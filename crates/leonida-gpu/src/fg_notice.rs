//! A short notice on the screen that says why frame generation, asked for,
//! shows nothing, or why NVIDIA Streamline gave way to another generator:
//! the F1 menu and the log said it, and players read neither.
//!
//! One box, in the place of the low-commit warning (`crate::low_commit`,
//! which goes first), in plain words: what happens, then what to do. Each
//! reason is shown once a run, for [`SHOWN_FOR`] seconds, and goes as soon as
//! it no longer holds. `LEONIDA_FG_NOTICE=0`: never.

use std::sync::Mutex;

/// Why, for the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Why {
    /// No upscaler of the layer's answers the title: no generator has inputs.
    NeedsUpscaler,
    /// Streamline is on and the window is without the focus.
    NoFocus,
    /// The generator asked for does not start: FSR does.
    NotStarted,
    /// Neither it nor FSR: Mandy's own does.
    OnlyMvfg,
    /// None starts.
    NoneStarts,
    /// Intel's does not start.
    NoXess,
    /// Streamline's files are not all there: DLSS's own path generates.
    NoFiles,
    /// Streamline gave way: another generator took over.
    GaveWay,
    /// Streamline refused: Windows' hardware-accelerated GPU scheduling is off.
    NoHardwareScheduling,
}

const ALL: [Why; 9] = [
    Why::NeedsUpscaler,
    Why::NoFocus,
    Why::NotStarted,
    Why::OnlyMvfg,
    Why::NoneStarts,
    Why::NoXess,
    Why::NoFiles,
    Why::GaveWay,
    Why::NoHardwareScheduling,
];

impl Why {
    /// What the player reads: what happens, and what to do (the keys of
    /// `leonida_menu::i18n`'s table).
    fn lines(self) -> [&'static str; 2] {
        match self {
            Why::NeedsUpscaler => [
                "Frame generation is off: it needs DLSS or FSR.",
                "Press F1 and set the upscaler to DLSS or FSR.",
            ],
            Why::NoFocus => ["Frame generation is paused: the game is not the active window.", "Click the game to resume it."],
            Why::NotStarted => [
                "Frame generation did not start on this card.",
                "Press F1 and set the frame generator to FSR.",
            ],
            Why::OnlyMvfg => [
                "Frame generation did not start on this card.",
                "Press F1 and set the frame generator to MVFG.",
            ],
            Why::NoneStarts => [
                "Frame generation did not start on this card.",
                "Press F1: the line under Frame generation says why.",
            ],
            Why::NoXess => [
                "XeSS frame generation did not start: Intel's files are missing or refused.",
                "Press F1 and set the frame generator to FSR.",
            ],
            Why::NoFiles => [
                "Frame generation is less smooth: NVIDIA Streamline is not installed.",
                "Close the game and open PC Setup in the launcher to install it.",
            ],
            Why::GaveWay => [
                "NVIDIA Streamline showed no frames: Mandy generates them another way.",
                "It is a little less smooth. F1 says more.",
            ],
            Why::NoHardwareScheduling => [
                "NVIDIA Streamline refused frame generation: GPU scheduling is off in Windows.",
                "Settings > System > Display > Graphics: turn on hardware GPU scheduling, restart.",
            ],
        }
    }

    /// Seconds in a row it has to hold before it is said: a load or a menu
    /// is not a fault.
    fn after(self) -> u32 {
        match self {
            // (Longer than Streamline waits before it lends its frames
            // (`crate::slfg`): said only where nothing takes them.)
            Why::NoFocus => 8,
            Why::NeedsUpscaler | Why::NotStarted | Why::OnlyMvfg | Why::NoneStarts | Why::NoXess => 12,
            Why::NoFiles | Why::GaveWay | Why::NoHardwareScheduling => 2,
        }
    }
}

/// Seconds a reason stays on the screen.
const SHOWN_FOR: u32 = 15;

#[derive(Default)]
struct Watch {
    /// The reason that holds now and the seconds in a row it has.
    holds: Option<(Why, u32)>,
    /// On the screen, and for how many seconds yet.
    shown: Option<(Why, u32)>,
    /// Said in this run.
    said: [bool; ALL.len()],
}

/// What a second changes on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Show(Why),
    Hide,
}

impl Watch {
    fn second(&mut self, why: Option<Why>) -> Option<Change> {
        self.holds = match (why, self.holds) {
            (None, _) => None,
            (Some(w), Some((before, n))) if w == before => Some((w, n + 1)),
            (Some(w), _) => Some((w, 1)),
        };
        if let Some((shown, left)) = self.shown {
            // (One that gave way or is not there stays so: shown its time.)
            let stays = matches!(shown, Why::NoFiles | Why::GaveWay | Why::NoHardwareScheduling);
            let gone = !stays && why != Some(shown);
            if gone || left <= 1 {
                self.shown = None;
                return Some(Change::Hide);
            }
            self.shown = Some((shown, left - 1));
            return None;
        }
        let (w, n) = self.holds?;
        let said = &mut self.said[w as usize];
        if *said || n < w.after() {
            return None;
        }
        *said = true;
        self.shown = Some((w, SHOWN_FOR));
        Some(Change::Show(w))
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch { holds: None, shown: None, said: [false; ALL.len()] });

fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_FG_NOTICE").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no")))
}

/// Ours is on the screen.
fn on_screen() -> bool {
    WATCH.lock().unwrap_or_else(|e| e.into_inner()).shown.is_some()
}

/// Once a second, from the frame meter: the notices in their turn, then the
/// performance alerts (`crate::overlay::advisor`), where none of them is on the
/// screen nor was at the last second (its box going away is not to take theirs).
pub(crate) fn second() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BEFORE: AtomicBool = AtomicBool::new(false);
    let now = notices() || on_screen();
    let before = BEFORE.swap(now, Ordering::Relaxed);
    crate::overlay::advisor::second(now || before);
}

/// The notices' second. Nothing of this one while the low-commit warning,
/// the full disk's, the ray tracing or the streaming budget's notice, or the one of too few real frames
/// (`crate::fg_low`), whose turn it is first, is on the screen: the overlay has one place. Whether one of those is.
fn notices() -> bool {
    let mut busy = crate::low_commit::on_screen() || crate::measured::on_screen();
    busy |= crate::disk::second(busy || on_screen());
    busy |= crate::rt_notice::second(busy || on_screen());
    busy |= crate::budget_notice::second(busy || on_screen());
    if !wanted() {
        return busy;
    }
    busy |= crate::fg_low::second(busy || on_screen());
    let why = if busy { None } else { crate::dlssfg::why_nothing() };
    let change = {
        let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        if busy {
            // Its box replaced ours.
            watch.shown = None;
            return busy;
        }
        watch.second(why)
    };
    match change {
        None => {}
        Some(Change::Show(w)) => {
            tracing::info!(why = ?w, "frame generation: the player is told on the screen: {} (LEONIDA_FG_NOTICE=0: never)", w.lines()[0]);
            // (They name F1: the player's key for the settings menu, where it is another.)
            let menu = crate::overlay::advisor::menu_key_name();
            let lines = w.lines().map(|line| leonida_menu::i18n::tr(line).replace("F1", &menu));
            crate::low_commit::show(crate::low_commit::boxed(&lines.each_ref().map(String::as_str)));
        }
        Some(Change::Hide) => crate::low_commit::show(Vec::new()),
    }
    busy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_said_once_after_its_time_and_goes_when_it_no_longer_holds() {
        let mut w = Watch::default();
        let mut run = |why, n: u32| (0..n).filter_map(|_| w.second(why)).collect::<Vec<_>>();
        let up = Some(Why::NeedsUpscaler);
        // A load: not long enough.
        assert_eq!(run(up, 11), []);
        assert_eq!(run(None, 1), []);
        assert_eq!(run(up, 11), []);
        assert_eq!(run(up, 1), [Change::Show(Why::NeedsUpscaler)]);
        // Mended while shown: gone at once, and not said again.
        assert_eq!(run(None, 1), [Change::Hide]);
        assert_eq!(run(up, 60), []);
        // Another reason has its own turn, for its time.
        assert_eq!(run(Some(Why::GaveWay), 2), [Change::Show(Why::GaveWay)]);
        assert_eq!(run(None, SHOWN_FOR - 1), []);
        assert_eq!(run(None, 1), [Change::Hide]);
        assert_eq!(run(Some(Why::GaveWay), 60), []);
    }

    #[test]
    fn the_focus_is_asked_for_only_after_streamline_would_have_lent_its_frames() {
        assert!(u64::from(Why::NoFocus.after()) > crate::slfg::UNFOCUSED_FOR.as_secs() + 1);
    }

    /// Each line is in the menu's table (French, Spanish, Portuguese, German,
    /// Russian) and fits the box beside a 4:3 picture.
    #[test]
    fn every_line_is_translated_and_fits() {
        use leonida_menu::i18n::{LANGS, Lang, tr_in};
        for why in ALL {
            for line in why.lines() {
                for lang in LANGS {
                    let said = tr_in(lang, line);
                    assert!(lang == Lang::En || said != line, "{lang:?}: {line}");
                    assert!(said.chars().count() <= 92, "{lang:?}: {said}");
                }
            }
        }
    }
}
