//! Full barriers around the two ray traced gathers of far light (`LEONIDA_RT_GATHER_BARRIER`), on AMD cards.
//!
//! The title dispatches them by indirect arguments, and its own barriers order the passes that write those arguments,
//! the ray lists and the structures. On AMD cards of RDNA 2 to 4 the card still stopped (`0x887A0006`) in these
//! dispatches on the way into the world; four other ports, one with an RX 7900 XT of its own, set the two apart from
//! everything else on the card since. A barrier orders work and changes no result: the picture is the same.
//!
//! Only where the program traces a structure of the host's, and by default only on an AMD card of RDNA 2 or later
//! under Windows: on every other card a dispatch records what it did.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;

use crate::host::HostList;
use crate::pipeline::host::HostPipeline;

/// The screen probes' gather and the irradiance cache's, with the far field.
const GATHERS: [&str; 2] = ["3592426e3e9142d8", "b58eb3ca6ee46427"];

/// `LEONIDA_RT_GATHER_BARRIER` (`asked`), else whether the card is an AMD one that traces rays, on Windows (`radeon`).
fn on_for(asked: Option<&str>, radeon: Option<crate::radeon::Card>) -> bool {
    leonida_shader::emit::amd::switch_word(asked).unwrap_or(radeon.is_some_and(|card| card.traces()))
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = on_for(std::env::var("LEONIDA_RT_GATHER_BARRIER").ok().as_deref(), crate::radeon::on_windows());
        if on {
            tracing::info!("host ray tracing: full barriers around the two far-field gathers (LEONIDA_RT_GATHER_BARRIER)");
        }
        on
    })
}

/// Whether a dispatch of the program `hash`, which traces a structure of the host's or not (`traces`), stands between
/// two full barriers. `on` is asked for a gather alone.
fn apart(hash: &str, traces: bool, on: impl FnOnce() -> bool) -> bool {
    traces && GATHERS.contains(&hash) && on()
}

/// Before an indirect dispatch with `p` bound on `list`: the barrier before it, where it has one. True: the caller
/// calls [`after`] behind the dispatch.
pub(crate) fn before(list: &HostList, p: &HostPipeline) -> bool {
    let Some(stage) = p.stages.first() else { return false };
    let traces = stage.plan.structures || stage.heap_structures;
    let apart = apart(&stage.shader.hash, traces, on);
    if apart {
        crate::barriers::full(list, "before a ray traced gather");
    }
    apart
}

/// Behind the dispatch [`before`] put a barrier before.
pub(crate) fn after(list: &HostList) {
    crate::barriers::full(list, "behind a ray traced gather");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_a_radeon_that_traces_rays_and_on_no_other_card() {
        let ids = crate::radeon::of_ids;
        for id in [0x73BF, 0x73FF, 0x744C, 0x7480, 0x7550, 0x7590, 0x1586] {
            assert!(on_for(None, ids(0x1002, id)), "{id:#06x}");
        }
        assert!(!on_for(None, ids(0x1002, 0x731F)), "RDNA 1 traces no rays");
        for (vendor, id) in [(0x10DE, 0x2684), (0x8086, 0xE20B), (0x1414, 0x8C)] {
            assert!(!on_for(None, ids(vendor, id)), "{vendor:#06x}:{id:#06x}");
        }
        assert!(!on_for(None, None), "under Wine or Proton");
    }

    #[test]
    fn the_switch_goes_before_the_card() {
        let radeon = crate::radeon::of_ids(0x1002, 0x744C);
        assert!(!on_for(Some("0"), radeon) && !on_for(Some(" off "), radeon));
        assert!(on_for(Some("1"), None) && on_for(Some("on"), None));
        assert!(on_for(Some("?"), radeon) && !on_for(Some("?"), None));
    }

    #[test]
    fn only_the_two_gathers_and_only_where_they_trace() {
        for hash in GATHERS {
            assert!(apart(hash, true, || true));
            assert!(!apart(hash, true, || false));
            assert!(!apart(hash, false, || panic!("asked for a program that traces nothing")));
        }
        assert!(!apart("aeb93e0888250bd3", true, || panic!("asked for another program")));
    }

    /// The indirect dispatch asks for them between its bind and its execution, and behind it.
    #[test]
    fn they_stand_around_the_execution() {
        let text = include_str!("../draw.rs").replace("\r\n", "\n");
        let mut from = 0;
        for step in [
            "DISPATCH => self.bind(list, p, true),",
            "let apart = kind == DISPATCH && crate::rt::gathers::before(list, p);",
            "list.list.ExecuteIndirect(",
            "crate::rt::gathers::after(list);",
        ] {
            from += text[from..].find(step).unwrap_or_else(|| panic!("`{step}` is missing, or out of order")) + step.len();
        }
    }
}
