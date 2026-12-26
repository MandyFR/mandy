//! Ray tracing on or off (`LEONIDA_RT`, F1's "Ray tracing").
//!
//! On, unless the player says otherwise, on every card that has what the title's rays need (DirectX ray tracing tier 1.1):
//! the option is for old and small cards, and no card that traces is ever given it by itself. Decided once, as the host
//! device is made ([`settle`]); a change waits for the next start.
//!
//! Off, the title runs as it does and its rays find nothing:
//! - it is told that no bottom level structure has any bytes, its own word for no structure, so it allocates and builds
//!   none; what it asks to be built all the same is not (`crate::rt`);
//! - its programs that trace are bound the layer's empty top level. They are the same programs under the same names, so
//!   no pipeline and no shader of the player's is made again for it, one way or the other;
//! - most of them do not run at all: the title is made to go the way it has where there is nothing to trace
//!   (`apps/leonida` `no_rays.rs`, by [`rays_off`]);
//! - the light those rays would have brought is worked out from the picture instead (`crate::ambient`).
//!
//! A card without tier 1.1 (a GTX 1660) has it off whatever was chosen. Its driver takes none of the programs that trace:
//! it runs their replacements in a build whose rays all miss (`crate::shader_replace::rays_miss`), and what has none is
//! dropped. The game starts there, and few have tried it. One without any ray tracing (a GTX 1650) starts only where the
//! player turned it off (or with `LEONIDA_ALLOW_NO_RT`): nobody has seen the game on one.

use std::sync::OnceLock;

/// The variable, which F1's row sets too (`leonida_hle::settings`).
const VARIABLE: &str = "LEONIDA_RT";

/// D3D12's ray tracing tiers.
const TIER_1_0: i32 = 10;
const TIER_1_1: i32 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    On,
    /// `asked`: by the player; `traces`: the card has what the rays need.
    Off { asked: bool, traces: bool },
}

/// The mode of a card of ray tracing tier `tier` (none: not read) where the player turned it `off` or not; none for a
/// card the run ends on. `allowed`: `LEONIDA_ALLOW_NO_RT`.
fn decide(off: bool, tier: Option<i32>, allowed: bool) -> Option<Mode> {
    match tier {
        Some(t) if t >= TIER_1_1 && !off => Some(Mode::On),
        Some(t) if t >= TIER_1_1 => Some(Mode::Off { asked: true, traces: true }),
        Some(t) if t < TIER_1_0 && !off && !allowed => None,
        _ => Some(Mode::Off { asked: off, traces: false }),
    }
}

static MODE: OnceLock<Mode> = OnceLock::new();

/// Decides for the run, on the host device of ray tracing tier `tier`. False: the card has no ray tracing and the player
/// did not turn it off, so the run ends (`crate::host`).
pub(crate) fn settle(tier: Option<i32>) -> bool {
    let off = !leonida_core::switch::on_by_default(VARIABLE);
    let Some(mode) = decide(off, tier, leonida_core::switch::on("LEONIDA_ALLOW_NO_RT")) else { return false };
    if MODE.set(mode).is_ok()
        && let Mode::Off { asked, traces } = mode
    {
        let tier = tier.map_or_else(|| "not read".to_owned(), crate::host::tier_text);
        tracing::info!(%tier, "{}", line(asked, traces));
        crate::ambient::arm();
    }
    true
}

/// The line of the log where it is off.
fn line(asked: bool, traces: bool) -> &'static str {
    match (asked, traces) {
        (true, true) => {
            "ray tracing: off, by the player's choice (F1, Advanced, Ray tracing, or LEONIDA_RT): no structure is \
             built, the title's rays find nothing, and its indirect light is an estimate made from the picture"
        }
        (true, false) => {
            "ray tracing: off, by the player's choice (F1, Advanced, Ray tracing, or LEONIDA_RT), on a card that has not \
             what it needs (DirectX ray tracing 1.1): the title's rays find nothing, and its indirect light is an \
             estimate made from the picture"
        }
        (false, _) => {
            "ray tracing: off, the card has not what it needs (DirectX ray tracing 1.1): the title's rays find nothing, and \
             its indirect light is an estimate made from the picture"
        }
    }
}

/// On until a device was looked at (the layer's own tests make devices without that).
fn mode() -> Mode {
    MODE.get().copied().unwrap_or(Mode::On)
}

/// The title's rays find nothing.
pub(crate) fn off() -> bool {
    mode() != Mode::On
}

/// [`off`], for what is put in the title's code before it runs: the host device is made here if it was not, as DLSS and
/// FSR make it at that point of every start that has them.
pub fn rays_off() -> bool {
    crate::host::host().is_some() && off()
}

/// By the player's choice: nothing went wrong.
pub(crate) fn chosen_off() -> bool {
    matches!(mode(), Mode::Off { asked: true, .. })
}

/// The card takes no program that traces.
pub(crate) fn without_queries() -> bool {
    matches!(mode(), Mode::Off { traces: false, .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_that_traces_does_unless_the_player_says_otherwise() {
        for tier in [TIER_1_1, TIER_1_1 + 1, 20] {
            for allowed in [false, true] {
                assert_eq!(decide(false, Some(tier), allowed), Some(Mode::On), "{tier}");
                assert_eq!(decide(true, Some(tier), allowed), Some(Mode::Off { asked: true, traces: true }), "{tier}");
            }
        }
    }

    #[test]
    fn a_card_that_does_not_has_it_off_and_one_with_none_ends_the_run_unless_that_was_chosen() {
        for tier in [Some(TIER_1_0), None] {
            for (off, allowed) in [(false, false), (false, true), (true, false)] {
                assert_eq!(decide(off, tier, allowed), Some(Mode::Off { asked: off, traces: false }), "{tier:?}");
            }
        }
        assert_eq!(decide(false, Some(0), false), None);
        assert_eq!(decide(false, Some(0), true), Some(Mode::Off { asked: false, traces: false }));
        assert_eq!(decide(true, Some(0), false), Some(Mode::Off { asked: true, traces: false }));
    }

    /// Nothing decided, as in every test of the layer's: on, and nothing of the other mode is there.
    #[test]
    fn it_is_on_before_a_device_was_looked_at() {
        if MODE.get().is_none() {
            assert!(!off() && !chosen_off() && !without_queries());
        }
    }

    /// Nothing that translates, names, keeps or makes a program or a pipeline knows of the mode: they are the same on and
    /// off, and a player who changes it prepares nothing again.
    #[test]
    fn no_program_and_no_pipeline_goes_by_it() {
        for (file, text) in [
            ("shader_cache.rs", include_str!("shader_cache.rs")),
            ("shader_replace.rs", include_str!("shader_replace.rs")),
            ("pipeline.rs", include_str!("pipeline.rs")),
            ("pipeline/admission.rs", include_str!("pipeline/admission.rs")),
            ("pipeline/blobs.rs", include_str!("pipeline/blobs.rs")),
            ("pipeline/code.rs", include_str!("pipeline/code.rs")),
            ("pipeline/host.rs", include_str!("pipeline/host.rs")),
            ("pipeline/known.rs", include_str!("pipeline/known.rs")),
            ("pipeline/library.rs", include_str!("pipeline/library.rs")),
            ("pipeline/make.rs", include_str!("pipeline/make.rs")),
            ("pipeline/precompile.rs", include_str!("pipeline/precompile.rs")),
            ("pipeline/tags.rs", include_str!("pipeline/tags.rs")),
        ] {
            for word in ["rtmode", "\"LEONIDA_RT\"", "crate::ambient"] {
                assert!(!text.contains(word), "{file}: {word}");
            }
        }
    }

    #[test]
    fn the_log_says_that_it_is_off_and_why() {
        for (asked, traces) in [(true, true), (true, false), (false, false)] {
            let said = line(asked, traces);
            assert!(said.starts_with("ray tracing: off, "), "{said}");
            assert_eq!(said.contains("by the player's choice"), asked, "{said}");
            assert_eq!(said.contains("the card has not what it needs") || said.contains("a card that has not"), !traces, "{said}");
        }
    }
}
