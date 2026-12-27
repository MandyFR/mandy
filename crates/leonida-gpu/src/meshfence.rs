//! Mesh draws that run alone, so that the report of a lost card names the one it stopped in (`LEONIDA_MESH_FENCE`).
//!
//! Work between two barriers overlaps on the card: a hang in a run of 79 mesh draws can sit in any of them, and the reports
//! (`crate::host` `in_flight` with `LEONIDA_D3D12_DRED=1`, `crate::standing` with the card's marks) can only name the run, or
//! the last program the card's front end came to. With a barrier ahead of each draw and one behind it the run is that draw.
//!
//! `LEONIDA_MESH_FENCE=1` does it to every mesh draw and every indirect call of them, `=<hash>[,...]` to those of the programs named (any stage's hash):
//! the ones a first report gave. For a try after a loss: the card waits at each of them, and nobody plays with it. Off, a
//! mesh draw asks one word.
// Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_TYPE_UAV};

const SWITCH: &str = "LEONIDA_MESH_FENCE";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Fence {
    Off,
    Every,
    Of(Vec<String>),
}

impl Fence {
    /// Of the variable's value, and those of its entries that are no program's hash.
    fn read(value: Option<&str>) -> (Self, Vec<String>) {
        match value.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "false" | "no" => (Fence::Off, Vec::new()),
            "1" | "on" | "true" | "yes" => (Fence::Every, Vec::new()),
            named => {
                let (programs, unread) = crate::pipeline::parse_hashes(Some(named));
                (if programs.is_empty() { Fence::Off } else { Fence::Of(programs) }, unread)
            }
        }
    }

    /// `programs` is asked only where programs are named.
    fn takes<'a, I: Iterator<Item = &'a str>>(&self, programs: impl FnOnce() -> I) -> bool {
        match self {
            Fence::Off => false,
            Fence::Every => true,
            Fence::Of(named) => programs().any(|program| named.iter().any(|n| n.eq_ignore_ascii_case(program))),
        }
    }
}

fn asked() -> &'static Fence {
    static ASKED: OnceLock<Fence> = OnceLock::new();
    ASKED.get_or_init(|| {
        let (fence, unread) = Fence::read(std::env::var(SWITCH).ok().as_deref());
        if !unread.is_empty() {
            tracing::warn!(?unread, "{SWITCH}: neither 0, 1 nor a program's hash of 16 digits, left out");
        }
        if fence != Fence::Off {
            tracing::warn!(?fence, "{SWITCH}: these mesh draws run between two barriers, each alone (slow; for a lost card's report)");
        }
        fence
    })
}

/// Mesh draws run alone since the last line.
static ALONE: AtomicU64 = AtomicU64::new(0);

/// Whether a mesh draw, or an indirect call of them, with a pipeline of `programs` runs alone: its caller records [`barrier`] ahead of all that it
/// records for the draw, and behind the draw.
#[inline]
pub(crate) fn alone<'a, I: Iterator<Item = &'a str>>(programs: impl FnOnce() -> I) -> bool {
    let alone = asked().takes(programs);
    if alone {
        ALONE.fetch_add(1, Relaxed);
    }
    alone
}

/// A UAV barrier naming no resource: shader work recorded before it ends before what follows.
pub(crate) fn barrier(list: &crate::host::HostList) {
    // SAFETY: an open list; the barrier names no resource.
    unsafe {
        list.list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
    }
}

/// The count a frame, beside the frame rate; nothing while it is off.
pub(crate) fn log(frames: f64) {
    let alone = ALONE.swap(0, Relaxed);
    if alone > 0 {
        tracing::info!("mesh draws between two barriers a frame ({SWITCH}): {:.1}", alone as f64 / frames.max(1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "00000000000f3a11";
    const OTHER: &str = "00000000000f3a12";

    #[test]
    fn the_switch_takes_words_and_programs() {
        let of = |names: &[&str]| Fence::Of(names.iter().map(|&n| n.to_owned()).collect());
        for (value, fence) in [
            (None, Fence::Off),
            (Some(""), Fence::Off),
            (Some("0"), Fence::Off),
            (Some(" off "), Fence::Off),
            (Some("1"), Fence::Every),
            (Some("ON"), Fence::Every),
            (Some("00000000000F3A11"), of(&[ONE])),
            (Some("0x00000000000f3a11, 00000000000f3a12"), of(&[ONE, OTHER])),
        ] {
            assert_eq!(Fence::read(value), (fence, Vec::new()), "{value:?}");
        }
        // What is no hash is said, and never makes it every draw.
        assert_eq!(Fence::read(Some("glass")), (Fence::Off, vec!["glass".to_owned()]));
        assert_eq!(Fence::read(Some("1,00000000000f3a11")), (of(&[ONE]), vec!["1".to_owned()]));
    }

    #[test]
    fn a_program_of_any_stage_names_the_draw() {
        let named = Fence::Of(vec![ONE.to_owned()]);
        assert!(named.takes(|| [OTHER, ONE].into_iter()) && named.takes(|| [ONE, OTHER].into_iter()));
        assert!(!named.takes(|| [OTHER].into_iter()));
        assert!(Fence::Every.takes(|| [OTHER].into_iter()));
        assert!(!Fence::Off.takes(|| -> std::iter::Empty<&str> { panic!("nothing is asked while it is off") }));
    }

    /// One barrier ahead of the number the card writes for the program and of the draw's marker, one behind the draw: around a
    /// direct draw and around an indirect call.
    #[test]
    fn the_barriers_go_around_the_draw() {
        let text = include_str!("draw.rs").replace("\r\n", "\n");
        for (from, to, draw) in [
            ("pub(crate) fn dispatch_mesh(", "\n    fn roots_ref(", "DispatchMesh(x, 1, 1)"),
            ("pub(crate) fn execute_indirect(", "\n/// The thread groups that hold `threads`", "ExecuteIndirect(\n"),
        ] {
            let (_, rest) = text.split_once(from).expect("the function");
            let body = rest.split_once(to).expect("its end").0;
            let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("`{what}`"));
            const BARRIER: &str = "crate::meshfence::barrier(list)";
            assert_eq!(body.matches(BARRIER).count(), 2, "{from}");
            assert!(at(BARRIER) < at("self.prepare_for("), "{from}");
            assert!(at(draw) < body.rfind(BARRIER).unwrap(), "{from}");
        }
    }
}
