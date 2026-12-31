//! A warning on the screen when Windows is almost out of commit: the memory it
//! can still promise, physical memory and the page files together. What
//! those files may still grow by counts too, as Windows makes them larger
//! when commit nears their present size ([`left`]). When it runs out, allocations fail in the
//! whole process and the game closes with no word of why; players on 16-32 GB
//! of RAM with a small page file meet it first
//! (`docs/troubleshooting-and-crashes.md`).
//!
//! The `memory_warning` option of F1 and the launcher, on by default, turns
//! it off ([`ask`]). `LEONIDA_LOW_COMMIT_MB`, which goes ahead of it: under that many megabytes left to commit (2048
//! where it is unset; `0` turns the warning off) a short notice is laid over
//! the picture, below the F3 pill and a mod's banner at the top (with what the
//! Lua mods draw: `leonida_menu::overlay::notice`, in every build), for
//! [`SHOWN_FOR`], and again every [`AGAIN_AFTER`] while
//! commit stays low. It clears once commit is back above the floor and
//! [`CLEAR_ABOVE`] more, so a figure that hovers at the floor does not make it
//! flicker; it changes at most once every [`CHANGE_EVERY`]. Each time it
//! appears or clears, one log line says so.
//!
//! Cheap: one `GlobalMemoryStatusEx` a second ([`second`], from the frame
//! meter's once-a-second line), none where it is off; the page files are
//! asked about only while that figure is near the floor. The notice is
//! painted on a thread of its own ([`show`]), not by the present.
//!
//! After Darner (TrustNo1/Darner, GPL-3.0-or-later) commit 8f19e38
//! (`DARNER_LOW_COMMIT_MB`, 2048, on): its crash reports with 0.86 GB of
//! swap left came from a page file too small for the run.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const MIB: u64 = 1 << 20;
/// The floor, when no switch names one.
const FLOOR_MB: u64 = 2048;
/// Commit must be this far above the floor before the warning clears.
const CLEAR_ABOVE: u64 = 512 * MIB;
/// With less than this left at the page files' present size, what they may
/// still grow by does not count: Windows takes its time to make one larger,
/// and refuses what is asked for meanwhile.
const AT_ONCE: u64 = 512 * MIB;
/// How long the notice stays on the screen each time.
const SHOWN_FOR: u64 = 30_000;
/// While commit stays low, the notice comes back this long after it last
/// appeared.
const AGAIN_AFTER: u64 = 300_000;
/// The least time between two changes (appear, clear).
const CHANGE_EVERY: u64 = 10_000;

/// What the player reads, top to bottom, before [`hidden_by`]. Plain ASCII: the overlay's fonts.
/// The guide is named where players find it: a package has no `docs`.
const LINES: [&str; 3] = [
    "WARNING: Windows is almost out of memory (commit). The game may close.",
    "Close other apps, or give the page file more room (size, free disk).",
    "Help: troubleshooting-and-crashes.md, git.getmandy.ch/Mandy/Mandy",
];

/// The last line: where the option that hides the warning is, by the player's key for the settings menu and the
/// names it has there (`said`: the words of a key, in the player's language).
fn hidden_by(menu: &str, said: impl Fn(&'static str) -> &'static str) -> String {
    let [tab, section, row] = ["look.tab.display", "look.section.menu", "setting.memory_warning.label"].map(said);
    format!("To hide this: {menu} > {tab} > {section} > {row}")
}

/// The floor a switch's value names, in bytes (0: off); not a number: the default.
fn floor_of(mb: Option<&str>) -> u64 {
    mb.and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(FLOOR_MB)
        .saturating_mul(MIB)
}

/// The floor this run, in bytes (0: not watched).
fn floor() -> u64 {
    static FLOOR: OnceLock<u64> = OnceLock::new();
    *FLOOR.get_or_init(|| floor_of(std::env::var("LEONIDA_LOW_COMMIT_MB").ok().as_deref()))
}

/// The `memory_warning` option ([`ask`]).
static ON: AtomicBool = AtomicBool::new(true);

/// Turns the warning on or off (the `memory_warning` option), from the next second on.
pub fn ask(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether commit is this warning's to tell of in this run: what else is said on the screen
/// (`crate::overlay::advisor`) leaves it to it, also where the player has turned it off.
pub(crate) fn watched() -> bool {
    floor() != 0
}

/// What a look changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// Commit went under the floor, or is still under it after [`AGAIN_AFTER`]: shown.
    Shown,
    /// Shown for [`SHOWN_FOR`]: taken off the screen, commit still low.
    Hidden,
    /// Commit is back above the floor and [`CLEAR_ABOVE`]: taken away.
    Cleared,
}

/// The warning's state, from one look to the next.
#[derive(Default)]
struct Watch {
    /// Commit is under the floor (and not yet back above it and the margin).
    low: bool,
    /// On the screen now.
    shown: bool,
    /// When it last appeared, and when it last changed (ms of `crate::host::now_ms`).
    shown_at: u64,
    changed_at: Option<u64>,
}

impl Watch {
    /// The warning is turned off: as if nothing had been seen. Whether it was on the screen.
    fn stop(&mut self) -> bool {
        std::mem::take(self).shown
    }

    /// A look at `free` bytes left to commit at `now` (ms), against `floor` bytes.
    fn look(&mut self, now: u64, free: u64, floor: u64) -> Option<Change> {
        if floor == 0 {
            return None;
        }
        let may_change = self
            .changed_at
            .is_none_or(|t| now.saturating_sub(t) >= CHANGE_EVERY);
        let change = if !self.low {
            (free < floor && may_change).then(|| {
                self.low = true;
                Change::Shown
            })
        } else if free >= floor.saturating_add(CLEAR_ABOVE) {
            may_change.then(|| {
                self.low = false;
                Change::Cleared
            })
        } else if self.shown && now.saturating_sub(self.shown_at) >= SHOWN_FOR {
            Some(Change::Hidden)
        } else if !self.shown && now.saturating_sub(self.shown_at) >= AGAIN_AFTER {
            Some(Change::Shown)
        } else {
            None
        };
        match change {
            Some(Change::Shown) => (self.shown, self.shown_at) = (true, now),
            Some(Change::Hidden | Change::Cleared) => self.shown = false,
            None => return None,
        }
        self.changed_at = Some(now);
        change
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    low: false,
    shown: false,
    shown_at: 0,
    changed_at: None,
});

/// Where the notice's box starts, in pixels of a 1080-line picture: under
/// what is drawn at the top (the autopilot's banner ends at 80) and the F3
/// pill, and beside the F3 panel (`leonida_menu::hud::corner`).
const AT: (f32, f32) = (344.0, 152.0);

/// The notice's draw list, in pixels of a 1080-line picture: a dark box with
/// the lines in it, at [`AT`].
fn notice() -> Vec<leonida_menu::overlay::Cmd> {
    let hidden = hidden_by(&crate::overlay::advisor::menu_key_name(), leonida_core::i18n::text);
    let [what, how, help] = LINES;
    boxed(&[what, how, help, &hidden])
}

/// The warning is on the screen now (`crate::fg_notice` waits for it).
pub(crate) fn on_screen() -> bool {
    WATCH.lock().unwrap_or_else(|e| e.into_inner()).shown
}

/// How wide `text` is, in letters of the overlay's font: a Chinese character is as wide as two.
pub(crate) fn columns(text: &str) -> usize {
    text.chars().map(|c| if c >= '\u{2e80}' { 2 } else { 1 }).sum()
}

/// [`notice`]'s box with `lines` in it, the first one amber.
pub(crate) fn boxed(lines: &[&str]) -> Vec<leonida_menu::overlay::Cmd> {
    use leonida_menu::overlay::Cmd;
    const SIZE: f32 = 22.0;
    const LINE: f32 = 28.0;
    const PAD: f32 = 12.0;
    let (x, y) = AT;
    // The overlay's fonts are proportional: these lines took 0.5 of the em a
    // character in game (Segoe UI); a little more keeps them inside.
    let longest = lines.iter().map(|l| columns(l)).max().unwrap_or(0) as f32;
    let mut cmds = vec![Cmd::Rect {
        x,
        y,
        w: longest * SIZE * 0.54 + 2.0 * PAD,
        h: lines.len() as f32 * LINE + 2.0 * PAD,
        colour: [16, 16, 16, 215],
    }];
    for (i, text) in lines.iter().enumerate() {
        cmds.push(Cmd::Text {
            x: x + PAD,
            y: y + PAD + i as f32 * LINE,
            text: (*text).to_owned(),
            size: SIZE,
            // The first line amber, the rest white.
            colour: if i == 0 {
                [255, 190, 60, 255]
            } else {
                [240, 240, 240, 255]
            },
        });
    }
    cmds
}

/// Bytes Windows can still commit (`ullAvailPageFile`); `None` where the
/// query fails. What is held for the title ([`crate::page_file`]) is there for it.
pub(crate) fn free_commit() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    ok.then(|| m.ullAvailPageFile + crate::page_file::held())
}

/// Bytes Windows can still promise: what is left with the page files at their
/// present size and, where that is under `enough` and no less than
/// [`AT_ONCE`], what they may still grow by.
/// `None` where the query fails.
pub(crate) fn left(enough: u64) -> Option<u64> {
    free_commit().map(|now| with_growth(now, enough, crate::pipeline::page_files_may_grow))
}

/// `now`, and the page files' `growth` where `now` is from [`AT_ONCE`] to under `enough`.
fn with_growth(now: u64, enough: u64, growth: impl FnOnce() -> u64) -> u64 {
    if (AT_ONCE..enough).contains(&now) { now.saturating_add(growth()) } else { now }
}

/// The calls of [`second`] so far (the meter's test counts them).
static SECONDS: AtomicU64 = AtomicU64::new(0);

/// Called once a second by the frame meter (`crate::host`, with its frame
/// line): reads what is left to commit and looks at it. Nothing where the
/// switch is `0`; turned off by the option, the notice goes. A failed query
/// skips the second.
pub(crate) fn second() {
    SECONDS.fetch_add(1, Ordering::Relaxed);
    if floor() == 0 {
        return;
    }
    if !ON.load(Ordering::Relaxed) {
        let was_shown = WATCH.lock().unwrap_or_else(|e| e.into_inner()).stop();
        if was_shown {
            show(Vec::new());
        }
        return;
    }
    if let Some(free) = left(floor().saturating_add(CLEAR_ABOVE)) {
        look(free);
    }
}

/// The calls of [`second`] so far.
#[cfg(test)]
pub(crate) fn seconds() -> u64 {
    SECONDS.load(Ordering::Relaxed)
}

/// What the overlay is told to show after `change`: the notice, or nothing.
fn drawn(change: Change) -> Vec<leonida_menu::overlay::Cmd> {
    match change {
        Change::Shown => notice(),
        Change::Hidden | Change::Cleared => Vec::new(),
    }
}

/// Tells the overlay to show `cmds` (empty: nothing), on a thread of its own:
/// the first paint makes the overlay's glyph atlas, which the present thread
/// is not to wait for. Two changes are 10 s apart at least ([`CHANGE_EVERY`]).
pub(crate) fn show(cmds: Vec<leonida_menu::overlay::Cmd>) {
    let spawned = std::thread::Builder::new()
        .name("low-commit notice".into())
        .spawn({
            let cmds = cmds.clone();
            move || leonida_menu::overlay::notice(&cmds)
        });
    if spawned.is_err() {
        leonida_menu::overlay::notice(&cmds);
    }
}

/// A look at `free` bytes left to commit.
fn look(free: u64) {
    let floor = floor();
    if floor == 0 {
        return;
    }
    let now = crate::host::now_ms();
    let Some(change) = WATCH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .look(now, free, floor)
    else {
        return;
    };
    match change {
        Change::Shown => {
            tracing::warn!(
                free_commit_mb = free >> 20,
                floor_mb = floor >> 20,
                "Windows is almost out of commit: allocations may fail and the game close; \
                 warning shown on screen (close other apps, or more room for the page file; \
                 docs/troubleshooting-and-crashes.md; Low memory warning in F1 turns it off)"
            );
        }
        Change::Hidden => {}
        Change::Cleared => {
            tracing::info!(
                free_commit_mb = free >> 20,
                floor_mb = floor >> 20,
                "Windows has commit to spare again: the low-commit warning is cleared"
            );
        }
    }
    show(drawn(change));
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const FLOOR: u64 = 2 * GIB;

    #[test]
    fn the_floor_is_the_switch_or_the_default_and_zero_is_off() {
        assert_eq!(floor_of(None), FLOOR_MB * MIB);
        assert_eq!(floor_of(Some("x")), FLOOR_MB * MIB);
        assert_eq!(floor_of(Some(" 512 ")), 512 * MIB);
        assert_eq!(floor_of(Some("0")), 0);
        let mut w = Watch::default();
        assert_eq!(w.look(0, 0, 0), None);
        assert_eq!(w.look(60_000, 0, 0), None);
    }

    #[test]
    fn under_the_floor_it_shows_and_above_it_nothing() {
        let mut w = Watch::default();
        assert_eq!(w.look(0, FLOOR, FLOOR), None);
        assert_eq!(w.look(1_000, 3 * GIB, FLOOR), None);
        assert_eq!(w.look(2_000, FLOOR - 1, FLOOR), Some(Change::Shown));
        assert_eq!(w.look(3_000, FLOOR - 1, FLOOR), None);
    }

    #[test]
    fn it_clears_only_above_the_floor_and_the_margin() {
        let mut w = Watch::default();
        assert_eq!(w.look(0, GIB, FLOOR), Some(Change::Shown));
        // Back at the floor and a little over it: still low, no flicker.
        assert_eq!(w.look(20_000, FLOOR, FLOOR), None);
        assert_eq!(w.look(21_000, FLOOR + CLEAR_ABOVE - 1, FLOOR), None);
        assert_eq!(
            w.look(22_000, FLOOR + CLEAR_ABOVE, FLOOR),
            Some(Change::Cleared)
        );
        // Under the floor again: shown again (ten seconds after the last change).
        assert_eq!(w.look(23_000, GIB, FLOOR), None);
        assert_eq!(w.look(32_000, GIB, FLOOR), Some(Change::Shown));
    }

    #[test]
    fn a_figure_swinging_across_both_lines_changes_at_most_every_ten_seconds() {
        let mut w = Watch::default();
        let mut changes = 0;
        for s in 0..60u64 {
            let free = if s % 2 == 0 { GIB } else { 4 * GIB };
            changes += usize::from(w.look(s * 1_000, free, FLOOR).is_some());
        }
        assert!(changes <= 6, "{changes} changes in a minute");
        assert!(changes >= 2);
    }

    #[test]
    fn while_it_stays_low_it_is_shown_for_a_while_and_again_later() {
        let mut w = Watch::default();
        assert_eq!(w.look(0, GIB, FLOOR), Some(Change::Shown));
        assert_eq!(w.look(SHOWN_FOR - 1, GIB, FLOOR), None);
        assert_eq!(w.look(SHOWN_FOR, GIB, FLOOR), Some(Change::Hidden));
        assert_eq!(w.look(AGAIN_AFTER - 1, GIB, FLOOR), None);
        assert_eq!(w.look(AGAIN_AFTER, GIB, FLOOR), Some(Change::Shown));
        // Hidden, then cleared: one line for the clearing, nothing to take off.
        assert_eq!(
            w.look(AGAIN_AFTER + SHOWN_FOR, GIB, FLOOR),
            Some(Change::Hidden)
        );
        assert_eq!(
            w.look(AGAIN_AFTER + SHOWN_FOR + 1_000, 4 * GIB, FLOOR),
            None
        );
        assert_eq!(
            w.look(AGAIN_AFTER + SHOWN_FOR + CHANGE_EVERY, 4 * GIB, FLOOR),
            Some(Change::Cleared)
        );
    }

    #[test]
    fn what_the_page_files_may_grow_by_counts_only_near_the_end() {
        // Far from the floor nobody asks.
        assert_eq!(with_growth(3 * GIB, 3 * GIB, || unreachable!("not asked")), 3 * GIB);
        assert_eq!(with_growth(GIB, 3 * GIB, || 20 * GIB), 21 * GIB);
        assert_eq!(with_growth(GIB, 3 * GIB, || 0), GIB);
        assert_eq!(with_growth(GIB, 3 * GIB, || u64::MAX), u64::MAX);
        // With next to nothing left now, Windows can be too late to make one larger.
        assert_eq!(with_growth(AT_ONCE, 3 * GIB, || 20 * GIB), AT_ONCE + 20 * GIB);
        assert_eq!(with_growth(AT_ONCE - 1, 3 * GIB, || unreachable!("not asked")), AT_ONCE - 1);
        // One that may still grow gives no warning; one at its end does.
        let mut w = Watch::default();
        assert_eq!(w.look(0, with_growth(GIB, 3 * GIB, || 20 * GIB), FLOOR), None);
        assert_eq!(w.look(1_000, with_growth(GIB, 3 * GIB, || 0), FLOOR), Some(Change::Shown));
    }

    #[test]
    fn the_last_line_names_the_row_as_the_menu_does_and_fits() {
        use leonida_core::i18n::{languages, text_of};
        let en = hidden_by("F1", |key| text_of("en", key).unwrap());
        assert_eq!(en, "To hide this: F1 > Display > Menus > Low memory warning");
        for (tag, _) in languages() {
            let line = hidden_by("F10", |key| text_of(tag, key).unwrap_or_else(|| panic!("{tag}: {key}")));
            assert!(columns(&line) <= 80, "{tag}: {line}");
        }
    }

    #[test]
    fn turned_off_it_goes_and_turned_on_again_it_starts_anew() {
        let mut w = Watch::default();
        assert!(!w.stop(), "nothing on the screen");
        assert_eq!(w.look(0, GIB, FLOOR), Some(Change::Shown));
        assert!(w.stop(), "taken off");
        assert!(!w.stop(), "once");
        assert_eq!(w.look(1_000, GIB, FLOOR), Some(Change::Shown));
    }

    #[test]
    fn a_chinese_line_has_a_box_as_wide_as_it_is() {
        use leonida_menu::overlay::Cmd;
        let wide = |line: &str| match &boxed(&[line])[0] {
            Cmd::Rect { w, .. } => *w,
            _ => unreachable!("the box is first"),
        };
        assert_eq!(wide("光线追踪"), wide("12345678"));
        assert_eq!(columns("свет é ş"), 8);
    }

    #[test]
    fn the_notice_is_a_box_with_every_line_inside_it() {
        use leonida_menu::overlay::Cmd;
        let cmds = notice();
        assert_eq!(cmds.len(), 1 + LINES.len() + 1);
        let Cmd::Rect { x, y, w, h, .. } = cmds[0] else {
            panic!("the box comes first")
        };
        for cmd in &cmds[1..] {
            let Cmd::Text {
                x: tx,
                y: ty,
                size,
                text,
                ..
            } = cmd
            else {
                panic!("then the lines")
            };
            assert!(*tx >= x && *ty >= y && ty + size <= y + h, "{text}");
            assert!(columns(text) <= 80, "{text}");
        }
        assert!(LINES.iter().all(|line| line.is_ascii() && line.len() <= 72));
        assert!(x + w < 1440.0, "fits a 4:3 picture 1080 lines high");
        assert!(y >= 80.0, "under a mod's banner at the top");
        // Under the F3 pill, and beside the panel: at every size, as those are kept readable in a small window.
        for lines in [720u32, 1080, 1440, 2160] {
            use leonida_menu::hud;
            let (at, s) = (hud::corner((lines * 16 / 9, lines)), hud::scale(lines));
            let own = lines as f32 / 1080.0;
            assert!(at.1 + hud::PILL_HEIGHT * s <= y * own, "{lines} lines");
            assert!(at.0 + hud::panel::WIDTH * s <= x * own, "{lines} lines");
        }
    }

    #[test]
    fn shown_draws_the_notice_and_the_rest_take_it_away() {
        assert_eq!(drawn(Change::Shown), notice());
        assert!(drawn(Change::Hidden).is_empty());
        assert!(drawn(Change::Cleared).is_empty());
    }

    #[test]
    fn the_commit_left_is_read_from_windows() {
        // A machine running the tests has some commit left, and less than
        // what 64-bit Windows can address.
        let free = free_commit().expect("GlobalMemoryStatusEx answers");
        assert!(free > 0 && free < 1 << 56, "{free}");
    }
}
