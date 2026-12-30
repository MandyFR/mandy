//! Mesh draws that run alone, so that the report of a lost card names the one it stopped in (`LEONIDA_MESH_FENCE`).
//!
//! Work between two barriers overlaps on the card: a hang in a run of 79 mesh draws can sit in any of them, and the reports
//! (`crate::host` `in_flight` with `LEONIDA_D3D12_DRED=1`, `crate::standing` with the card's marks) can only name the run, or
//! the last program the card's front end came to. With a barrier ahead of each draw and one behind it the run is that draw.
//!
//! `LEONIDA_MESH_FENCE=1` does it to every mesh draw and every indirect call of them, `=<hash>[,...]` to those of the programs named (any stage's hash):
//! the ones a first report gave. For a try after a loss: the card waits at each of them, and nobody plays with it. Off, a
//! mesh draw asks one word.
//!
//! By itself it is on in a small way on RX 7000 cards under Windows: draws of the two mesh programs of [`KNOWN`] wait for the ones before them, the first
//! [`EACH`] of a list, then one in as many. Such cards were reported lost in both. The picture is the same. `LEONIDA_MESH_FENCE=0`: no waits.
// Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_TYPE_UAV};

const SWITCH: &str = "LEONIDA_MESH_FENCE";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Fence {
    Off,
    Every,
    Of(Vec<String>),
    /// Nothing said, on an RX 7000 under Windows: draws of [`KNOWN`] wait for the ones before them.
    Known,
}

/// The mesh programs whose overlapping draws RX 7000 cards were reported lost in under Windows: the plants a car throws up in a field, and the shadows
/// lamps give to power cables.
const KNOWN: [&str; 2] = ["b09233175cb86373", "32c5e0e62380b489"];

/// So many draws of [`KNOWN`] on a list wait, each of them; after them one in so many does. (A wait at every draw of the cables is reported to cost 7 % of
/// the frames on an RX 7900 XT, one at every eighth less than 1 %; not measured here.)
const EACH: u32 = 8;

/// Whether draw `n` of [`KNOWN`] on its list, from 0, waits for the ones before it.
fn due(n: u32) -> bool {
    n < EACH || n.is_multiple_of(EACH)
}

/// The barriers of a mesh draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Free,
    /// One ahead of it: it waits for the draws before it.
    Waits,
    /// One ahead of it and one behind it.
    Alone,
}

impl Fence {
    /// Of the variable's value on an RX 7000 under Windows (`rdna3`) or not, and those of its entries that are no program's hash.
    fn read(value: Option<&str>, rdna3: bool) -> (Self, Vec<String>) {
        let unsaid = if rdna3 { Fence::Known } else { Fence::Off };
        match value.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "" => (unsaid, Vec::new()),
            "0" | "off" | "false" | "no" => (Fence::Off, Vec::new()),
            "1" | "on" | "true" | "yes" => (Fence::Every, Vec::new()),
            named => {
                let (programs, unread) = crate::pipeline::parse_hashes(Some(named));
                (if programs.is_empty() { unsaid } else { Fence::Of(programs) }, unread)
            }
        }
    }

    /// `programs` is asked only where programs are named; `drawn` counts the draws of [`KNOWN`] on the list.
    fn turn<'a, I: Iterator<Item = &'a str>>(&self, drawn: &AtomicU32, programs: impl FnOnce() -> I) -> Turn {
        let alone = match self {
            Fence::Off => false,
            Fence::Every => true,
            Fence::Of(named) => programs().any(|program| named.iter().any(|n| n.eq_ignore_ascii_case(program))),
            Fence::Known => {
                let known = programs().any(|program| KNOWN.contains(&program));
                return if known && due(drawn.fetch_add(1, Relaxed)) { Turn::Waits } else { Turn::Free };
            }
        };
        if alone { Turn::Alone } else { Turn::Free }
    }
}

fn asked() -> &'static Fence {
    static ASKED: OnceLock<Fence> = OnceLock::new();
    ASKED.get_or_init(|| {
        let rdna3 = leonida_shader::emit::amd::host_rdna3() && !crate::host::on_wine();
        let (fence, unread) = Fence::read(std::env::var(SWITCH).ok().as_deref(), rdna3);
        if !unread.is_empty() {
            tracing::warn!(?unread, "{SWITCH}: neither 0, 1 nor a program's hash of 16 digits, left out");
        }
        if fence == Fence::Known {
            tracing::info!(programs = ?KNOWN, "mesh draws of these programs wait for the ones before them on this card ({SWITCH}=0: not)");
        } else if fence != Fence::Off {
            tracing::warn!(?fence, "{SWITCH}: these mesh draws run between two barriers, each alone (slow; for a lost card's report)");
        }
        fence
    })
}

/// Mesh draws run alone since the last line, and those that waited.
static ALONE: AtomicU64 = AtomicU64::new(0);
static WAITED: AtomicU64 = AtomicU64::new(0);

/// How a mesh draw on `list`, or an indirect call of them, with a pipeline of `programs` runs: its caller records [`barrier`] ahead of all that it
/// records for the draw where it is not [`Turn::Free`], and behind the draw where it is [`Turn::Alone`].
#[inline]
pub(crate) fn turn<'a, I: Iterator<Item = &'a str>>(list: &crate::host::HostList, programs: impl FnOnce() -> I) -> Turn {
    let turn = asked().turn(&list.known_meshes, programs);
    match turn {
        Turn::Free => {}
        Turn::Waits => _ = WAITED.fetch_add(1, Relaxed),
        Turn::Alone => _ = ALONE.fetch_add(1, Relaxed),
    }
    turn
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
    let waited = WAITED.swap(0, Relaxed);
    if waited > 0 {
        tracing::info!("mesh draws that waited for the ones before them a frame ({SWITCH}=0: none): {:.1}", waited as f64 / frames.max(1.0));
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
            assert_eq!(Fence::read(value, false), (fence, Vec::new()), "{value:?}");
        }
        // What is no hash is said, and never makes it every draw.
        assert_eq!(Fence::read(Some("glass"), false), (Fence::Off, vec!["glass".to_owned()]));
        assert_eq!(Fence::read(Some("1,00000000000f3a11"), false), (of(&[ONE]), vec!["1".to_owned()]));
    }

    #[test]
    fn a_program_of_any_stage_names_the_draw() {
        let (named, none) = (Fence::Of(vec![ONE.to_owned()]), AtomicU32::new(0));
        assert!([[OTHER, ONE], [ONE, OTHER]].iter().all(|of| named.turn(&none, || of.iter().copied()) == Turn::Alone));
        assert_eq!(named.turn(&none, || [OTHER, KNOWN[0]].into_iter()), Turn::Free);
        assert_eq!(Fence::Every.turn(&none, || [OTHER].into_iter()), Turn::Alone);
        assert_eq!(Fence::Off.turn(&none, || -> std::iter::Empty<&str> { panic!("nothing is asked while it is off") }), Turn::Free);
    }

    #[test]
    fn an_rx_7000_has_the_known_programs_unless_somebody_says_otherwise() {
        for (value, fence) in [(None, Fence::Known), (Some(" "), Fence::Known), (Some("glass"), Fence::Known), (Some("0"), Fence::Off), (Some("1"), Fence::Every)] {
            assert_eq!(Fence::read(value, true).0, fence, "{value:?}");
        }
    }

    #[test]
    fn the_first_known_draws_of_a_list_wait_and_then_one_in_eight() {
        let drawn = AtomicU32::new(0);
        let waits = |mesh: &'static str| Fence::Known.turn(&drawn, || [mesh, OTHER].into_iter()) == Turn::Waits;
        for n in 0..32 {
            // (Others in between neither wait nor count.)
            assert!(!waits(ONE));
            assert_eq!(waits(KNOWN[n % 2]), n < 8 || n % 8 == 0, "draw {n}");
        }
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
