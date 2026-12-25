//! The brightness the title draws its HDR highlights for: the screen's, where the player has chosen none
//! (`LEONIDA_HDR_SCREEN_PEAK`).
//!
//! The title makes its HDR picture for the peak in its settings, 1,000 nits as it comes, whatever the screen
//! is; the screen is told its own. On one that goes to 600 everything between the two is cut: the sun, lamps
//! and signs are flat white. A console sends its player to a page to set the peak by eye; here Windows says
//! what the screen's is.
//!
//! [`peak_for`] is the rule. A peak the player chose is never touched: one in F1 or `settings.ini` (1,000 too, if
//! that is what they chose), and one set in the title's own HDR page, which is any other than its 1,000. Else the
//! picture is drawn for the screen's peak where that is under 1,000, and never for less than 400, the least the
//! title offers. It is not raised: Windows gives 1,499 for a screen that does not say, and a picture made for
//! more than the screen shows is the fault this mends.
//!
//! The title's settings keep their value: it is what the title is *given* that changes ([`given`], from the hook on
//! the function that takes the HDR settings, `apps/leonida` `hdr_peak.rs`). So nothing of this is saved, the next
//! screen gets its own, and F1 and the title's page show what the player left.
//!
//! The title takes these settings when they change. What decides here can change without them: the screen's
//! peak is known only once the title has asked for HDR, and a player who picks 1,000 in F1 picks what the block
//! has already. [`keep_up`], once a frame while HDR is on, has the title take them again then.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use leonida_game::settings::{SETTINGS, Target};

use super::Opt;

/// The setting's key.
const KEY: &str = "hdr_peak_brightness";
/// The peak the title's settings come with, and the least it offers, in nits.
const TITLES: u32 = 1000;
const LEAST: u32 = 400;

/// The peak the title was last given; 0 before.
static GIVEN: AtomicU32 = AtomicU32::new(0);
/// Where the manager keeps the current block, and what has the title take the HDR settings of a block again.
static HOOK: OnceLock<(usize, unsafe fn(*const u8))> = OnceLock::new();

/// Where the title's settings block holds its peak.
pub fn peak_at() -> Option<usize> {
    SETTINGS
        .iter()
        .find(|s| s.key == KEY)
        .and_then(|s| match s.target {
            Target::Field { at, .. } => Some(at),
            _ => None,
        })
}

/// The peak to draw for, the title's settings having `kept`.
fn peak_for(kept: u32, chosen: bool, screen: Option<f32>) -> u32 {
    match screen {
        Some(peak) if !chosen && kept == TITLES => (peak.round() as u32).clamp(LEAST, TITLES),
        _ => kept,
    }
}

/// Whether the title, last given the peak `given`, is to take its settings again ([`peak_for`] with the rest).
fn due(given: u32, kept: u32, chosen: bool, screen: Option<f32>) -> bool {
    given != peak_for(kept, chosen, screen)
}

/// Whether the player has a peak of their own in F1 or the settings file.
fn chosen(opts: &[Opt]) -> bool {
    opts.iter()
        .any(|o| o.def.key == KEY && o.written().is_some())
}

/// What the title is to be given for the peak its settings have, as it takes them: on a thread that does not hold the
/// settings' lock.
pub fn given(kept: u32) -> u32 {
    let chosen = super::state().as_ref().is_some_and(|s| chosen(&s.opts));
    let peak = peak_for(kept, chosen, leonida_gpu::hdr::told_peak());
    let before = GIVEN.swap(peak, Ordering::Relaxed);
    if before != peak && peak != kept {
        tracing::info!(
            "HDR: the title draws its highlights for {peak} nits, the screen's peak, and not for the {kept} its settings come \
             with (LEONIDA_HDR_SCREEN_PEAK; a peak chosen in F1 or in the game is kept)"
        );
    } else if before != peak && before != 0 {
        tracing::info!(
            "HDR: the title draws its highlights for {peak} nits, as its settings have it"
        );
    }
    peak
}

/// The hook is placed: `again` has the title take the HDR settings of a block, whose place in the manager is
/// `current_at`.
pub fn hooked(current_at: usize, again: unsafe fn(*const u8)) {
    let _ = HOOK.set((current_at, again));
}

/// Has the title take its HDR settings again where it draws for another peak than it should now. Once a frame, from the
/// condition of its settings manager's update ([`super::asking`]).
///
/// # Safety
/// `manager` is the title's settings manager, whose current block no thread writes meanwhile.
pub(super) unsafe fn keep_up(manager: usize) {
    let Some(&(current_at, again)) = HOOK.get() else {
        return;
    };
    if !leonida_gpu::hdr::hdr_active() {
        return;
    }
    let Some(at) = peak_at() else { return };
    // The menu may be at it: then the next frame.
    let Some(chosen) = super::STATE
        .try_lock()
        .ok()
        .map(|s| s.as_ref().is_some_and(|s| chosen(&s.opts)))
    else {
        return;
    };
    let block = (manager + current_at) as *const u8;
    // SAFETY: a dword of the manager's current block, and `again` of that block (this function's contract).
    unsafe {
        let kept = block.add(at).cast::<u32>().read_unaligned();
        if due(
            GIVEN.load(Ordering::Relaxed),
            kept,
            chosen,
            leonida_gpu::hdr::told_peak(),
        ) {
            again(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_s_own_peak_follows_a_darker_screen() {
        for (screen, drawn) in [
            (603.2, 603),
            (999.6, 1000),
            (400.0, 400),
            (270.0, 400),
            (0.0, 400),
        ] {
            assert_eq!(peak_for(TITLES, false, Some(screen)), drawn, "{screen}");
        }
        // A brighter screen, one that does not say (Windows' 1,499), and none known: as the title has it.
        for screen in [Some(1000.0), Some(1499.0), Some(4000.0), None] {
            assert_eq!(peak_for(TITLES, false, screen), TITLES, "{screen:?}");
        }
    }

    #[test]
    fn a_peak_the_player_chose_is_never_touched() {
        for screen in [Some(270.0), Some(600.0), Some(1499.0), None] {
            for kept in [400, 500, 900, 1000, 1500, 4000] {
                assert_eq!(
                    peak_for(kept, true, screen),
                    kept,
                    "chosen in F1: {kept} on {screen:?}"
                );
                if kept != TITLES {
                    assert_eq!(
                        peak_for(kept, false, screen),
                        kept,
                        "set in the title's page: {kept} on {screen:?}"
                    );
                }
            }
        }
    }

    /// What decides changes and the title's settings do not: it would never take them again by itself.
    #[test]
    fn the_title_takes_its_settings_again_where_they_did_not_change() {
        let screen = Some(603.0);
        assert!(
            due(0, TITLES, false, screen),
            "it never took them: they were applied before it listened"
        );
        assert!(
            due(TITLES, TITLES, false, screen),
            "it took them before the screen's peak was known"
        );
        assert!(!due(603, TITLES, false, screen));
        // The player picks the figure the settings have already, then the default again.
        assert!(due(603, TITLES, true, screen));
        assert!(!due(TITLES, TITLES, true, screen));
        assert!(due(TITLES, TITLES, false, screen));
        // The title is told to draw SDR.
        assert!(due(603, TITLES, false, None));
    }

    #[test]
    fn a_choice_in_f1_or_the_file_is_the_player_s_and_the_default_is_not() {
        let with = |values: &[(&str, &str)]| chosen(&super::super::tests::options_with(values));
        assert!(!with(&[]));
        assert!(!with(&[("hdr_black_level", "30"), ("hdr", "on")]));
        for peak in ["400", "1000", "4000"] {
            assert!(with(&[(KEY, peak)]), "{peak}");
        }
    }

    /// The two figures are the option's own: the default its text gives, and its first choice.
    #[test]
    fn the_title_s_default_and_its_least_are_the_option_s() {
        let option = SETTINGS.iter().find(|s| s.key == KEY).expect("the option");
        assert!(
            option
                .about
                .ends_with(&format!("The title's default is {TITLES}.")),
            "{}",
            option.about
        );
        assert_eq!(option.choices[0].value, f64::from(LEAST));
        assert_eq!(peak_at(), Some(0x484));
    }
}
