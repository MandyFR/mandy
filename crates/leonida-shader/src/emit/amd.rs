//! What the translation knows of an AMD host: whether the host GPU is a Radeon
//! (`VendorId == 0x1002`) and whether it is an RX 6000 card (RDNA 2), and the
//! forms of translation made for such hosts ([`AmdForm`]).
//!
//! The host device sets both (`leonida_gpu::host`) before its first program is
//! translated; offline translation takes them from `LEONIDA_HOST_AMD` and
//! `LEONIDA_HOST_RDNA2` (`leonida translate`). Every form here is on by default on
//! an AMD host and off on every other, so that an NVIDIA or Intel host translates
//! each program to the same bytes as without this module. Its switch turns a form
//! off on an AMD host (`0`) or on elsewhere (`1`), to compare the two.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static HOST_AMD: AtomicBool = AtomicBool::new(false);
static HOST_RDNA2: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the host's vendor as [`host_amd`] answers it, whatever
    /// [`set_host_amd`] said.
    pub(crate) static TEST_HOST_AMD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Tells the translation whether the host GPU is AMD's.
pub fn set_host_amd(amd: bool) {
    HOST_AMD.store(amd, Ordering::Relaxed);
}

/// Whether the host GPU is AMD's ([`set_host_amd`]).
pub fn host_amd() -> bool {
    #[cfg(test)]
    if let Some(amd) = TEST_HOST_AMD.get() {
        return amd;
    }
    HOST_AMD.load(Ordering::Relaxed)
}

/// Tells the translation whether the host GPU is an RX 6000 card ([`rdna2_device`]).
pub fn set_host_rdna2(rdna2: bool) {
    HOST_RDNA2.store(rdna2, Ordering::Relaxed);
}

/// Whether the host GPU is an RX 6000 card ([`set_host_rdna2`]).
pub fn host_rdna2() -> bool {
    HOST_RDNA2.load(Ordering::Relaxed)
}

/// Whether the PCI device id of an AMD adapter is a discrete RDNA 2 chip: Navi 21
/// (`0x73A0`-`0x73BF`), Navi 22 (`0x73C0`-`0x73DF`), Navi 23 (`0x73E0`-`0x73FF`) and
/// Navi 24 (`0x7420`-`0x743F`), the ranges the public PCI id lists give those chips.
/// RDNA 1 (Navi 10-14) is below them, RDNA 3 starts with Navi 31 at `0x7440`; the
/// RDNA 2 graphics of the APUs have ids of their own and are not counted.
pub fn rdna2_device(device: u32) -> bool {
    matches!(device, 0x73A0..=0x73FF | 0x7420..=0x743F)
}

/// A switch's word: `Some(true)` for `1`/`on`/`true`/`yes`, `Some(false)` for
/// `0`/`off`/`false`/`no` (case and spaces aside), `None` for anything else, unset
/// included.
pub fn switch_word(value: Option<&str>) -> Option<bool> {
    let word = value?.trim().to_ascii_lowercase();
    match word.as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// A form of translation for AMD hosts, under a switch of its own (`LEONIDA_...`):
/// on where [`host_amd`] holds, off elsewhere, unless the switch says otherwise
/// ([`switch_word`]). The switch is read once; the host at each call, so a form asked
/// before the host device is made follows the host once it is.
pub struct AmdForm {
    name: &'static str,
    /// Off by default on an RX 6000 card ([`host_rdna2`]) too, where it was not run.
    not_rdna2: bool,
    asked: OnceLock<Option<bool>>,
}

impl AmdForm {
    pub const fn new(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, asked: OnceLock::new() }
    }

    /// A form on by default on AMD cards but RX 6000 ones.
    pub const fn beside_rdna2(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: true, asked: OnceLock::new() }
    }

    /// The switch's name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// What the switch says (`None`: unset or not a switch word).
    pub fn asked(&self) -> Option<bool> {
        *self.asked.get_or_init(|| switch_word(std::env::var(self.name).ok().as_deref()))
    }

    /// Whether the form is on for this host.
    pub fn on(&self) -> bool {
        form_on(self.asked(), default_on(host_amd(), host_rdna2(), self.not_rdna2))
    }
}

/// A form's default on a host that is AMD's (`amd`), an RX 6000 card or not (`rdna2`), for
/// a form off on those (`not_rdna2`) or not.
fn default_on(amd: bool, rdna2: bool, not_rdna2: bool) -> bool {
    amd && !(not_rdna2 && rdna2)
}

/// An [`AmdForm`] asked `asked` on a host that is AMD's (`amd`) or not.
pub fn form_on(asked: Option<bool>, amd: bool) -> bool {
    asked.unwrap_or(amd)
}

/// `LEONIDA_COHERENT_VIEWS`: in a compute program whose threads hand data to each other
/// through views over group barriers (a group barrier, a view read and a view write or
/// atomic), every UAV taken from the heap is globally coherent. The console runs a thread
/// group on one compute unit, whose vector cache all its waves share; an RDNA host may run
/// it on a work-group processor of two compute units with a vector cache each, where a
/// write one wave made may not be seen by a wave on the other unit after the barrier.
/// Globally coherent views write through to the shared cache.
pub static COHERENT_VIEWS: AmdForm = AmdForm::new("LEONIDA_COHERENT_VIEWS");

/// `LEONIDA_HEAP_FIRST_LANE`: in a pixel program, a view index that is the same in every
/// lane (a handle not marked non-uniform) but not a constant is read from the wave's first
/// lane before it is clamped and the handle made. The index is one value for the console
/// wave (scalar registers), so every lane reads the same; said so, AMD's compiler keeps it
/// in a scalar register. Without it, AMD's Windows compiler (RDNA 2 to 4) was seen to make
/// an address outside the view heap of such an index and lose the device (`0x887A0006`),
/// other ports found.
pub static HEAP_FIRST_LANE: AmdForm = AmdForm::new("LEONIDA_HEAP_FIRST_LANE");

/// `LEONIDA_BVH_FENCES`: in the console's ray tracing structure builder (the compute
/// programs that read their root parameters from a spilled user-data table,
/// `crate::spill::is_spilled`), a device memory fence before each buffer or global atomic,
/// so that the node and leaf writes before it are seen by every thread group that sees the
/// atomic. The console orders them so; an AMD host was seen to let another group read a
/// node before its writes landed (other ports' builder fences).
pub static BVH_FENCES: AmdForm = AmdForm::new("LEONIDA_BVH_FENCES");

/// `LEONIDA_WAVE32_RETRY`: a compute program that does not translate for the host's
/// 64-lane waves is translated once more with the forms of a 32-lane host (those NVIDIA
/// runs), declaring `WaveSize(32)` where its lanes matter. An RDNA card runs waves of 32
/// as well as 64. A program that translates the first time is kept as it is; one that
/// translates neither way is refused as before. Compute programs only: the wave size of
/// another stage is the driver's choice.
pub static WAVE32_RETRY: AmdForm = AmdForm::new("LEONIDA_WAVE32_RETRY");

/// `LEONIDA_NO_LIVE_QUADS`: a pixel program's killed lanes do not go on with their quad
/// (the form that keeps a quad's partners by asking the quad, `isHelperLane` and quad
/// reads at the kill, `crate::structure::live_quad_sources`): they leave at the kill, or
/// every lane goes on past it where [`KILLS_GO_ON`] says. With the first form AMD's
/// Windows driver removed the device seconds into the world, other ports found.
pub static NO_LIVE_QUADS: AmdForm = AmdForm::new("LEONIDA_NO_LIVE_QUADS");

/// `LEONIDA_KILLS_GO_ON`: of the pixel programs [`NO_LIVE_QUADS`] takes that kill lanes
/// in a quad, every lane goes on past the kill, the killed ones until the export, which
/// discards them (`lower::with_kills_going_on`): no lane asks its quad, and none leaves
/// at the kill. The lanes that go on keep their quad partners, so what they sample past
/// the kill keeps its derivatives (leaving at the kill, the lanes beside a killed one lose
/// theirs: thin stepped outlines above tree tops). A program that does not translate so
/// leaves at the kill. On by default on AMD cards but RX 6000 ones, where it was not run.
pub static KILLS_GO_ON: AmdForm = AmdForm::beside_rdna2("LEONIDA_KILLS_GO_ON");

/// Every form of this module ([`forms`]).
static FORMS: [&AmdForm; 6] =
    [&COHERENT_VIEWS, &HEAP_FIRST_LANE, &BVH_FENCES, &WAVE32_RETRY, &NO_LIVE_QUADS, &KILLS_GO_ON];

/// The forms of this module, for the translation cache's key and the log.
pub fn forms() -> &'static [&'static AmdForm] {
    &FORMS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rx_6000_cards_by_device_id() {
        // RX 6950 XT, 6900 XT, 6800 (Navi 21); 6700 XT (Navi 22); 6600 XT, 6600
        // (Navi 23); 6500 XT, 6400 (Navi 24); the ends of the ranges.
        for id in [0x73A5, 0x73AF, 0x73BF, 0x73DF, 0x73FF, 0x73EF, 0x743F, 0x7422, 0x73A0, 0x7420] {
            assert!(rdna2_device(id), "{id:#06x}");
        }
        // RX 5700 XT (RDNA 1), 7900 XTX, 7800 XT, 7600 (RDNA 3), 9070 XT (RDNA 4), an
        // APU's graphics, and the ids just outside the ranges.
        for id in [0x731F, 0x744C, 0x747E, 0x7480, 0x7550, 0x164E, 0x739F, 0x7400, 0x741F, 0x7440] {
            assert!(!rdna2_device(id), "{id:#06x}");
        }
    }

    #[test]
    fn switch_words() {
        for on in ["1", " on ", "TRUE", "yes"] {
            assert_eq!(switch_word(Some(on)), Some(true), "{on:?}");
        }
        for off in ["0", "off", " False", "NO"] {
            assert_eq!(switch_word(Some(off)), Some(false), "{off:?}");
        }
        for other in [None, Some(""), Some("2"), Some("auto")] {
            assert_eq!(switch_word(other), None, "{other:?}");
        }
    }

    /// Unset, a form follows the host; set, it wins on either host.
    #[test]
    fn a_form_is_the_amd_hosts_default_and_its_switch_wins() {
        assert!(form_on(None, true));
        assert!(!form_on(None, false));
        for amd in [false, true] {
            assert!(form_on(Some(true), amd));
            assert!(!form_on(Some(false), amd));
        }
    }

    /// A form beside RX 6000 cards is off there by default, on other AMD cards, and its
    /// switch still wins.
    #[test]
    fn a_form_beside_rx_6000_cards() {
        assert!(default_on(true, false, true));
        assert!(!default_on(true, true, true));
        assert!(default_on(true, true, false));
        assert!(!default_on(false, false, true) && !default_on(false, false, false));
        assert!(form_on(Some(true), default_on(true, true, true)));
        assert!(!form_on(Some(false), default_on(true, false, true)));
    }

    #[test]
    fn the_test_override_answers_for_the_host() {
        let was = host_amd();
        TEST_HOST_AMD.set(Some(!was));
        assert_eq!(host_amd(), !was);
        TEST_HOST_AMD.set(None);
        assert_eq!(host_amd(), was);
    }
}
