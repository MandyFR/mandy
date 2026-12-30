//! What the translation knows of an AMD host: whether the host GPU is a Radeon
//! (`VendorId == 0x1002`) and which generation some of its cards are, and the
//! forms of translation made for such hosts ([`AmdForm`]).
//!
//! The host device sets both (`leonida_gpu::host`) before its first program is
//! translated; offline translation takes them from `LEONIDA_HOST_AMD` and
//! `LEONIDA_HOST_RDNA2` (`leonida translate`). Every form here is on by default on
//! an AMD host and off on every other, so that an NVIDIA host translates each
//! program to the same bytes as without this module. Its switch turns a form
//! off on an AMD host (`0`) or on elsewhere (`1`), to compare the two.
//!
//! An Intel card under Windows ([`host_intel`]) has a few forms too, under the same
//! rule: those made for its compiler ([`AmdForm::on_intel`]), and one of the AMD
//! ones ([`NO_LIVE_QUADS`]). On an NVIDIA host none is on, on an AMD one the first
//! are not.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static HOST_AMD: AtomicBool = AtomicBool::new(false);
static HOST_RDNA2: AtomicBool = AtomicBool::new(false);
static HOST_RDNA3: AtomicBool = AtomicBool::new(false);
static HOST_RX_9000: AtomicBool = AtomicBool::new(false);
static HOST_INTEL: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the host's vendor as [`host_amd`] answers it, whatever
    /// [`set_host_amd`] said.
    pub(crate) static TEST_HOST_AMD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// The same for [`host_intel`].
    pub(crate) static TEST_HOST_INTEL: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// The same for [`host_rx_9000`].
    pub(crate) static TEST_HOST_RX_9000: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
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

/// Tells the translation whether the host GPU is an RDNA 3 card ([`rdna3_device`]).
pub fn set_host_rdna3(rdna3: bool) {
    HOST_RDNA3.store(rdna3, Ordering::Relaxed);
}

/// Whether the host GPU is an RDNA 3 card ([`set_host_rdna3`]).
pub fn host_rdna3() -> bool {
    HOST_RDNA3.load(Ordering::Relaxed)
}

/// Whether the PCI device id of an AMD adapter is an RDNA 3 chip [`HELPER_AT_ENTRY`] is for:
/// Navi 31 (`0x744C`: RX 7900), Navi 32 (`0x747E`: RX 7700 XT, 7800 XT) and Navi 33
/// (`0x73F0`, `0x7480`, `0x7483`, `0x7499`, `0x749F`: RX 7600 and mobile ones). No other id is
/// taken for one.
// Adapted: see docs/credits.md.
pub fn rdna3_device(device: u32) -> bool {
    matches!(device, 0x744C | 0x747E | 0x73F0 | 0x7480 | 0x7483 | 0x7499 | 0x749F)
}

/// Tells the translation whether the host GPU is a Radeon RX 9000 ([`rx_9000_device`]).
pub fn set_host_rx_9000(rx_9000: bool) {
    HOST_RX_9000.store(rx_9000, Ordering::Relaxed);
}

/// Whether the host GPU is a Radeon RX 9000 ([`set_host_rx_9000`]).
pub fn host_rx_9000() -> bool {
    #[cfg(test)]
    if let Some(rx_9000) = TEST_HOST_RX_9000.get() {
        return rx_9000;
    }
    HOST_RX_9000.load(Ordering::Relaxed)
}

/// Tells the translation whether the host GPU is an Intel card whose Direct3D 12 driver is
/// Intel's own: not under Wine or Proton, whose programs another compiler takes.
pub fn set_host_intel(intel: bool) {
    HOST_INTEL.store(intel, Ordering::Relaxed);
}

/// Whether the host GPU is an Intel card under Windows ([`set_host_intel`]).
pub fn host_intel() -> bool {
    #[cfg(test)]
    if let Some(intel) = TEST_HOST_INTEL.get() {
        return intel;
    }
    HOST_INTEL.load(Ordering::Relaxed)
}

/// Whether the PCI device id of an AMD adapter is an RDNA 4 chip fast maths
/// ([`super::passes::fast_math_card`]) were played on: Navi 48 (`0x7550`: RX 9070, 9070 XT) and
/// Navi 44 (`0x7590`: RX 9060 XT). No other id is taken for one.
// Adapted: see docs/credits.md.
pub fn rx_9000_device(device: u32) -> bool {
    matches!(device, 0x7550 | 0x7590)
}

/// Whether the PCI device id of an AMD adapter is a discrete RDNA 2 chip: Navi 21
/// (`0x73A0`-`0x73BF`), Navi 22 (`0x73C0`-`0x73DF`), Navi 23 (`0x73E0`-`0x73FF`) and
/// Navi 24 (`0x7420`-`0x743F`), the ranges the public PCI id lists give those chips.
/// RDNA 1 (Navi 10-14) is below them, RDNA 3 starts with Navi 31 at `0x7440`, but for
/// `0x73F0` (RX 7600M XT, a Navi 33 among Navi 23's ids); the RDNA 2 graphics of the APUs
/// have ids of their own and are not counted.
pub fn rdna2_device(device: u32) -> bool {
    matches!(device, 0x73A0..=0x73EF | 0x73F1..=0x73FF | 0x7420..=0x743F)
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
    /// Off by default under Wine or Proton ([`super::hpairs::wine`]) too: a form around a fault
    /// of AMD's own compiler, which does not run there.
    not_wine: bool,
    /// On by default on the cards of one generation alone.
    only: Option<Generation>,
    /// On by default on an AMD host, and on an Intel one ([`host_intel`]).
    amd: bool,
    intel: bool,
    asked: OnceLock<Option<bool>>,
}

/// A generation of AMD cards a form can be for alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Generation {
    /// RX 6000 ([`host_rdna2`]).
    Rdna2,
    /// RX 7000 ([`host_rdna3`]).
    Rdna3,
}

impl AmdForm {
    pub const fn new(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: false, only: None, amd: true, intel: false, asked: OnceLock::new() }
    }

    /// A form on by default on AMD cards and on Intel ones under Windows.
    pub const fn and_intel(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: false, only: None, amd: true, intel: true, asked: OnceLock::new() }
    }

    /// A form on by default on Intel cards under Windows alone.
    pub const fn on_intel(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: false, only: None, amd: false, intel: true, asked: OnceLock::new() }
    }

    /// A form on by default on AMD cards but RX 6000 ones.
    pub const fn beside_rdna2(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: true, not_wine: false, only: None, amd: true, intel: false, asked: OnceLock::new() }
    }

    /// A form on by default on AMD cards under Windows.
    pub const fn on_windows(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: true, only: None, amd: true, intel: false, asked: OnceLock::new() }
    }

    /// A form on by default on RX 6000 cards alone.
    const fn on_rdna2(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: false, only: Some(Generation::Rdna2), amd: true, intel: false, asked: OnceLock::new() }
    }

    /// A form on by default on RX 7000 cards under Windows alone.
    const fn on_rdna3_windows(name: &'static str) -> Self {
        AmdForm { name, not_rdna2: false, not_wine: true, only: Some(Generation::Rdna3), amd: true, intel: false, asked: OnceLock::new() }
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
        // option-only: begin
        if std::ptr::eq(self, &RAY_SOUND) && intels_sound_rays() {
            return true;
        }
        // option-only: end
        let card = match self.only {
            None => true,
            Some(Generation::Rdna2) => host_rdna2(),
            Some(Generation::Rdna3) => host_rdna3(),
        };
        let amd = card && self.default_on(host_amd(), host_rdna2(), super::hpairs::wine());
        form_on(self.asked(), amd || self.intel && host_intel())
    }

    /// The form's default on a host that is AMD's (`amd`), an RX 6000 card or not (`rdna2`), under
    /// Wine or not.
    fn default_on(&self, amd: bool, rdna2: bool, wine: bool) -> bool {
        self.amd && default_on(amd, rdna2, self.not_rdna2) && !(self.not_wine && wine)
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

/// Whether a view index is read from the wave's first lane before its handle is made
/// ([`super::amd::HEAP_FIRST_LANE`], `on`): in a pixel program, an index alike in every lane
/// (not `nonuniform`) that is not a `constant`, outside lane pairs.
pub(super) fn first_lane_index(pixel: bool, nonuniform: bool, constant: bool, pairs: bool, on: bool) -> bool {
    on && pixel && !nonuniform && !constant && !pairs
}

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
/// Windows driver removed the device seconds into the world, other ports found. So on an Intel
/// card under Windows, where the lanes leave at the kill: Intel's compiler read a null pointer
/// making pixel pipelines of the first form on an Arc B580, which ends the process, and made
/// every pipeline of the title without it.
// (On Intel cards adapted: see docs/credits.md.)
pub static NO_LIVE_QUADS: AmdForm = AmdForm::and_intel("LEONIDA_NO_LIVE_QUADS");

/// `LEONIDA_KILLS_GO_ON`: of the pixel programs [`NO_LIVE_QUADS`] takes that kill lanes
/// in a quad, every lane goes on past the kill, the killed ones until the export, which
/// discards them (`lower::with_kills_going_on`): no lane asks its quad, and none leaves
/// at the kill. The lanes that go on keep their quad partners, so what they sample past
/// the kill keeps its derivatives (leaving at the kill, the lanes beside a killed one lose
/// theirs: thin stepped outlines above tree tops). A program that does not translate so
/// leaves at the kill. On by default on AMD cards but RX 6000 ones, where it was not run; on
/// an Intel card under Windows, in the programs that read their quad behind a kill
/// (`super::kills_go_on`).
pub static KILLS_GO_ON: AmdForm = AmdForm::beside_rdna2("LEONIDA_KILLS_GO_ON");

/// `LEONIDA_SPLIT_JOINS`: in a compute program, a descriptor joined where lanes that took a
/// branch of their own meet again is each lane's own, a non-uniform handle
/// (`lower.rs` `Lower::split_join`), from the start: the branch is not taken by the whole wave
/// instead. AMD's compiler crashed on that wider form, and RX 7000 and RX 9000 cards lost the
/// device on the way into the world, two other ports found. Each lane's own is what a console
/// program of 64 lanes gets on a host of 32-lane waves, every NVIDIA card's.
///
/// A lane that passed the branch by keeps the descriptor it had, where the console's SGPRs hold
/// the wave's one. In every program of the title this changes the two are the same descriptor:
/// each way loads it from one place, or all the lanes that meet went the same way.
// Adapted: see docs/credits.md.
pub static SPLIT_JOINS: AmdForm = AmdForm::on_windows("LEONIDA_SPLIT_JOINS");

/// `LEONIDA_HEAP_INDICES_APART`: the clean-up passes keep the index of a heap handle marked
/// non-uniform and an equal index of one that is not as two values
/// (`bitcode/opt.rs` `IndexKinds`). A buffer's size query has a handle of its own, non-uniform,
/// beside the uniform one of its loads (`lower.rs` `size_view_handle`), because `amdxc64.dll`
/// faults (a read of address 8, at `+0x861b9f` with Adrenalin 26.11) on a `getDimensions` that
/// shares the loads' handle; the passes then made the two handles' indices one value, with
/// which the same compiler faults again: 22 compute programs on an RX 9070 XT, another port
/// found, and none with the two kept apart.
// Adapted: see docs/credits.md.
pub static HEAP_INDICES_APART: AmdForm = AmdForm::new("LEONIDA_HEAP_INDICES_APART");

/// `LEONIDA_HELPER_HANDLES`: in a pixel program, the handle of a view whose descriptor address
/// is made of a first-lane read that helper lanes take their own value of
/// (`lower.rs` `Lower::helper_reads_own`) is marked non-uniform, as its index may differ
/// between lanes; nor is the index read from the wave's first lane then ([`HEAP_FIRST_LANE`]).
/// Taken for one lane's view by AMD's compiler, the device was lost on an RX 9070 XT, another
/// port found. NVIDIA's compiler reads each lane's own index either way.
// Adapted: see docs/credits.md.
pub static HELPER_HANDLES: AmdForm = AmdForm::new("LEONIDA_HELPER_HANDLES");

/// `LEONIDA_DWORD_COMPARES`: 64-bit integers are compared by their dwords, the high ones
/// first (`lower.rs` `Lower::compare64`: `v_cmp_*_u64`, `v_cmp_*_i64` and the carry of
/// `v_mad_u64_u32`), not as one 64-bit compare, which AMD's D3D12 compiler orders as if the
/// dwords were swapped where the two sides share one: wrong in 124 of 324 cases on an RX 7900
/// XT and on an RX 9070, other ports measured, where WARP and NVIDIA are right. Both forms
/// give the same for every value.
// Adapted: see docs/credits.md.
pub static DWORD_COMPARES: AmdForm = AmdForm::new("LEONIDA_DWORD_COMPARES");

/// `LEONIDA_JOIN_EDGES`: the blocks with no instruction that only branch on are left out of
/// the module (`bitcode.rs` `Module::skip_empty_edges`), so that a loop whose exits all lead
/// to one join has one exit, as DXC writes it. AMD's compiler joined the lanes of each empty
/// exit behind flags of their own and kept more values live: 144 vector registers against 72
/// in one compute program and 96 against 45 in another on an RX 7900 XT, another port
/// measured; a program with fewer runs more waves at once. No instruction moves.
pub static JOIN_EDGES: AmdForm = AmdForm::new("LEONIDA_JOIN_EDGES");

/// `LEONIDA_JOINED_INDEX`: on an RX 6000 card, every view handle of the compute program
/// [`JOINED_INDEX_PROGRAM`] whose index is not a constant is marked non-uniform. It picks its
/// views behind a per-lane branch whose sides meet again; two other ports mark its indices so
/// on RDNA 2, where the driver's compiler otherwise gave every lane one lane's view. Marking
/// an index that is alike in every lane changes no result. `1` asks it on any card.
// Adapted: see docs/credits.md.
pub static JOINED_INDEX: AmdForm = AmdForm::new("LEONIDA_JOINED_INDEX");

/// The program [`JOINED_INDEX`] is for.
const JOINED_INDEX_PROGRAM: u64 = 0x3e28_ebd6_128b_d351;

/// Whether an index of the program `hash`, a `constant` or not, is marked non-uniform by
/// `form` ([`JOINED_INDEX`]) on a host that is an RX 6000 card (`rdna2`) or not.
pub(super) fn joined_index(hash: u64, constant: bool, rdna2: bool, form: &AmdForm) -> bool {
    hash == JOINED_INDEX_PROGRAM && !constant && (form.asked() == Some(true) || rdna2 && form.on())
}

/// `LEONIDA_REPEATED_TEST`: in the compute program [`REPEATED_TEST_PROGRAM`] (the skinning of
/// people with their velocity), a branch on "the list is empty", asked a second time where a
/// search of that list has found a record, goes its one possible way
/// (`bitcode/opt.rs` `Module::fold_repeated_test`). The branch is decided by then, so no
/// result changes; on RDNA 3 cards AMD's compiler could take its wrong side and the people's
/// geometry went wrong, two other ports found.
pub static REPEATED_TEST: AmdForm = AmdForm::new("LEONIDA_REPEATED_TEST");

/// The program [`REPEATED_TEST`] is for.
pub(super) const REPEATED_TEST_PROGRAM: u64 = 0xdd24_ff46_af3a_e6ee;

/// Whether `form` ([`REPEATED_TEST`]) takes the program `hash`.
pub(super) fn repeated_test(hash: u64, form: &AmdForm) -> bool {
    hash == REPEATED_TEST_PROGRAM && form.on()
}

/// `LEONIDA_LOOP_EXIT`: a loop whose last block only jumps back meets its iteration limit
/// (`lower.rs` `LOOP_LIMIT`) in the branch before that block and leaves through the loop's own
/// exit (`Lower::latch_behind`), where its latch had a way out of the program. For that way
/// out inside each loop, AMD's compiler kept the whole program's values through its loops: 256
/// vector registers and spills to memory in a ray tracing gather on an RX 7900 XT, 144
/// without, another port measured. A lane that meets the limit (a loop that never ends) goes
/// on after the loop instead of leaving the program; every other lane computes what it did.
pub static LOOP_EXIT: AmdForm = AmdForm::new("LEONIDA_LOOP_EXIT");

/// `LEONIDA_HEAP_KINDS`: a read of a buffer the program picks from the view heap by an index
/// it computes runs only where the slot holds a view of that kind (`lower.rs`
/// `heap_load_kind`, `raw_heap_load_guard`), and gives zero elsewhere; the host marks the slots
/// of constant buffers in its table for that ([`super::shader::SLOT_STRIDE_CBV`]). Without it
/// a slot of a texture, or an empty one, is read as a constant buffer, and raw loads run
/// whatever the slot holds: a Radeon can fault on an image's descriptor read as a buffer's,
/// other ports found. On the console, and on NVIDIA cards, such a read gives nothing.
// Adapted: see docs/credits.md.
pub static HEAP_KINDS: AmdForm = AmdForm::new("LEONIDA_HEAP_KINDS");

/// `LEONIDA_OWN_FLOATS`: `v_max_f32`, `v_min_f32` and the conversion to 16 bits rounded toward
/// zero are the host's own instructions, as they come. An AMD card has the console's: its
/// maximum and minimum put -0 below +0, and `f32tof16` rounds toward zero, so the five or so
/// operations that order two zeros, and the conversion made by hand, are not needed there,
/// another port found. What it could show, if a driver made something else of the two: the
/// sign of a zero, or a last bit of a 16-bit value.
// Adapted: see docs/credits.md.
pub static OWN_FLOATS: AmdForm = AmdForm::new("LEONIDA_OWN_FLOATS");

/// `LEONIDA_PLACE_VALUES`: in a compute program that repeats much of its arithmetic in sibling
/// branches, every value that does not depend on where it is made is made once, between its
/// operands and its readers (`bitcode/opt/shared_values.rs`), where that makes at least a
/// fifth of the program and 3000 instructions one with another and does not hold more
/// registers. For `CS_ScreenProbes_ActivateRays`, whose registers AMD's compiler otherwise
/// keeps in memory. The same arithmetic runs on the same operands: no result changes.
// Adapted: see docs/credits.md.
pub static PLACE_VALUES: AmdForm = AmdForm::new("LEONIDA_PLACE_VALUES");

/// `LEONIDA_LOCAL_LANE_MASKS`: on an RX 6000 card, the two programs of the irradiance cache that
/// shade its probes ([`LOCAL_MASK_PROGRAMS`]) make boolean logic between lane conditions again
/// in each block that reads it, instead of keeping one block's for the blocks below. Shared,
/// too many probes were refused there and the shading took much longer at night, other ports
/// found. The same holds of what [`PLACE_VALUES`] places on such a card, but in
/// `CS_ScreenProbes_ActivateRays`. No result changes. `1` asks it on any card.
// Adapted: see docs/credits.md.
pub static LOCAL_LANE_MASKS: AmdForm = AmdForm::on_rdna2("LEONIDA_LOCAL_LANE_MASKS");

/// The programs [`LOCAL_LANE_MASKS`] takes whole: the irradiance cache's ShadeVerify and Shade.
const LOCAL_MASK_PROGRAMS: [u64; 2] = [0xa53a_7977_fe76_2268, 0x5a51_983c_7d66_607b];

/// Whether the program `hash` is one of [`LOCAL_MASK_PROGRAMS`], with the form `on`.
pub(super) fn local_lane_masks(hash: u64, on: bool) -> bool {
    on && LOCAL_MASK_PROGRAMS.contains(&hash)
}

/// `LEONIDA_HELPER_AT_ENTRY`: on an RX 7000 card under Windows, the pixel programs
/// [`HELPER_AT_ENTRY_PROGRAMS`], whose lanes go on past the kill ([`KILLS_GO_ON`]), ask once at
/// their entry whether a lane is a helper, not in each round of the loops that take the lanes
/// apart (`lower.rs` `Lower::helper_reads_own`): the driver hung in them, players of other
/// ports reported. No lane becomes a helper after the entry in such a program (its kills are
/// at the export), so the answer is the same. `1` asks it on any card. 1af4a50c7fb40c97 is the
/// twin of b37565055f2f7d3b, the same kills and quad masks: two reports of another port, of
/// RX 7600 XT cards indoors and in a garage, stopped in its draw.
// Adapted: see docs/credits.md.
pub static HELPER_AT_ENTRY: AmdForm = AmdForm::on_rdna3_windows("LEONIDA_HELPER_AT_ENTRY");

/// `LEONIDA_MESH_PLAIN_RASTER`: on an RX 7000 card under Windows, the mesh pipelines are drawn without conservative
/// rasterization, with which AMD's driver hung there. No form of a program: the pipelines' (`leonida_gpu`, `pipeline/plain_raster.rs`).
// Adapted: see docs/credits.md.
pub static MESH_PLAIN_RASTER: AmdForm = AmdForm::on_rdna3_windows("LEONIDA_MESH_PLAIN_RASTER");

/// The programs [`HELPER_AT_ENTRY`] is for.
pub(super) const HELPER_AT_ENTRY_PROGRAMS: [u64; 6] = [
    0x1af4_a50c_7fb4_0c97,
    0x35df_f737_5942_8365,
    0x43fc_2af1_f709_20f1,
    0x59b1_ba49_4f18_c894,
    0xb375_6505_5f2f_7d3b,
    0xc10e_7d95_d826_6d2a,
];

/// `LEONIDA_LDS_WAVE_FENCE`: a fence of the thread group's memory, with no wait for its
/// threads, before each access to that memory in a compute program whose console wave runs as
/// one host wave (`lower.rs`, `Lower::inst`). The console runs a wave's lanes in step, so that a
/// lane reads what another stored by an instruction before with no barrier; the host promises no
/// such thing, and Intel's compiler moves the read ahead: tiles of 8 x 8 shadows lit or dark at
/// random, indoors and at night, on an Arc B580. On Intel cards under Windows alone.
// Adapted: see docs/credits.md.
pub static LDS_WAVE_FENCE: AmdForm = AmdForm::on_intel("LEONIDA_LDS_WAVE_FENCE");

/// `LEONIDA_RAY_SOUND`: a ray whose origin or direction has an infinity in it, or that goes nowhere, traces nothing and
/// is a miss (`rayquery.rs`, `emit_ray_sound`), as one with a NaN is on every card. The title traces some where it sorts
/// its reflections' rays, and Radeon cards were lost there at times, other ports found. On AMD cards alone; not run on one
/// here.
// Adapted: see native/NOTICE.md.
pub static RAY_SOUND: AmdForm = AmdForm::new("LEONIDA_RAY_SOUND");

/// `LEONIDA_BYTES_APART`: a `v_perm_b32` that puts bytes together from more than one distance
/// (a swap of a dword's bytes among them) takes each by itself, as a field of eight bits
/// (`lower.rs` `Lower::bytes_apart`), not by shifts and masks of the whole. Intel's compiler
/// knows a byte swap in the second and made a wrong one of it, the low byte twice, on the
/// B series. The same value on every card. On Intel cards under Windows alone.
// Adapted: see docs/credits.md.
pub static BYTES_APART: AmdForm = AmdForm::on_intel("LEONIDA_BYTES_APART");

/// `LEONIDA_TABLE_ATOMICS`: the additions of the exposure's histograms ([`HISTOGRAMS`]) are atomics
/// of a typed view, as the title's are (`RWBuffer<uint>`), not raw ones through that view's
/// descriptor (`lower.rs`, `Lower::buffer`). The second is not defined in Direct3D 12; NVIDIA's
/// and AMD's cards do it, and an Arc B580 lost every bin from the 64th on. On Intel cards under
/// Windows alone.
// Adapted: see docs/credits.md.
pub static TABLE_ATOMICS: AmdForm = AmdForm::on_intel("LEONIDA_TABLE_ATOMICS");

/// The program that adds up the exposure's histograms ([`TABLE_ATOMICS`]): both its buffers of 256
/// dwords are views of a table, and its atomics go to no other.
pub(super) const HISTOGRAMS: u64 = 0x214c_ae4f_6e1e_f745;
// option-only: begin

// (Marked so that no host's key takes this part: the cards it does nothing on keep their translations. An Intel card's
// key says it by itself, [`key_state`].)

// `TABLE_ATOMICS` beyond the histograms: the atomics of every buffer the title declares with a format (`RWBuffer<uint>`)
// and takes from a table are typed ones ([`declared_typed`]). Raw ones go astray through such a view wherever they are:
// an Arc B580 (32.0.101.9261) kept the lamps of the clusters in the left quarter of the screen alone, whose number is a
// column's place first, so that the rest of the picture was lit by none.
thread_local! {
    /// The unordered buffers the program in hand declares with a format, a bit a register ([`enter_declared`]).
    static DECLARED: std::cell::Cell<u128> = const { std::cell::Cell::new(0) };
}

/// Puts back what [`enter_declared`] took the place of.
pub(super) struct Declared(u128);

impl Drop for Declared {
    fn drop(&mut self) {
        DECLARED.set(self.0);
    }
}

/// Makes the buffers container `c` declares those [`declared_typed`] knows on this thread, until the result is dropped.
pub(super) fn enter_declared(c: &crate::dxbc::Container) -> Declared {
    enter_declared_registers(c.part(crate::dxbc::FourCC::PSV0).map_or(0, |part| typed_buffers(part.data)))
}

/// [`enter_declared`] of the registers whose bits are set.
pub(super) fn enter_declared_registers(typed: u128) -> Declared {
    Declared(DECLARED.replace(typed))
}

/// Whether the title declares the unordered buffer `used` of a table with a format: the host's view of it is a typed one,
/// as the title's.
pub(super) fn declared_typed(used: &crate::native::UsedResource) -> bool {
    use crate::native::{ResourceType, RootType};
    (used.kind, used.root, used.dwords) == (ResourceType::Uav, RootType::Table, 4)
        && used.lower_bound < u128::BITS
        && DECLARED.get() >> used.lower_bound & 1 == 1
}

/// The registers of the unordered buffers with a format in `psv` (a container's `PSV0`), a bit each, but for a register
/// that a buffer without one has too in another space (none in the title's 25,904 programs, whose last such register is
/// 65). None where the part does not say the kinds (before its version 1).
fn typed_buffers(psv: &[u8]) -> u128 {
    /// `PSVResourceType::UAVTyped`; those after it are the raw and the structured ones.
    const TYPED: u32 = 6;
    /// DXIL's resource kind of a typed buffer.
    const BUFFER: u32 = 10;
    let word = |at: usize| crate::dxbc::u32_at(psv, at).ok();
    let read = || {
        let list = 4 + word(0)? as usize;
        let count = word(list)? as usize;
        let size = if count == 0 { 0 } else { word(list + 4)? as usize };
        let (mut typed, mut other) = (0u128, 0u128);
        for i in 0..if size < 24 { 0 } else { count } {
            let at = list + 8 + i * size;
            let (resource, low, high, kind) = (word(at)?, word(at + 8)?, word(at + 12)?, word(at + 16)?);
            let registers = (low..=high.min(u128::BITS - 1)).fold(0, |set, register| set | 1 << register);
            match resource {
                TYPED if kind == BUFFER => typed |= registers,
                7..=9 => other |= registers,
                _ => {}
            }
        }
        Some(typed & !other)
    };
    read().unwrap_or(0)
}
// option-only: end

// option-only: begin
// (What follows is a Radeon's alone, and each program it changes has a key of its own ([`keyed`]): marked so that no host's
// key takes it whole, and neither another maker's card nor a program it leaves as it is is translated again.)

/// `LEONIDA_NEST_JOINS`: on a Radeon under Windows, the compute program [`NESTED_PROGRAM`] has its joins inside one another
/// (`bitcode/opt/nests.rs`), the only form AMD's compiler takes branches in: it copied what follows a join of 222 ways for
/// each of them. Nothing runs twice and no value changes.
// Adapted: see docs/credits.md.
pub static NEST_JOINS: AmdForm = AmdForm::on_windows("LEONIDA_NEST_JOINS");

/// The program [`NEST_JOINS`] is for: `CS_ScreenProbes_ActivateRays`, as [`PLACE_VALUES`] is.
const NESTED_PROGRAM: u64 = 0x39f0_e9ae_b156_a61c;

/// The least ways into a join aside for the pass to take the program.
pub(super) const WIDE_JOIN: usize = 16;

/// Whether the program `hash` has its joins nested ([`NEST_JOINS`]).
pub(super) fn nests_joins(hash: u64) -> bool {
    NEST_JOINS.on() && hash == NESTED_PROGRAM
}

/// `LEONIDA_WHOLE_WAVES`: on an RX 9000 card under Windows, the compute programs [`WHOLE_WAVE_PROGRAMS`], whose lanes never
/// meet, ask for waves of 64 lanes instead of leaving the width to the driver. The same threads run the same code. `1` asks
/// it on any Radeon, where nobody measured it.
// Adapted: see docs/credits.md.
pub static WHOLE_WAVES: AmdForm = AmdForm::on_windows("LEONIDA_WHOLE_WAVES");

/// The programs [`WHOLE_WAVES`] is for: those a player of another port found faster in waves of 64 lanes than of 32 on an
/// RX 9070 at 2560 x 1440, with the milliseconds of a frame each took so and so.
const WHOLE_WAVE_PROGRAMS: [u64; 24] = [
    0xb58e_b3ca_6ee4_6427, // 0.099, 0.044
    0x8cb2_7ccf_2d50_c606, // 0.181, 0.146
    0xc381_deae_d1ad_b29e, // 0.049, 0.025
    0x6802_9c67_dca0_1425, // 0.047, 0.033
    0x4fb4_1636_9fc5_0b6e, // 0.037, 0.025
    0x0016_7d58_cc5a_78d7, // 0.034, 0.023
    0x53bf_43a0_abcc_da0e, // 0.027, 0.017
    0x6bb4_93a3_9685_ddcc, // 0.071, 0.061
    0x09a7_3f5b_cb3e_e2e8, // 0.033, 0.024
    0x1171_43a2_78e9_a631, // 0.056, 0.048
    0xe10b_afd8_8a74_67ad, // 0.012, 0.004
    0x565c_c0b3_8920_b229, // 0.017, 0.010
    0xef05_293f_6107_fc99, // 0.023, 0.016
    0x9f01_7d90_1137_7efa, // 0.017, 0.011
    0x7ddd_1b51_1732_d145, // 0.028, 0.023
    0x11bb_ed94_ee7a_3243, // 0.023, 0.018
    0x87bf_9e3f_2bf2_f052, // 0.010, 0.005
    0xdce0_85c0_7b94_14b6, // 0.025, 0.021
    0x5ee3_4f7a_7bda_e85b, // 0.005, 0.001
    0x914e_8614_1fa3_b37f, // 0.020, 0.016
    0x0908_c3a8_5098_c08c, // 0.032, 0.029
    0x5d11_3aa6_8307_60b6, // 0.018, 0.015
    0x0452_fc2d_2e2f_c4c3, // 0.005, 0.001
    0xd46d_fa0a_9022_64ca, // 0.017, 0.014
];

/// Whether the program `hash` asks for waves of 64 lanes where its own code does not mind the width ([`WHOLE_WAVES`]).
pub(super) fn whole_waves(hash: u64) -> bool {
    let on = form_on(WHOLE_WAVES.asked(), WHOLE_WAVES.on() && host_rx_9000());
    on && host_amd() && !super::host_uses_wave32() && WHOLE_WAVE_PROGRAMS.contains(&hash)
}

/// `LEONIDA_UPPER_LANES`: a pixel or vertex program of 32-lane console waves that goes through the lanes of a mask (its first
/// set bit, then that lane's value) finds those of the host wave's upper half too (`lower.rs`
/// `Lower::first_of_both_halves`). AMD's driver runs pixel programs in waves of 64 lanes, whose width they cannot ask for:
/// once only lanes 32 to 63 were left there was no such bit, the lane read was none, and what they drew came out black in
/// blocks, other ports found. A host of 32 lanes at most has no such half.
// Adapted: see docs/credits.md.
pub static UPPER_LANES: AmdForm = AmdForm::new("LEONIDA_UPPER_LANES");

/// Whether [`UPPER_LANES`] holds on this host.
pub(super) fn upper_lanes() -> bool {
    UPPER_LANES.on() && !super::host_uses_wave32()
}

/// Whether [`UPPER_LANES`] may change `program`, as far as its key goes.
fn goes_through_lanes(program: &crate::native::NativeProgram) -> bool {
    use crate::native::HwStage;
    matches!(program.stage, HwStage::Ps | HwStage::Vs)
        && !program.wave64
        && crate::gfx10::has_instruction(&program.patched_code(), |name| name == "s_ff1_i32_b32")
}

/// `LEONIDA_FAST_GRAPHICS`: off unless `1` asks it, on a Radeon alone. The programs that draw take the card's own arithmetic
/// ([`super::passes::FastMath::Full`], as on NVIDIA's cards), and those that compute keep what the card has by default: some
/// keep from frame to frame what once was no number. So a port for Radeons has it by default, after timing the two forms on
/// an RX 7900 XT; not tried on one here. [`OWN_ARITHMETIC`] keep theirs.
// Adapted: see docs/credits.md.
pub static FAST_GRAPHICS: AmdForm = AmdForm::on_windows("LEONIDA_FAST_GRAPHICS");

/// The programs [`FAST_GRAPHICS`] leaves as they are, as that port does: with one of the first, which was not found out,
/// the windows of cars came out black and mirrored nothing; two make them dark; two mesh programs go with those; and the
/// last discard pixels in loops RX 7000 cards were lost in.
const OWN_ARITHMETIC: [u64; 34] = [
    0x11bf_217a_d13e_dd7c,
    0x1407_289e_381d_f336,
    0x311d_36f1_c9e4_eaa9,
    0x3212_e1d1_8510_4746,
    0x3ae2_5b11_290c_adde,
    0x4cde_9067_81d9_b043,
    0x4eb4_07bd_8e8d_0223,
    0x5277_115a_95ef_db8d,
    0x55e5_2a40_b5d7_9b20,
    0x5630_e9f8_8a7b_f24d,
    0x7364_4c6a_0b7b_5b35,
    0x7586_49b5_5984_55c8,
    0x8607_7023_d6c1_ec62,
    0x8f84_b284_82aa_eca9,
    0x91ab_4f26_e3c6_f348,
    0x98d6_4e44_9af3_9d03,
    0x9ff3_db5a_b860_9686,
    0xa5d8_f398_92a6_3276,
    0xa885_ba5d_98ce_46bf,
    0xb611_cae9_27f4_1d36,
    0xc4a2_69f4_eeba_3cac,
    0xc5d4_ff74_b695_d1f2,
    0xc94c_4c7b_5775_cc2b,
    0xd7b9_7830_ede6_1511,
    0xe63b_dd53_a9b4_7da8,
    0xef8d_349e_75ba_18d5,
    0xb375_6505_5f2f_7d3b,
    0x573d_1857_e903_fab5,
    0xcf43_bdbf_c75c_9296,
    0x656f_dcac_1e85_f2ea,
    0x35df_f737_5942_8365,
    0x43fc_2af1_f709_20f1,
    0x59b1_ba49_4f18_c894,
    0xc10e_7d95_d826_6d2a,
];

/// Whether the program `hash` of `stage` takes the card's own arithmetic by [`FAST_GRAPHICS`].
pub(super) fn fast_graphics(stage: crate::native::HwStage, hash: u64) -> bool {
    FAST_GRAPHICS.asked() == Some(true) && host_amd() && draws_fast(stage, hash)
}

/// [`fast_graphics`] with the form on.
fn draws_fast(stage: crate::native::HwStage, hash: u64) -> bool {
    stage != crate::native::HwStage::Cs && !OWN_ARITHMETIC.contains(&hash)
}

/// What the key of a program that [`asks_once`] by itself says.
const ONCE: &str = "LEONIDA_HELPER_AT_ENTRY by itself";

/// [`RAY_SOUND`] on an Intel card under Windows too, unless its switch says otherwise: Direct3D says of no card what it is to do with a ray that has no
/// place or no way. Not tried on an Intel card here. Its programs' replacements have the same (`shaders/replace/sound_rays.hlsli`), so a translation
/// runs in the place of one of those alone. The programs that trace say so in their keys ([`keyed`]), and no other program is translated again.
fn intels_sound_rays() -> bool {
    host_intel() && RAY_SOUND.asked().is_none()
}

/// What the key of a program that traces says on an Intel card ([`intels_sound_rays`]).
const SOUND_ON_INTEL: &str = "LEONIDA_RAY_SOUND by itself";

/// A form as the key of all of a host's programs has it ([`key_state`]).
struct OfAll(&'static AmdForm);

impl OfAll {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn on(&self) -> bool {
        self.0.on() && !(std::ptr::eq(self.0, &RAY_SOUND) && intels_sound_rays())
    }
}

/// Whether the pixel program `p`, whose lanes go on past a kill, asks once at its entry whether a lane is a helper
/// ([`HELPER_AT_ENTRY`]) though it is none of [`HELPER_AT_ENTRY_PROGRAMS`]: it reads the first lane's value in a loop, where
/// it would ask in each round, and nowhere behind an export, where a lane may have become one. All 3162 of the title's
/// that ask in rounds do so; the driver was seen to hang in two more of them (0xc4a269f4eeba3cac, twice at one place,
/// and 0x5277115a95efdb8d, each on an RX 7600).
pub(super) fn asks_once(p: &crate::ir::Program) -> bool {
    HELPER_AT_ENTRY.on() && asks_in_rounds(p)
}

pub(super) fn asks_in_rounds(p: &crate::ir::Program) -> bool {
    let reach = |from: usize| {
        let (mut seen, mut todo) = (vec![false; p.blocks.len()], p.blocks[from].exit.successors().to_vec());
        while let Some(b) = todo.pop() {
            if !std::mem::replace(&mut seen[b], true) {
                todo.extend(p.blocks[b].exit.successors().iter());
            }
        }
        seen
    };
    let asks = |i: &crate::ir::Inst| i.name() == "v_readfirstlane_b32";
    let within = |insts: &[crate::ir::Inst]| insts.iter().any(asks);
    let mut round = false;
    for (b, block) in p.blocks.iter().enumerate() {
        round |= within(&block.insts) && reach(b)[b];
        if let Some(at) = block.insts.iter().position(|i| i.name().starts_with("exp")) {
            let after = reach(b);
            if within(&block.insts[at..]) || (0..after.len()).any(|o| after[o] && within(&p.blocks[o].insts)) {
                return false;
            }
        }
    }
    round
}

/// Whether [`asks_once`] may hold of `program`, as far as its key goes.
fn may_ask_in_rounds(program: &crate::native::NativeProgram) -> bool {
    let has = |what: &str| crate::gfx10::has_instruction(&program.patched_code(), |name| name.starts_with(what));
    program.stage == crate::native::HwStage::Ps && has("v_readfirstlane") && has("s_wqm")
}

/// `LEONIDA_JOINED_ADDITIONS`: on an Intel card under Windows, in the compute program [`BINNED_RAYS`], the lanes of a wave that add to one counter do it
/// once between them, with their sum (`lower/joined_adds.rs`). Each of its threads, one ray of the indirect light, adds to its probe's total (128 rays have
/// one) and to one of the eight ways of its tile of the screen, and reads neither back. One addition to a counter waits for the other: on an Arc B580 the
/// program took 0.67 ms of a frame and 0.19 ms so, by a report of another port; not measured here. The counters end as they did, for whole numbers add
/// up the same in any order.
// Adapted: see native/NOTICE.md.
pub static JOINED_ADDITIONS: AmdForm = AmdForm::on_intel("LEONIDA_JOINED_ADDITIONS");

/// The program [`JOINED_ADDITIONS`] is for: `ScreenProbes_EvaluateRayRequests_RayBinning`, which sorts the rays of the indirect light by their ways.
pub(super) const BINNED_RAYS: u64 = 0xcb6a_dcc6_da26_13ff;

/// Whether the program `hash` adds so.
pub(super) fn joins_additions(hash: u64) -> bool {
    JOINED_ADDITIONS.on() && hash == BINNED_RAYS
}

/// `LEONIDA_MEDIAN_BITS`: on an Intel card under Windows, a median of three floats takes the smallest number where one of them is none by a choice between
/// the bits of the two, not between the floats (`lower.rs`, `Lower::med3`). Intel's compiler is said to make one of its own minimums or maximums of that
/// choice and of those before it, which gives another answer for what is no number: that then reached a target of the picture. The same value on every
/// card, to the bit. The programs without such a median keep their keys ([`keyed`]).
// Adapted: see native/NOTICE.md.
pub static MEDIAN_BITS: AmdForm = AmdForm::on_intel("LEONIDA_MEDIAN_BITS");

/// Whether `program` has a median of three floats, as far as its key goes.
fn takes_medians(program: &crate::native::NativeProgram) -> bool {
    crate::gfx10::has_instruction(&program.patched_code(), |name| matches!(name, "v_med3_f32" | "v_med3_f16"))
}

/// The forms that take some programs only, a Radeon's and the last three an Intel card's, for the log and for the first start's list.
pub fn forms_by_program() -> [(&'static str, bool); 7] {
    [
        (UPPER_LANES.name(), upper_lanes()),
        (NEST_JOINS.name(), NEST_JOINS.on()),
        (WHOLE_WAVES.name(), form_on(WHOLE_WAVES.asked(), WHOLE_WAVES.on() && host_rx_9000()) && host_amd()),
        (FAST_GRAPHICS.name(), FAST_GRAPHICS.asked() == Some(true) && host_amd()),
        (SOUND_ON_INTEL, intels_sound_rays()),
        (JOINED_ADDITIONS.name(), JOINED_ADDITIONS.on()),
        (MEDIAN_BITS.name(), MEDIAN_BITS.on()),
    ]
}

/// `digest` ([`super::by_hash::rules_for`]) of the program `hash` with those of these forms that change it: a program none
/// changes keeps its key, and on another maker's card all do.
pub(super) fn keyed(digest: [u8; 32], hash: u64, program: Option<&crate::native::NativeProgram>) -> [u8; 32] {
    let stage = program.map_or(crate::native::HwStage::Ps, |p| p.stage);
    let made = [
        (UPPER_LANES.name(), upper_lanes() && program.is_none_or(goes_through_lanes)),
        // (with the pass itself, which no other program's key takes)
        (NESTS, nests_joins(hash)),
        (WHOLE_WAVES.name(), whole_waves(hash)),
        (FAST_GRAPHICS.name(), fast_graphics(stage, hash)),
        (ONCE, HELPER_AT_ENTRY.on() && !HELPER_AT_ENTRY_PROGRAMS.contains(&hash) && program.is_none_or(may_ask_in_rounds)),
        (SOUND_ON_INTEL, intels_sound_rays() && super::sites::listed(hash)),
        // (with what makes them, which no other program's key takes)
        (JOINED_ADDS, joins_additions(hash)),
        (MEDIAN_BITS.name(), MEDIAN_BITS.on() && program.is_none_or(takes_medians)),
    ];
    keyed_with(digest, &made)
}

/// The source of [`JOINED_ADDITIONS`].
pub(crate) const JOINED_ADDS: &str = include_str!("lower/joined_adds.rs");

/// The source of [`NEST_JOINS`]' pass.
pub(crate) const NESTS: &str = include_str!("bitcode/opt/nests.rs");

/// [`keyed`] with the forms in `made` that are on.
fn keyed_with(digest: [u8; 32], made: &[(&str, bool)]) -> [u8; 32] {
    if made.iter().all(|form| !form.1) {
        return digest;
    }
    let mut key = blake3::Hasher::new();
    key.update(&digest);
    for (name, _) in made.iter().filter(|form| form.1) {
        key.update(name.as_bytes());
        key.update(b"=1;");
    }
    *key.finalize().as_bytes()
}

// option-only: end
/// Every form of this module ([`forms`]).
static FORMS: [&AmdForm; 23] = [
    &COHERENT_VIEWS,
    &HEAP_FIRST_LANE,
    &BVH_FENCES,
    &WAVE32_RETRY,
    &NO_LIVE_QUADS,
    &KILLS_GO_ON,
    &SPLIT_JOINS,
    &HEAP_INDICES_APART,
    &HELPER_HANDLES,
    &DWORD_COMPARES,
    &JOIN_EDGES,
    &JOINED_INDEX,
    &REPEATED_TEST,
    &LOOP_EXIT,
    &HEAP_KINDS,
    &OWN_FLOATS,
    &PLACE_VALUES,
    &LOCAL_LANE_MASKS,
    &HELPER_AT_ENTRY,
    &LDS_WAVE_FENCE,
    &BYTES_APART,
    &TABLE_ATOMICS,
    &RAY_SOUND,
];

/// The forms of this module, for the translation cache's key and the log.
pub fn forms() -> &'static [&'static AmdForm] {
    &FORMS
}

/// The line that opens a part of the translator's sources made for AMD hosts (this module's
/// forms, where other modules call them), which [`key_sources`] leaves out on other hosts.
const ONLY_BEGIN: &str = "// amd-only: begin";
/// The line that closes it.
const ONLY_END: &str = "// amd-only: end";
/// A line that is a comment in the code and, without this mark, a line of the key's text:
/// the line an [`ONLY_BEGIN`] part took the place of.
const KEY_LINE: &str = "// amd-key: ";
// option-only: begin
/// The lines around a part of the translator's sources made for an option of the player's
/// ([`super::postfx`]), which [`key_sources`] leaves out on every host: it does nothing while the
/// option is as it comes, and the programs it changes then have a key of their own.
const OPTION_BEGIN: &str = "// option-only: begin";
const OPTION_END: &str = "// option-only: end";
// option-only: end

/// The files made for AMD hosts alone, which [`key_sources`] leaves out whole on other hosts.
const AMD_FILES: [&str; 3] = [
    include_str!("amd.rs"),
    include_str!("bitcode/opt/shared_values.rs"),
    include_str!("bitcode/opt/shared_values/check.rs"),
];

/// The translator's sources as the translation cache's key takes them (`leonida_shader::sources`,
/// hashed by `leonida-gpu` `shader_cache`) from `all`, every core source as it is on disk.
///
/// On a host where no form is on (every host but an AMD one, or an Intel one under Windows, unless
/// a form's switch says `1`), each source without its [`ONLY_BEGIN`] .. [`ONLY_END`] parts and with its
/// [`KEY_LINE`] lines as the lines they name, and without [`AMD_FILES`]: the text the
/// translator had before the AMD forms, byte for byte. Such a host makes the same programs
/// as before (every form off), so it keeps the same key, and with it every translation and
/// pipeline its players have made already. A change outside those parts changes the key as
/// it always did.
///
/// On an AMD host, or wherever a form is on: every source as it is, and a last entry that
/// says the host and each form ([`key_state`]), so that its translations are its own.
pub fn key_sources(all: &'static [&'static str]) -> &'static [&'static str] {
    static PLAIN: OnceLock<Vec<&'static str>> = OnceLock::new();
    static WITH_FORMS: OnceLock<Vec<&'static str>> = OnceLock::new();
    if keyed_with_forms() {
        WITH_FORMS.get_or_init(|| {
            let mut sources = all.to_vec();
            // option-only: begin
            sources.iter_mut().for_each(|source| *source = without_options(source));
            // option-only: end
            sources.push(String::leak(key_state()));
            sources
        })
    } else {
        PLAIN.get_or_init(|| {
            all.iter()
                .filter(|&&source| !AMD_FILES.contains(&source))
                .map(|&source| match without_amd(source) {
                    Some(text) => &*String::leak(text),
                    None => source,
                })
                // option-only: begin
                .map(without_options)
                // option-only: end
                .collect()
        })
    }
}

/// Whether the key takes the AMD forms ([`key_sources`]): on an AMD host, or with a form on.
fn keyed_with_forms() -> bool {
    host_amd() || forms().iter().any(|form| form.on())
}

/// The host and the forms, as the key takes them on an AMD host ([`key_sources`]).
fn key_state() -> String {
    let mut state = format!("amd host {} rx 6000 {}", u8::from(host_amd()), u8::from(host_rdna2()));
    if host_intel() {
        state.push_str(" intel host 1");
    }
    for form in forms() {
        // option-only: begin
        // (What [`keyed`] says of the programs it changes is not said here, or every one of an Intel card's would be another.)
        let form = &OfAll(form);
        // option-only: end
        state.push_str(&format!("; {} {}", form.name(), u8::from(form.on())));
    }
    // option-only: begin
    // (what it does since it is for every program's atomics)
    if TABLE_ATOMICS.on() {
        state.push_str(" in every program");
    }
    // option-only: end
    state
}

// option-only: begin
/// `source` without its [`OPTION_BEGIN`] .. [`OPTION_END`] parts ([`key_sources`]).
fn without_options(source: &'static str) -> &'static str {
    if !source.contains(OPTION_BEGIN) {
        return source;
    }
    let mut text = String::with_capacity(source.len());
    let mut inside = false;
    for line in source.split_inclusive('\n') {
        let said = line.trim();
        if said == OPTION_BEGIN {
            assert!(!inside, "an option's part opened inside another");
            inside = true;
        } else if said == OPTION_END {
            assert!(inside, "an option's part closed that was not open");
            inside = false;
        } else if !inside {
            text.push_str(line);
        }
    }
    assert!(!inside, "an option's part left open");
    String::leak(text)
}

// option-only: end
/// `source` without its AMD parts, its [`KEY_LINE`] lines put back ([`key_sources`]); `None`
/// when it has neither.
fn without_amd(source: &str) -> Option<String> {
    if !source.contains(ONLY_BEGIN) && !source.contains(KEY_LINE) {
        return None;
    }
    let mut text = String::with_capacity(source.len());
    let mut inside = false;
    for line in source.split_inclusive('\n') {
        let said = line.trim();
        if said == ONLY_BEGIN {
            assert!(!inside, "an AMD part opened inside another");
            inside = true;
        } else if said == ONLY_END {
            assert!(inside, "an AMD part closed that was not open");
            inside = false;
        } else if inside {
        } else if let Some(rest) = line.trim_start_matches(' ').strip_prefix(KEY_LINE) {
            text.push_str(&line[..line.len() - line.trim_start_matches(' ').len()]);
            text.push_str(rest);
        } else {
            text.push_str(line);
        }
    }
    assert!(!inside, "an AMD part left open");
    Some(text)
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
        // RX 5700 XT (RDNA 1), 7900 XTX, 7800 XT, 7600, 7600M XT (RDNA 3), 9070 XT
        // (RDNA 4), an APU's graphics, and the ids just outside the ranges.
        for id in [0x731F, 0x744C, 0x747E, 0x7480, 0x73F0, 0x7550, 0x164E, 0x739F, 0x7400, 0x741F, 0x7440] {
            assert!(!rdna2_device(id), "{id:#06x}");
        }
    }

    #[test]
    fn rx_9000_cards_by_device_id() {
        assert!(rx_9000_device(0x7550) && rx_9000_device(0x7590));
        for id in [0, 0x73DF, 0x73F0, 0x744C, 0x7480, 0x754F, 0x7551, 0x758F, 0x7591, 0x75A0] {
            assert!(!rx_9000_device(id), "{id:#06x}");
        }
    }

    #[test]
    fn rx_7000_cards_by_device_id() {
        for id in [0x744C, 0x747E, 0x73F0, 0x7480, 0x7483, 0x7499, 0x749F] {
            assert!(rdna3_device(id) && !rdna2_device(id) && !rx_9000_device(id), "{id:#06x}");
        }
        for id in [0, 0x164E, 0x731F, 0x73BF, 0x73DF, 0x73FF, 0x743F, 0x74A1, 0x7550, 0x7590] {
            assert!(!rdna3_device(id), "{id:#06x}");
        }
    }

    /// The forms of one generation: off on every host but its own, whatever the vendor says.
    #[test]
    fn the_forms_of_one_generation_are_off_on_the_others() {
        assert_eq!(LOCAL_LANE_MASKS.only, Some(Generation::Rdna2));
        assert_eq!(HELPER_AT_ENTRY.only, Some(Generation::Rdna3));
        assert!(HELPER_AT_ENTRY.not_wine && !LOCAL_LANE_MASKS.not_wine);
        assert_eq!(PLACE_VALUES.only, None);
        if FORMS.iter().any(|f| f.asked().is_some()) {
            return; // (a form's switch set where the tests run)
        }
        for amd in [false, true] {
            // (no generation told: an older or unknown card)
            TEST_HOST_AMD.set(Some(amd));
            assert_eq!(PLACE_VALUES.on(), amd);
            assert!(!LOCAL_LANE_MASKS.on() && !HELPER_AT_ENTRY.on());
        }
        TEST_HOST_AMD.set(None);
    }

    #[test]
    fn lane_masks_stay_local_in_two_programs_alone() {
        for hash in LOCAL_MASK_PROGRAMS {
            assert!(local_lane_masks(hash, true));
            assert!(!local_lane_masks(hash, false) && !local_lane_masks(hash ^ 1, true));
        }
        assert!(!local_lane_masks(0, true));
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

    /// An Intel card has its own forms and the one it shares, an AMD card none of the first, and another host none.
    #[test]
    fn the_intel_forms_are_the_default_on_intel_cards_alone() {
        let on = |amd: bool, intel: bool| {
            (TEST_HOST_AMD.set(Some(amd)), TEST_HOST_INTEL.set(Some(intel)));
            let on: Vec<&str> = forms().iter().filter(|f| f.asked().is_none() && f.on()).map(|f| f.name()).collect();
            (TEST_HOST_AMD.set(None), TEST_HOST_INTEL.set(None));
            on
        };
        if forms().iter().any(|f| f.asked().is_some()) {
            return; // (a form's switch set where the tests run)
        }
        // option-only: begin
        // (And one that the keys of all its programs do not say, `an_intel_cards_sound_rays_are_in_the_keys_of_what_traces_alone`.)
        let on = |amd: bool, intel: bool| {
            let mut all = on(amd, intel);
            assert!(!intel || all.pop() == Some("LEONIDA_RAY_SOUND"));
            all
        };
        // option-only: end
        assert_eq!(on(false, true), ["LEONIDA_NO_LIVE_QUADS", "LEONIDA_LDS_WAVE_FENCE", "LEONIDA_BYTES_APART", "LEONIDA_TABLE_ATOMICS"]);
        assert_eq!(on(false, false), [""; 0], "an NVIDIA card, or an Intel one under Wine");
        let amd = on(true, false);
        assert!(amd.contains(&"LEONIDA_NO_LIVE_QUADS") && amd.contains(&"LEONIDA_HEAP_KINDS") && amd.contains(&"LEONIDA_RAY_SOUND"), "{amd:?}");
        assert!(!amd.contains(&"LEONIDA_LDS_WAVE_FENCE") && !amd.contains(&"LEONIDA_BYTES_APART"), "{amd:?}");
    }

    /// The key of an Intel host's translations is its own, and another host's says nothing of it.
    #[test]
    fn an_intel_host_has_a_key_of_its_own() {
        TEST_HOST_INTEL.set(Some(true));
        let (keyed, intel) = (keyed_with_forms(), key_state());
        TEST_HOST_INTEL.set(Some(false));
        let other = key_state();
        TEST_HOST_INTEL.set(None);
        assert!(keyed && intel.contains("intel host 1"), "{intel}");
        assert!(!other.contains("intel"), "{other}");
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
    fn only_a_pixel_programs_uniform_variable_index_is_read_from_the_first_lane() {
        assert!(first_lane_index(true, false, false, false, true));
        // the form off (another host), a compute program, a per-lane index, a constant, lane pairs
        assert!(!first_lane_index(true, false, false, false, false));
        assert!(!first_lane_index(false, false, false, false, true));
        assert!(!first_lane_index(true, true, false, false, true));
        assert!(!first_lane_index(true, false, true, false, true));
        assert!(!first_lane_index(true, false, false, true, true));
    }

    #[test]
    fn the_split_joins_are_the_default_on_amd_cards_under_windows_alone() {
        for rdna2 in [false, true] {
            assert!(SPLIT_JOINS.default_on(true, rdna2, false));
            assert!(!SPLIT_JOINS.default_on(true, rdna2, true), "Wine or Proton");
            assert!(!SPLIT_JOINS.default_on(false, rdna2, false), "an NVIDIA or Intel card");
            assert!(HEAP_KINDS.default_on(true, rdna2, true), "the other forms as before");
        }
    }

    #[test]
    fn only_one_programs_variable_indices_are_marked_and_on_rx_6000_cards_only() {
        static FORM: AmdForm = AmdForm::new("LEONIDA_TEST_JOINED_INDEX_UNSET");
        TEST_HOST_AMD.set(Some(true));
        assert!(joined_index(JOINED_INDEX_PROGRAM, false, true, &FORM));
        assert!(!joined_index(JOINED_INDEX_PROGRAM, true, true, &FORM), "a constant index");
        assert!(!joined_index(JOINED_INDEX_PROGRAM, false, false, &FORM), "another AMD card");
        assert!(!joined_index(JOINED_INDEX_PROGRAM + 1, false, true, &FORM), "another program");
        TEST_HOST_AMD.set(Some(false));
        assert!(!joined_index(JOINED_INDEX_PROGRAM, false, false, &FORM), "another host");
        TEST_HOST_AMD.set(None);
    }

    /// The marks: a part goes, a key line comes back with its indentation, the rest stays as
    /// it is, line endings included.
    #[test]
    fn an_amd_part_is_left_out_of_the_key_and_its_key_line_put_back() {
        let source = "a\n    // amd-only: begin\n    b\n    // amd-only: end\n// amd-only: begin\nfn c() {\n// amd-only: end\n// amd-key: fn d() {\n    e\r\n  // amd-key: f\r\n";
        assert_eq!(without_amd(source).as_deref(), Some("a\nfn d() {\n    e\r\n  f\r\n"));
        assert_eq!(without_amd("a\nb\n"), None);
    }

    /// On a host where no form is on, the key's sources have no AMD part, no mark and none of
    /// [`AMD_FILES`]; the others are the files as they are.
    #[test]
    fn the_key_of_a_host_without_forms_has_no_amd_part() {
        if keyed_with_forms() {
            return; // (a form's switch set where the tests run)
        }
        let all = crate::all_sources();
        let key = crate::sources();
        assert_eq!(key.len(), all.len() - AMD_FILES.len());
        for text in key {
            for mark in [ONLY_BEGIN, ONLY_END, KEY_LINE, "amd::", "include_str!(\"emit/amd.rs\")"] {
                assert!(!text.contains(mark), "{mark} in the key's sources");
            }
        }
        let marked = all.iter().filter(|s| without_amd(s).is_some()).count();
        assert!(marked >= 4, "lib.rs, emit/mod.rs, lower.rs and shader.rs have AMD parts");
        for (&source, &text) in all.iter().filter(|&s| !AMD_FILES.contains(s)).zip(key) {
            // option-only: begin
            assert!(![OPTION_BEGIN, OPTION_END, "postfx::"].iter().any(|mark| text.contains(mark)));
            if source.contains(OPTION_BEGIN) {
                continue;
            }
            // option-only: end
            if without_amd(source).is_none() {
                assert!(source == text, "a text without AMD parts is another in the key");
            }
        }
    }

    // option-only: begin
    /// An option's part goes from every host's key, and the rest stays as it is, line endings included.
    #[test]
    fn an_options_part_is_left_out_of_every_key() {
        let source = "a\r\n    // option-only: begin\r\n    b\n    // option-only: end\n  c\r\n// amd-only: begin\nd\n// amd-only: end\n";
        assert_eq!(without_options(source), "a\r\n  c\r\n// amd-only: begin\nd\n// amd-only: end\n");
        assert_eq!(without_options("a\nb\n"), "a\nb\n");
        for &source in crate::all_sources() {
            let text = without_options(source);
            assert!(!text.contains("super::postfx") && !text.lines().any(|line| line.trim() == OPTION_BEGIN));
        }
    }

    /// The buffers with a format are found in `PSV0`, and nothing else is.
    #[test]
    fn the_buffers_declared_with_a_format_are_those_of_psv0() {
        use crate::native::{ResourceType, RootType, UsedResource};
        // (type, space, first register, last, kind) of each; kind 12 a structured buffer, 11 a raw one, 2 a texture.
        let part = |size: u32, resources: &[[u32; 5]]| {
            let mut words = vec![52];
            words.extend([0; 13]);
            words.push(resources.len() as u32);
            if !resources.is_empty() {
                words.push(size);
            }
            for r in resources {
                words.extend_from_slice(r);
                words.extend(std::iter::repeat_n(7, size as usize / 4 - 5));
            }
            words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect::<Vec<u8>>()
        };
        let resources = [
            [6, 1, 43, 43, 10],
            [6, 1, 45, 46, 10],
            [6, 1, 47, 47, 2],  // a texture
            [8, 1, 15, 15, 12], // structured
            [7, 0, 16, 16, 11], // raw
            [3, 0, 17, 17, 10], // read only
            [6, 0, 20, 20, 10], // with a format, and in another space without
            [8, 1, 20, 20, 12],
            [6, 0, 126, u32::MAX, 10],
        ];
        let typed: Vec<u32> = (0..128).filter(|r| typed_buffers(&part(24, &resources)) >> r & 1 == 1).collect();
        assert_eq!(typed, [43, 45, 46, 126, 127]);
        assert_eq!(typed_buffers(&part(32, &resources)), typed_buffers(&part(24, &resources)), "a later version");
        // Nothing to read, no kinds, cut short.
        assert_eq!((typed_buffers(&[]), typed_buffers(&part(24, &[])), typed_buffers(&part(24, &resources)[..100])), (0, 0, 0));

        let used = |kind, root, lower_bound, dwords| UsedResource {
            kind,
            root,
            table_offset_dwords: 0,
            lower_bound,
            stride: 4,
            dwords,
            user_data: 0,
            slot: 0,
        };
        let buffer = used(ResourceType::Uav, RootType::Table, 43, 4);
        assert!(!declared_typed(&buffer), "no program in hand");
        {
            let _program = enter_declared_registers(typed_buffers(&part(24, &resources)));
            assert!(declared_typed(&buffer));
            for other in [
                used(ResourceType::Uav, RootType::Table, 44, 4),
                used(ResourceType::Uav, RootType::Table, 43 + 128, 4),
                used(ResourceType::Uav, RootType::Table, 43, 8),
                used(ResourceType::Srv, RootType::Table, 43, 4),
                used(ResourceType::Uav, RootType::Descriptor, 43, 4),
            ] {
                assert!(!declared_typed(&other), "{other:?}");
            }
        }
        assert!(!declared_typed(&buffer), "the program is done with");
    }

    // option-only: end
    // option-only: begin
    /// The forms that take some programs only: on on a Radeon, the wide waves on an RX 9000 alone, and off on another
    /// maker's card, where no program's key says anything of them.
    #[test]
    fn the_forms_by_program_are_a_radeons_and_change_no_other_cards_keys() {
        if [&UPPER_LANES, &NEST_JOINS, &WHOLE_WAVES, &FAST_GRAPHICS].iter().any(|form| form.asked().is_some()) {
            return; // (a form's switch set where the tests run)
        }
        let on = |amd: bool, rx_9000: bool| {
            let was = (TEST_HOST_AMD.replace(Some(amd)), TEST_HOST_RX_9000.replace(Some(rx_9000)));
            let got = (forms_by_program().map(|f| f.1), keyed([7; 32], WHOLE_WAVE_PROGRAMS[0], None));
            (TEST_HOST_AMD.set(was.0), TEST_HOST_RX_9000.set(was.1));
            got
        };
        for rx_9000 in [false, true] {
            assert_eq!(on(false, rx_9000), ([false; 7], [7; 32]), "NVIDIA's");
        }
        assert_eq!(on(true, false).0, [true, true, false, false, false, false, false]);
        assert_eq!(on(true, true).0, [true, true, true, false, false, false, false], "the fast graphics only where they are asked for");
        assert_ne!(on(true, false).1, [7; 32], "code that does not decode goes through lanes, as far as the key goes");
        assert!(!nests_joins(NESTED_PROGRAM), "not on this thread's own host, no Radeon");
        // Which are on, not which there are, makes the key.
        let of = |a, b| keyed_with([7; 32], &[("A", a), ("B", b)]);
        assert_eq!(of(false, false), [7; 32]);
        let keys = [of(false, false), of(true, false), of(false, true), of(true, true)];
        assert!((0..4).all(|i| (0..i).all(|j| keys[i] != keys[j])));
    }

    /// An Intel card is given no ray without a place or a way. Of its programs those that trace have another key for it and no other has, and what is said
    /// of all of them is what it was. On NVIDIA's cards the form is off and no key another; a Radeon had it before, and says so as it did.
    #[test]
    fn an_intel_cards_sound_rays_are_in_the_keys_of_what_traces_alone() {
        if forms().iter().any(|f| f.asked().is_some()) {
            return; // (a form's switch set where the tests run)
        }
        let tracing: Vec<u64> = (0..).map_while(crate::emit::sites::program_hash).collect();
        assert_eq!(tracing.len(), 64);
        let others = [1, HISTOGRAMS, NESTED_PROGRAM, WHOLE_WAVE_PROGRAMS[1]];
        let on = |amd: bool, intel: bool| {
            (TEST_HOST_AMD.set(Some(amd)), TEST_HOST_INTEL.set(Some(intel)));
            // (Without a program at hand it may have a median, on an Intel card.)
            let as_it_was = keyed_with([7; 32], &[(MEDIAN_BITS.name(), MEDIAN_BITS.on())]);
            let another = |list: &[u64]| list.iter().filter(|&&hash| keyed([7; 32], hash, None) != as_it_was).count();
            let got = (RAY_SOUND.on(), intels_sound_rays(), key_state().contains("; LEONIDA_RAY_SOUND 1"), another(&tracing), another(&others));
            (TEST_HOST_AMD.set(None), TEST_HOST_INTEL.set(None));
            got
        };
        assert_eq!(on(false, true), (true, true, false, 64, 0), "Intel's");
        assert_eq!(on(false, false), (false, false, false, 0, 0), "NVIDIA's");
        // (No program at hand, and a Radeon's other forms take it that they may hold.)
        let radeons = on(true, false);
        assert_eq!((radeons.0, radeons.1, radeons.2), (true, false, true), "a Radeon's");
    }

    /// One program of an Intel card's adds together, and its key alone says so; on another maker's card none does.
    #[test]
    fn one_program_of_an_intel_card_joins_its_additions() {
        if JOINED_ADDITIONS.asked().is_some() || RAY_SOUND.asked().is_some() {
            return; // (a form's switch set where the tests run)
        }
        let others = [1, HISTOGRAMS, NESTED_PROGRAM, WHOLE_WAVE_PROGRAMS[1]];
        for (amd, intel) in [(false, true), (false, false), (true, false)] {
            (TEST_HOST_AMD.set(Some(amd)), TEST_HOST_INTEL.set(Some(intel)));
            let got = (joins_additions(BINNED_RAYS), others.into_iter().any(joins_additions));
            let keys = [BINNED_RAYS, 1].map(|hash| keyed([7; 32], hash, None));
            let said = key_state().contains(JOINED_ADDITIONS.name());
            (TEST_HOST_AMD.set(None), TEST_HOST_INTEL.set(None));
            assert_eq!(got, (intel, false), "AMD {amd}, Intel {intel}");
            assert_eq!(keys[0] != keys[1], intel);
            assert!(!said, "nothing is said of all of a card's programs");
        }
    }

    /// An Intel card's programs with a median of floats have a key of their own for it, its others and those of other makers' cards none.
    #[test]
    fn an_intel_cards_medians_are_in_the_keys_of_what_has_one_alone() {
        use crate::native::{ComputeIo, HwStage, NativeProgram, StageIo};
        if MEDIAN_BITS.asked().is_some() || HELPER_AT_ENTRY.asked().is_some() || UPPER_LANES.asked().is_some() {
            return; // (a form's switch set where the tests run)
        }
        // v_med3_f32 v0, v1, 0, 1.0; or a move in its place.
        let program = |words: &[u32]| NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 4,
            layout: Vec::new(),
            used: Vec::new(),
            io: StageIo::Cs(ComputeIo { rsrc2: 0, threads: [1; 3] }),
            code: words.iter().chain(&[0xBF81_0000]).flat_map(|w| w.to_le_bytes()).collect(),
        };
        let (median, none) = (program(&[0xD557_0000, 0x101 | 128 << 9 | 242 << 18]), program(&[0x7E00_0280]));
        assert!(takes_medians(&median) && !takes_medians(&none));
        for (amd, intel) in [(false, true), (false, false)] {
            (TEST_HOST_AMD.set(Some(amd)), TEST_HOST_INTEL.set(Some(intel)));
            let own = [&median, &none].map(|p| keyed([7; 32], 1, Some(p)) != [7; 32]);
            let said = key_state().contains(MEDIAN_BITS.name());
            (TEST_HOST_AMD.set(None), TEST_HOST_INTEL.set(None));
            assert_eq!((own, said), ([intel, false], false), "Intel {intel}");
        }
    }

    #[test]
    fn the_lists_by_program_name_each_once() {
        for list in [&WHOLE_WAVE_PROGRAMS[..], &OWN_ARITHMETIC] {
            let mut once = list.to_vec();
            once.sort_unstable();
            assert!(once.windows(2).all(|w| w[0] != w[1]));
        }
    }

    /// Of the programs that draw, all but those listed; none that computes.
    #[test]
    fn the_fast_graphics_leave_out_what_computes_and_the_cars_windows() {
        use crate::native::HwStage;
        assert!(draws_fast(HwStage::Ps, 1) && draws_fast(HwStage::Vs, 1) && draws_fast(HwStage::Ms, 1));
        assert!(!draws_fast(HwStage::Cs, 1));
        assert!(OWN_ARITHMETIC.iter().all(|&hash| !draws_fast(HwStage::Ps, hash)));
    }

    // option-only: end
    #[test]
    fn the_test_override_answers_for_the_host() {
        let was = host_amd();
        TEST_HOST_AMD.set(Some(!was));
        assert_eq!(host_amd(), !was);
        TEST_HOST_AMD.set(None);
        assert_eq!(host_amd(), was);
    }
}
