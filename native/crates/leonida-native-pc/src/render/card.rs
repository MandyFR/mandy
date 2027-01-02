//! The card this renderer draws with (`docs/PC_RENDER.md`, "The card"): which one, what it has to be able to do, its device.
//!
//! A console has one chip, and the game was built for it. A PC has any card or several, so what the game takes for granted is asked here, once and
//! before anything is made: a card that is not enough is named together with all it lacks.
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR};

use super::queues::Queue;
use super::{abilities, crash, crawl, cvv, driver_profile, ours, renewed, sampler_places, streamline};
use crate::d3d::err;

/// What this renderer cannot do without, as far as a device says it can.
#[derive(Clone, Copy, Debug, Default)]
struct Can {
    /// Shader models, 0x66 and so on; the tiers of the rest.
    model: i32,
    binding: i32,
    tiles: i32,
    mesh: i32,
    rays: i32,
    barriers: bool,
    in_place: bool,
    /// Where a pixel lies in its triangle. (Programs for cards that may lack it are made without: `leonida_native_pack::set_card`.)
    barycentrics: bool,
}

/// What the device says about one group of what it can; noughts if it does not know the group.
///
/// # Safety
/// `T` is the structure for `group`.
unsafe fn asked<T: Default>(device: &ID3D12Device, group: D3D12_FEATURE) -> T {
    let mut said = T::default();
    // SAFETY: the caller's: a structure of the size the query writes.
    let known = unsafe { device.CheckFeatureSupport(group, (&raw mut said).cast(), size_of::<T>() as u32) }.is_ok();
    if known { said } else { T::default() }
}

/// AMD's cards by their kind: what their driver is spared goes by that ([`radeon`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Radeon {
    /// The RX 6000 cards, and those inside a processor of that time; an ASRock BC-250 with them ([`is_bc_250`]).
    Rdna2,
    /// The RX 7000 cards, and those inside a processor that go with them ([`goes_with_rx_7000`]).
    Rdna3,
    /// Every other.
    Later,
}

/// Whether a card inside a processor counts as an RX 7000, by its number: the Radeon 740M to 780M, and those of the half step after, the 840M to 890M and
/// the 8000S. They have the same driver paths, and what is spared the RX 7000 cards there (origin: NOTICE.md). `LEONIDA_NATIVE_INSIDE_AS_RX7000=0`: no.
fn goes_with_rx_7000(device: u32, asked: Option<&str>) -> bool {
    asked.map(str::trim) != Some("0") && matches!(device, 0x15bf | 0x15c8 | 0x164f | 0x1900 | 0x1901 | 0x150e | 0x1586 | 0x1114 | 0x1902)
}

/// An ASRock BC-250, by a card's maker and number: RDNA 1 with instructions for rays (GFX1013), inside a processor. Linux alone has a driver for it, and
/// the usual one has no mesh shaders for it ([`refusal`]). It goes with the RX 6000 cards, the next to it that trace rays: what [`Radeon::Later`] gets was
/// found on RX 9000 cards. (Not tried on one.)
fn is_bc_250(vendor: u32, device: u32) -> bool {
    vendor == 0x1002 && matches!(device, 0x13fe | 0x143f)
}

impl Radeon {
    /// By a card's maker and number. (`leonida_native_pack`'s `is_rdna2` has the same numbers.)
    fn of(vendor: u32, device: u32) -> Option<Radeon> {
        (vendor == 0x1002).then_some(match device {
            0x7440..=0x749f | 0x73f0 => Radeon::Rdna3,
            _ if goes_with_rx_7000(device, std::env::var("LEONIDA_NATIVE_INSIDE_AS_RX7000").ok().as_deref()) => Radeon::Rdna3,
            0x73a0..=0x73ff | 0x7420..=0x743f | 0x163f | 0x1435 | 0x1681 | 0x164e | 0x13c0 | 0x1506 => Radeon::Rdna2,
            _ if is_bc_250(vendor, device) => Radeon::Rdna2,
            _ => Radeon::Later,
        })
    }
}

static RADEON: OnceLock<Option<Radeon>> = OnceLock::new();
static RX_9000: OnceLock<bool> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// In place of the renderer's card, for [`is_rx_9000`].
    pub(super) static TEST_RX_9000: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Navi 48 and Navi 44, by a card's maker and number.
fn of_rx_9000(vendor: u32, device: u32) -> bool {
    vendor == 0x1002 && matches!(device, 0x7550..=0x755f | 0x7590..=0x759f)
}

/// Whether the renderer's card is a Radeon RX 9000 with AMD's own driver: not under Wine. (No until there is one.)
pub(super) fn is_rx_9000() -> bool {
    #[cfg(test)]
    if let Some(is) = TEST_RX_9000.get() {
        return is;
    }
    RX_9000.get().copied().unwrap_or(false)
}

/// Intel's cards by their kind, told apart as the classic renderer does (`leonida-gpu`, `arc.rs`): what their driver is spared goes by that ([`intel`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intel {
    /// The Arc A series, and the graphics of a Core Ultra 100 or 200H on the same driver.
    First,
    /// The Arc B series, and the graphics of a Core Ultra 200V.
    Second,
    /// Every other: numbers nobody here knows.
    Other,
}

impl Intel {
    /// By a card's maker and number.
    fn of(vendor: u32, device: u32) -> Option<Intel> {
        (vendor == 0x8086).then_some(match device & 0xff00 {
            0x5600 | 0x7d00 => Intel::First,
            0xe200 | 0x6400 => Intel::Second,
            _ => Intel::Other,
        })
    }

    /// Whether it gets what only costs time on the first kind, which ran without.
    pub(super) fn careful(self) -> bool {
        self != Intel::First
    }

    /// For what was seen on the B series alone.
    pub(super) fn second(self) -> bool {
        self == Intel::Second
    }

    /// For what every kind gets.
    pub(super) fn any(self) -> bool {
        true
    }
}

static INTEL: OnceLock<Option<Intel>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// What [`radeon`] says on this thread (tests).
    pub(super) static TEST_RADEON: std::cell::Cell<Option<Radeon>> = const { std::cell::Cell::new(None) };
    /// The same for [`intel`].
    pub(super) static TEST_INTEL: std::cell::Cell<Option<Intel>> = const { std::cell::Cell::new(None) };
}

/// Which of AMD's cards the renderer's is, if it is one. (Nobody's until there is one.)
pub(super) fn radeon() -> Option<Radeon> {
    #[cfg(test)]
    if let Some(kind) = TEST_RADEON.get() {
        return Some(kind);
    }
    RADEON.get().copied().flatten()
}

/// Which of Intel's cards the renderer's is, if it is one with Intel's own driver: not under Wine. (Nobody's until there is one.)
pub(super) fn intel() -> Option<Intel> {
    #[cfg(test)]
    if let Some(kind) = TEST_INTEL.get() {
        return Some(kind);
    }
    INTEL.get().copied().flatten()
}

/// Whether the renderer's card is one of Intel's, whoever's driver it has.
pub(super) fn intels() -> bool {
    intel().is_some() || super::figures::card_ids().is_some_and(|(vendor, ..)| vendor == 0x8086)
}

/// Whether the renderer's card is one of AMD's with AMD's own driver: not under Wine. (For [`copy_barriers`] this alone says so.)
pub(super) fn radeon_under_windows() -> bool {
    radeon().is_some() && !crate::panels::on_wine()
}

/// Whether lists for a queue that only copies have barriers in them: the files' textures ([`super::files_card`]), and what the processor writes where that goes by
/// copies ([`super::carry`]). Not with AMD's own driver: a global one on such a queue stopped the card (`0x887A0006`) in the classic renderer. Nor with
/// Intel's: in five of eight reports of a lost Arc card a copy of a texture was begun and not finished, in one of them with no other list begun, and in none
/// of sixteen of other makers' cards. (It is not why all of them were lost: one of those cards, an Arc B580, ran without
/// and was lost as before, with all copies finished and a list of the game's begun.) What has to be behind something else is in a list handed in after that one's then:
/// Direct3D has all of the first be done and seen before the second begins. `LEONIDA_COPY_QUEUE_BARRIER`, the classic renderer's switch, says otherwise on
/// any card.
pub(super) fn copy_barriers() -> bool {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    let spared = radeon_under_windows() || intel().is_some();
    copy_barriers_for(ASKED.get_or_init(|| std::env::var("LEONIDA_COPY_QUEUE_BARRIER").ok()).as_deref(), spared)
}

/// [`copy_barriers`] with the switch saying `asked`, with a driver that is `spared` them or not.
fn copy_barriers_for(asked: Option<&str>, spared: bool) -> bool {
    match asked.map(|word| word.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => !spared,
    }
}

/// Memory of commands of our own that the card is through with (an allocator and its list): it goes, or stays until the game ends. `LEONIDA_KEEP_COMMAND_MEMORY`,
/// the classic renderer's switch, by itself on with Intel's cards: an Arc B580 stopped, reading its driver's own memory, once an allocator other lists
/// had followed was released. (Those of the frames' lists are kept on every card: [`super::submit`].)
pub(super) fn through_with<T>(commands: T) {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    if for_intel(ASKED.get_or_init(|| std::env::var("LEONIDA_KEEP_COMMAND_MEMORY").ok()).as_deref(), Intel::any) {
        std::mem::forget(commands);
    }
}

/// Whether something Intel's driver is spared is on: what its switch says (`asked`: `0` or `off`, `1` or `on`), else what `usual` says of the
/// renderer's card. Never by itself with another maker's.
pub(super) fn for_intel(asked: Option<&str>, usual: fn(Intel) -> bool) -> bool {
    match asked.map(str::trim) {
        Some("0" | "off") => false,
        Some("1" | "on") => true,
        _ => intel().is_some_and(usual),
    }
}

/// How it stands with something that is on by itself with every card but Intel's, where nobody has tried it yet.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Untried {
    On,
    /// The switch says so.
    Off,
    /// It is one of Intel's cards, and the switch says nothing.
    LeftOut,
}

/// What the switch says (`asked`), else what the renderer's card does.
fn untried(asked: Option<&str>) -> Untried {
    match [intel().is_some(), false].map(|spared| copy_barriers_for(asked, spared)) {
        [true, _] => Untried::On,
        [false, true] => Untried::LeftOut,
        [false, false] => Untried::Off,
    }
}

/// For the log.
fn left_out(switch: &str, what: &str) -> String {
    format!("PC renderer: {what} is left out: it has not been tried on one of Intel's cards yet ({switch}=1 puts it in)")
}

/// Whether something new is on that no card of Intel's has run yet: what `switch` says, else with every card but one of theirs with their own driver. There the
/// log has it that `what` is left out. Arc cards were lost within seconds with rays on, and whatever is new would be one more thing that it could be: each of
/// these comes back once such a card has held without it. (Ask once: it is said each time.)
pub(super) fn untried_on_intels(switch: &str, what: &str) -> bool {
    let how = untried(std::env::var(switch).ok().as_deref());
    if how == Untried::LeftOut {
        tracing::info!("{}", left_out(switch, what));
    }
    how == Untried::On
}

impl Can {
    fn of(device: &ID3D12Device, vendor: u32) -> Can {
        // (This one says how much of what it is asked for there is.)
        let mut model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
        // SAFETY: plain queries, each with the structure it is for.
        unsafe {
            let known = device.CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, (&raw mut model).cast(), size_of_val(&model) as u32).is_ok();
            let plain: D3D12_FEATURE_DATA_D3D12_OPTIONS = asked(device, D3D12_FEATURE_D3D12_OPTIONS);
            Can {
                model: if known { model.HighestShaderModel.0 } else { 0 },
                binding: plain.ResourceBindingTier.0,
                tiles: plain.TiledResourcesTier.0,
                mesh: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>(device, D3D12_FEATURE_D3D12_OPTIONS7).MeshShaderTier.0,
                rays: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>(device, D3D12_FEATURE_D3D12_OPTIONS5).RaytracingTier.0,
                barriers: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>(device, D3D12_FEATURE_D3D12_OPTIONS12).EnhancedBarriersSupported.as_bool(),
                in_place: cvv::there(device, vendor),
                barycentrics: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS3>(device, D3D12_FEATURE_D3D12_OPTIONS3).BarycentricsSupported.as_bool(),
            }
        }
    }

    fn lacks(&self) -> Vec<&'static str> {
        [
            (self.model >= D3D_SHADER_MODEL_6_6.0, "programs of shader model 6.6"),
            (self.binding >= D3D12_RESOURCE_BINDING_TIER_3.0, "room for a million views at once (resource binding tier 3)"),
            (self.tiles >= D3D12_TILED_RESOURCES_TIER_2.0, "memory filled in piece by piece (tiled resources tier 2)"),
            (self.mesh >= D3D12_MESH_SHADER_TIER_1.0, "mesh shaders"),
            (self.barriers, "enhanced barriers"),
        ]
        .into_iter()
        .filter(|(can, _)| !can)
        .map(|(_, what)| what)
        .collect()
    }

    /// What a BC-250 lacks beside that. Its programs ask for barycentrics as those of all of AMD's cards do, and by them the driver it needs is known from
    /// one that only seems to have mesh shaders: vkd3d-proton says so of any with `VKD3D_FEATURE_LEVEL=12_2`, and nothing of these.
    fn lacks_as_a_bc_250(&self) -> Option<&'static str> {
        (!self.barycentrics).then_some("where a pixel lies in its triangle (barycentrics)")
    }
}

/// What is said of the card `name` with what it `lacks`. The player of a BC-250 is told which driver has it, for a newer one of Mesa's own does not (by Mesa's
/// source, main of 30 December 2026).
fn refusal(name: &str, bc_250: bool, lacks: &[&str]) -> String {
    let driver = if bc_250 {
        " (an ASRock BC-250 needs a Vulkan driver changed for it, a RADV with DirectMesh: Mesa's own RADV had no mesh shaders and no barycentrics for this \
         chip in December 2026. On Linux Mandy's launcher installs that driver from PC Setup, and nobody of the project has tried the game on this board)"
    } else {
        ""
    };
    format!("{name} does not have {}{driver}", lacks.join(", "))
}

/// Whether the device is there, in words for the log: who failed first is told by it, for behind a card that is gone every call fails.
pub(super) fn standing(device: &ID3D12Device) -> String {
    // SAFETY: a plain query.
    unsafe { device.GetDeviceRemovedReason() }.map_or_else(|why| format!("gone ({:#010x})", why.code().0), |()| "there".to_owned())
}

/// How much of ray tracing a device has (`D3D12_RAYTRACING_TIER_…`): from 1.1 on ordinary programs trace, from 1.0 on it builds structures.
pub(super) fn rays_of(device: &ID3D12Device) -> i32 {
    // SAFETY: a plain query with the structure it is for.
    unsafe { asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>(device, D3D12_FEATURE_D3D12_OPTIONS5) }.RaytracingTier.0
}

/// The card runs programs that trace rays. (`true` while there is none.)
pub(super) fn traces() -> bool {
    static TRACES: OnceLock<bool> = OnceLock::new();
    get().is_none_or(|c| *TRACES.get_or_init(|| rays_of(&c.device) >= D3D12_RAYTRACING_TIER_1_1.0))
}

/// The card has no memory but the PC's: it is one inside a processor. (`false` while there is none.)
pub(super) fn shares_memory() -> bool {
    get().is_some_and(|c| c.shares)
}

/// Whether its memory is the PC's.
fn is_inside_the_processor(device: &ID3D12Device) -> bool {
    // SAFETY: a plain query with the structure it is for.
    unsafe { asked::<D3D12_FEATURE_DATA_ARCHITECTURE>(device, D3D12_FEATURE_ARCHITECTURE) }.UMA.as_bool()
}

/// The memory of a card with `own` bytes. One that `shares` the PC's has a corner of it by name (128 MiB on Intel's, often 512 on AMD's), and may use the
/// `half` of what is left that Windows lets every card have: with the corner a third of it counts, for the game needs the rest. (By the corner alone the
/// game aimed for 43 MiB of textures. That both count: origin: NOTICE.md)
fn memory_for(own: u64, half: u64, shares: bool) -> u64 {
    if shares { own + half / 3 * 2 } else { own }
}

/// The card's device and the queue for graphics, once [`make`] has made them, and the bytes of memory it has.
pub(super) struct Card {
    pub(super) device: ID3D12Device,
    pub(super) graphics: Queue,
    pub(super) memory: u64,
    /// That is the PC's own ([`shares_memory`]).
    shares: bool,
    /// (Kept, so that the samplers keep their places.)
    _samplers: sampler_places::Taken,
}

static CARD: OnceLock<Card> = OnceLock::new();

pub(super) fn get() -> Option<&'static Card> {
    CARD.get()
}

/// What this process has of the card's own memory, and how much it may have: what Windows gives it (beyond that, some of it is put
/// away elsewhere), or less if the player says so ([`super::limit`]).
pub(super) fn memory_used() -> Option<[u64; 2]> {
    memory_of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL).map(|[used, room]| [used, super::limit::of(room)])
}

/// What Windows gives us of the card's memory. Nothing at all is no answer: taken for one, the card would count as overfull for good, and
/// everything would go beside it. (origin: NOTICE.md)
pub(super) fn given(room: u64) -> Option<u64> {
    (room != 0).then(|| pretended(room))
}

/// Tests: as if Windows gave us no more of the card's memory than so much (`LEONIDA_NATIVE_PRETEND_BUDGET_MB`), as on a smaller card.
fn pretended(room: u64) -> u64 {
    static MOST: OnceLock<u64> = OnceLock::new();
    room.min(*MOST.get_or_init(|| {
        std::env::var("LEONIDA_NATIVE_PRETEND_BUDGET_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&mb| mb > 0).map_or(u64::MAX, |mb| mb << 20)
    }))
}

/// So much of what Windows gives us is left free, or the card's memory is short.
const SHORT: u64 = 768 << 20;
/// And so much more until it is not any longer: what goes back at once, or beside the card, would else come and go from frame to frame.
/// (origin: NOTICE.md)
const NOT_SHORT: u64 = SHORT + (256 << 20);
static IS_SHORT: AtomicBool = AtomicBool::new(false);
/// With less than this left there is no room even for what is about to be wanted.
const FULL: u64 = 256 << 20;
static IS_FULL: AtomicBool = AtomicBool::new(false);
/// What Windows gave us of the card's memory when it was last asked (0: it was not, or does not say).
static ROOM: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// What [`short`] and [`room`] say to a test, on its thread alone.
    pub(super) static TEST_SHORT: std::cell::Cell<Option<(bool, u64)>> = const { std::cell::Cell::new(None) };
}

/// A frame ended: whether the card's memory is short is looked at anew.
pub(super) fn look() {
    let there = memory_used();
    ROOM.store(there.map_or(0, |[_, room]| room), Relaxed);
    IS_SHORT.store(there.is_some_and(|[used, room]| is_short(IS_SHORT.load(Relaxed), used, room)), Relaxed);
    IS_FULL.store(there.is_some_and(|[used, room]| is_full(used, room)), Relaxed);
}

fn is_full(used: u64, room: u64) -> bool {
    used + FULL > room
}

fn is_short(was: bool, used: u64, room: u64) -> bool {
    used + if was { NOT_SHORT } else { SHORT } > room
}

/// How much of the card's memory Windows gives us, if it says so.
pub(super) fn room() -> Option<u64> {
    #[cfg(test)]
    if let Some((_, room)) = TEST_SHORT.get() {
        return Some(room);
    }
    Some(ROOM.load(Relaxed)).filter(|&room| room != 0)
}

/// Whether that is little: no memory is kept in reserve there that something else could have.
pub(super) fn small() -> bool {
    room().is_some_and(|room| room <= 10 << 30)
}

/// Whether the card's memory is short: what is only kept for the next one who might want it goes back at once then.
pub(super) fn short() -> bool {
    #[cfg(test)]
    if let Some((short, _)) = TEST_SHORT.get() {
        return short;
    }
    IS_SHORT.load(Relaxed)
}

/// Whether empty heaps for buffers are too much to keep. A card with little memory gives them back as soon as it is [`short`]. One with more has all its
/// buffers on it however short it is, and it is the textures of a street that is being loaded that make it short: the frames that need heaps then make
/// them all the same, some milliseconds for each, while everybody waits (44.6 ms in one frame of an RTX 5070). It keeps them until it is all but full.
/// (origin: NOTICE.md)
pub(super) fn no_stock() -> bool {
    #[cfg(test)]
    if let Some((short, _)) = TEST_SHORT.get() {
        return short;
    }
    no_stock_with(small(), short(), IS_FULL.load(Relaxed))
}

fn no_stock_with(small: bool, short: bool, full: bool) -> bool {
    if small { short } else { full }
}

/// What is kept for so long with nothing in it is not wanted any more.
const KEPT: Duration = Duration::from_secs(5);

/// Whether memory nothing has been in since then goes back to the card. (By the clock and not by frames alone: those are longest when there is not
/// enough memory.)
pub(super) fn is_done_with(since: Instant) -> bool {
    short() || since.elapsed() >= KEPT
}

/// This memory of the card's is to stay there when there is not enough for everybody. Windows puts away what counts least, and what it put away lies
/// in ordinary memory then, which the card reads fifty times slower, long after there is room again. By itself it holds textures that are drawn to
/// above all the rest; what a frame cannot do without comes to them or above them (`above`), and the textures of the files are the first to go.
pub(super) fn stays(device: &ID3D12Device, heap: &impl Interface, above: bool) {
    let how = if above { D3D12_RESIDENCY_PRIORITY_MAXIMUM } else { D3D12_RESIDENCY_PRIORITY_HIGH };
    // SAFETY: a live heap, or something with memory of its own; both lists live for the call. (If it fails the heap counts as others do.)
    let _ = unsafe { device.cast::<ID3D12Device1>().and_then(|d| d.SetResidencyPriority(1, &heap.cast().ok(), &how)) };
}

/// Cards with so much memory have the files' textures go first. (One of 8 GB says a little less than that. On those of 6 Windows has been seen to find too
/// little to put away where drawn textures count above all the rest, and this would take more of the same.)
const GOES_FIRST_FROM: u64 = 7 << 30;

fn files_go_first(asked: Option<&str>, own: u64, shares: bool, wine: bool) -> bool {
    match asked.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => !wine && !shares && own >= GOES_FIRST_FROM,
    }
}

/// This memory holds textures of the files: it counts a step less than what is left as Windows has it. Beside it lies what a frame needs as well and nobody
/// here ranks: what DLSS, frame generation and the driver make for themselves, and textures that are written by shaders alone. Level with the files' textures
/// Windows takes either. (Origin: NOTICE.md.) `LEONIDA_NATIVE_FILES_GO_FIRST=0`: they are level; `1`: not with any card.
pub(super) fn goes_first(device: &ID3D12Device, heap: &ID3D12Heap) {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| {
        let asked = std::env::var("LEONIDA_NATIVE_FILES_GO_FIRST").ok();
        get().is_some_and(|card| files_go_first(asked.as_deref(), card.memory, card.shares, crate::panels::on_wine()))
    });
    if on {
        // SAFETY: a live heap; both lists live for the call. (If it fails the heap counts as others do.)
        let _ = unsafe { device.cast::<ID3D12Device1>().and_then(|d| d.SetResidencyPriority(1, &heap.cast().ok(), &D3D12_RESIDENCY_PRIORITY_LOW)) };
    }
}

/// The bytes in the card's memory, how many there is room for, and how many lie beside it: ordinary memory the card reads, slowly. Some are there on
/// purpose, and what was put away for want of room comes on top.
pub(super) fn memory() -> Option<[u64; 3]> {
    let ([used, room], [beside, _]) = (memory_used()?, memory_of(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?);
    Some([used, room, beside])
}

/// The same in a few words, for the log.
pub(super) fn memory_line([used, room, beside]: [u64; 3]) -> String {
    format!("{} of {} MiB on the card, {} beside it{}", used >> 20, room >> 20, beside >> 20, more_of_the_pcs(super::strayed::bytes()))
}

/// What more of the PC's memory we have for the card than has a name beside it, in a few words, if that is worth one.
pub(super) fn more_of_the_pcs(strayed: u64) -> String {
    if strayed < super::strayed::WORTH_A_WORD { String::new() } else { format!(" (and {} MiB more of the PC's: {})", strayed >> 20, super::strayed::WHAT) }
}

/// The card as Windows' list has it.
fn adapter() -> Option<&'static IDXGIAdapter3> {
    static ADAPTER: OnceLock<Option<IDXGIAdapter3>> = OnceLock::new();
    let device = &get()?.device;
    // SAFETY: plain creations and questions.
    let adapter = ADAPTER.get_or_init(|| unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        factory.EnumAdapterByLuid(device.GetAdapterLuid()).ok()
    });
    adapter.as_ref()
}

fn asked_of(kind: DXGI_MEMORY_SEGMENT_GROUP) -> Option<DXGI_QUERY_VIDEO_MEMORY_INFO> {
    let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: a plain question.
    unsafe { adapter()?.QueryVideoMemoryInfo(0, kind, &mut said) }.ok()?;
    Some(said)
}

/// The budget of the card's own memory, what Windows would reserve of it for this process, and what it holds for it already.
pub(super) fn reservable() -> Option<[u64; 3]> {
    asked_of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL).map(|said| [said.Budget, said.AvailableForReservation, said.CurrentReservation])
}

/// So much of it is this process's ([`super::reserve`]).
pub(super) fn reserve(bytes: u64) -> Result<(), String> {
    let adapter = adapter().ok_or("no card")?;
    // SAFETY: a live adapter, its one node.
    unsafe { adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, bytes) }.map_err(|e| e.to_string())
}

/// What this process has of one kind of memory, and what Windows gives it.
fn memory_of(kind: DXGI_MEMORY_SEGMENT_GROUP) -> Option<[u64; 2]> {
    let said = asked_of(kind)?;
    let room = if kind == DXGI_MEMORY_SEGMENT_GROUP_LOCAL { given(said.Budget)? } else { said.Budget };
    Some([said.CurrentUsage, room])
}

/// At which places a card can be made to stop what it does, for Windows.
fn stops_at(graphics: i32, compute: i32) -> String {
    let place = |kind: i32, [one, two, three]: [&str; 3]| match kind {
        0 => "between lists alone".to_owned(),
        1 => format!("between {one}"),
        2 => format!("between {two}"),
        3 => format!("between {three}"),
        4 => "anywhere in a program".to_owned(),
        n => format!("at places of kind {n}"),
    };
    let graphics = place(graphics, ["primitives", "triangles", "pixels"]);
    format!("Windows can stop it {graphics} for graphics, {} for dispatches", place(compute, ["dispatches", "groups", "threads"]))
}

/// The same of the renderer's own. (Windows takes away a card that neither finishes its work nor stops it for a moment. One that stops in the middle of a program
/// may stand in it for as long as the game does.)
static STOPS: OnceLock<String> = OnceLock::new();

/// See [`STOPS`]: asked once, at the start, and told again of a game that stands still.
pub(super) fn where_it_stops() -> &'static str {
    STOPS.get().map_or("", String::as_str)
}

fn stops(device: &ID3D12Device) -> String {
    // SAFETY: plain creations and questions.
    let said = unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0));
        factory.and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter2>(device.GetAdapterLuid())?.GetDesc2())
    };
    said.map_or_else(|_| String::new(), |d| format!("; {}", stops_at(d.GraphicsPreemptionGranularity.0, d.ComputePreemptionGranularity.0)))
}

/// The cards of this PC, the one Windows (or the player, in its settings) wants for a game first.
fn cards() -> Result<Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>, String> {
    // SAFETY: plain creations and queries.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(err("the list of graphics cards"))?;
        let all = (0..).map_while(|i| factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok());
        Ok(all
            .filter_map(|card| card.GetDesc1().ok().map(|said| (card, said)))
            // (Windows lists a program that draws on the processor among them.)
            .filter(|(_, said)| said.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .collect())
    }
}

/// The card the player chose, by its number among [`listed`]; nought: none.
static CHOSEN: AtomicUsize = AtomicUsize::new(0);
/// The same for another process that is to use the same one.
pub(super) const CHOSEN_BY: &str = "LEONIDA_NATIVE_ADAPTER";

pub(super) fn choose(which: Option<usize>) {
    CHOSEN.store(which.unwrap_or(0), Relaxed);
}

/// What another process is told of it.
pub(super) fn chosen() -> Option<String> {
    Some(CHOSEN.load(Relaxed)).filter(|&n| n > 0).map(|n| format!("#{n}"))
}

/// Of cards with these names and this much memory, the places of those a player can choose: each name once, and none that has next to nothing of its
/// own while another has. (origin: NOTICE.md)
fn listed(cards: &[(String, u64)]) -> Vec<usize> {
    const ENOUGH: u64 = 2 << 30;
    let first = |i: usize| cards[..i].iter().all(|(name, _)| *name != cards[i].0);
    let large: Vec<_> = (0..cards.len()).filter(|&i| cards[i].1 >= ENOUGH && first(i)).collect();
    if large.is_empty() { (0..cards.len()).filter(|&i| first(i)).collect() } else { large }
}

fn named(cards: &[(IDXGIAdapter1, DXGI_ADAPTER_DESC1)]) -> Vec<(String, u64)> {
    cards.iter().map(|(_, said)| (name_of(said), said.DedicatedVideoMemory as u64)).collect()
}

fn name_of(said: &DXGI_ADAPTER_DESC1) -> String {
    String::from_utf16_lossy(&said.Description).trim_end_matches('\0').to_owned()
}

pub(super) fn names() -> Vec<String> {
    let all = cards().map(|cards| named(&cards)).unwrap_or_default();
    listed(&all).into_iter().map(|i| all[i].0.clone()).collect()
}

/// The cards in the order they are tried: the chosen one first.
fn in_turn() -> Result<Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>, String> {
    let mut all = cards()?;
    // (The process that compiles has no settings: it is told.)
    let told = || std::env::var(CHOSEN_BY).ok()?.trim().trim_start_matches('#').parse().ok();
    let which = Some(CHOSEN.load(Relaxed)).filter(|&n| n > 0).or_else(told);
    if let Some(which) = which {
        let place = which.checked_sub(1).and_then(|n| listed(&named(&all)).get(n).copied());
        match place {
            Some(i) => all[..=i].rotate_right(1),
            None => tracing::warn!("PC renderer: there is no card #{which} on this PC: Windows' choice draws"),
        }
    }
    Ok(all)
}

/// If the card that comes first is one of AMD's: its name and its driver's version, in bytes, before there is a device.
pub(super) fn amd_comes_first() -> Option<Vec<u8>> {
    let (card, said) = in_turn().ok()?.into_iter().next()?;
    // SAFETY: a plain query.
    let driver = unsafe { card.CheckInterfaceSupport(&IDXGIDevice::IID) }.unwrap_or(0);
    named_early(&said, driver, |vendor| programs_go_by(vendor, false))
}

/// The same of a card with this description. Whose it is goes to `say` first: what it is for has the names of the programs of ours that run on it.
fn named_early(said: &DXGI_ADAPTER_DESC1, driver: i64, say: impl FnOnce(u32)) -> Option<Vec<u8>> {
    Radeon::of(said.VendorId, said.DeviceId)?;
    say(said.VendorId);
    let words = [said.VendorId, said.DeviceId, said.SubSysId, said.Revision].map(u32::to_le_bytes).concat();
    Some([words, driver.to_le_bytes().to_vec()].concat())
}

/// Says whose card it is to all that have programs of ours for some cards alone. Before the first of those is asked for, or named.
fn programs_go_by(vendor: u32, rtx50: bool) {
    let wine = crate::panels::on_wine();
    renewed::drawn_with(vendor, wine);
    super::shorter::drawn_with(vendor, rtx50);
    super::packed::drawn_with(vendor, wine);
    super::woven::drawn_with(vendor, wine);
}

/// What is to watch over the device has to be there before it: the debug layer (`LEONIDA_NATIVE_D3D12_DEBUG`) and the record of what the card was at when
/// it stopped (`LEONIDA_NATIVE_D3D12_DRED`, [`crash`]). Both cost speed.
fn watched() {
    // SAFETY: plain calls, before there is a device.
    unsafe {
        if std::env::var_os("LEONIDA_NATIVE_D3D12_DEBUG").is_some() {
            let mut layer: Option<ID3D12Debug> = None;
            match D3D12GetDebugInterface(&mut layer) {
                Ok(()) => layer.iter().for_each(|l| l.EnableDebugLayer()),
                Err(e) => tracing::warn!(error = %e, "PC renderer: there is no debug layer of Direct3D on this PC (LEONIDA_NATIVE_D3D12_DEBUG)"),
            }
        }
        if crash::watched() {
            let mut record: Option<ID3D12DeviceRemovedExtendedDataSettings> = None;
            match D3D12GetDebugInterface(&mut record) {
                Ok(()) => record.iter().for_each(|r| {
                    if crash::on() {
                        r.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
                    }
                    r.SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
                    tracing::info!("PC renderer: Windows writes down what the card does, for a crash of it (LEONIDA_NATIVE_D3D12_DRED)");
                }),
                Err(e) => tracing::warn!(error = %e, "PC renderer: there is no record of what the card does (LEONIDA_NATIVE_D3D12_DRED)"),
            }
        }
    }
}

/// A message of the debug layer's without its numbers: one says the same of many objects.
fn kind(text: &str) -> String {
    let number = |word: &str| word.starts_with("0x") || word.bytes().all(|c| c.is_ascii_digit());
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !number(word)).collect::<Vec<_>>().join(" ")
}

/// What the debug layer says goes into the log: what it says of many objects for the first two of them, and so many different things at the most.
fn hear(device: &ID3D12Device) {
    const TIMES: usize = 2;
    const KINDS: usize = 500;
    unsafe extern "system" fn said(_: D3D12_MESSAGE_CATEGORY, severity: D3D12_MESSAGE_SEVERITY, id: D3D12_MESSAGE_ID, text: PCSTR, _: *mut c_void) {
        static HEARD: Mutex<BTreeMap<(i32, String), usize>> = Mutex::new(BTreeMap::new());
        if severity.0 > D3D12_MESSAGE_SEVERITY_WARNING.0 {
            return;
        }
        // SAFETY: the layer's text, there until this returns.
        let text = unsafe { text.to_string() }.unwrap_or_default();
        let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
        let kinds = heard.len();
        let times = heard.entry((id.0, kind(&text))).or_default();
        *times += 1;
        if *times <= TIMES && kinds < KINDS {
            drop(heard);
            // (It also has something to say while a thread goes, which can write no log any more.)
            let _ = std::panic::catch_unwind(|| tracing::warn!("PC renderer: Direct3D's debug layer ({}): {text}", id.0));
        }
    }
    if std::env::var_os("LEONIDA_NATIVE_D3D12_DEBUG").is_some()
        && let Ok(messages) = device.cast::<ID3D12InfoQueue1>()
    {
        let mut kept = 0;
        // SAFETY: a function that is always there.
        let heard = unsafe { messages.RegisterMessageCallback(Some(said), D3D12_MESSAGE_CALLBACK_FLAG_NONE, std::ptr::null_mut(), &mut kept) };
        tracing::info!("PC renderer: Direct3D's debug layer watches{}", if heard.is_ok() { "; what it says stands here" } else { "" });
    }
}

/// `D3D12_ERROR_INVALID_REDIST`: the runtime that the program names is not where it says.
const NO_RUNTIME: i32 = 0x887E_0003_u32 as i32;

fn device_of(card: &IDXGIAdapter1) -> Result<ID3D12Device, String> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a plain creation.
    unsafe { D3D12CreateDevice(card, D3D_FEATURE_LEVEL_12_0, &mut device) }.map_err(|e| {
        let why = err("no Direct3D 12 device")(e.clone());
        // (The program names the runtime it wants: `system::program`.)
        if e.code().0 == NO_RUNTIME { format!("{why} (the folder D3D12 with Microsoft's D3D12Core.dll belongs beside the program)") } else { why }
    })?;
    device.ok_or_else(|| "no Direct3D 12 device".into())
}

/// A card that can do all it takes, asked before anything is made for it.
pub struct Enough {
    pub name: String,
    pub memory: u64,
    /// Whose programs it runs, in one word: `nvidia-32`, `amd-64-rdna2`, `intel-32`, and with `-without-rays` behind it for one that traces none.
    pub kind: String,
    /// The processor writes its memory in place (Resizable BAR).
    pub in_place: bool,
    /// The cards that came before it, the chosen one among them, each with what it lacks.
    pub passed: Vec<String>,
}

/// The version of the card's driver, as Windows has it.
fn driver_of(card: &IDXGIAdapter1) -> Option<u64> {
    // SAFETY: a plain query.
    unsafe { card.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok().map(|v| v as u64)
}

/// The card this renderer would draw with, or what each of this PC's lacks. Nothing stays of the devices it asks. `say` is told what each that is asked can
/// do, before it is judged: one that is not enough lacks more than it is refused for, as a rule.
pub fn enough(say: impl Fn(&str)) -> Result<Enough, String> {
    cvv::ask_windows();
    let mut refused = Vec::new();
    for (card, said) in in_turn()? {
        let name = name_of(&said);
        let device = match device_of(&card) {
            Ok(device) => device,
            Err(why) => {
                refused.push(format!("{name}: {why}"));
                continue;
            }
        };
        say(&format!("{name}: {}", abilities::line_of(&device, driver_of(&card))));
        let can = Can::of(&device, said.VendorId);
        let bc_250 = is_bc_250(said.VendorId, said.DeviceId);
        let mut lacks = can.lacks();
        lacks.extend(can.lacks_as_a_bc_250().filter(|_| bc_250));
        if lacks.is_empty() {
            // SAFETY: a plain query with the structure it is for.
            let lanes = unsafe { asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS1>(&device, D3D12_FEATURE_D3D12_OPTIONS1) }.WaveLaneCountMax;
            let kind = can.kind([said.VendorId, said.DeviceId], lanes, leaves_barycentrics_out(), crate::panels::on_wine());
            let memory = memory_for(said.DedicatedVideoMemory as u64, said.SharedSystemMemory as u64, is_inside_the_processor(&device));
            return Ok(Enough { name, memory, kind, in_place: can.in_place, passed: refused });
        }
        refused.push(refusal(&name, bc_250, &lacks));
    }
    Err(if refused.is_empty() { "this PC has no graphics card".into() } else { refused.join("; ") })
}

impl Can {
    /// The word for the programs of a card of this maker and number that can do this. `left_out`: it is to do without barycentrics ([`leaves_barycentrics_out`]).
    fn kind(&self, [vendor, device]: [u32; 2], lanes: u32, left_out: bool, wine: bool) -> String {
        kind_of(vendor, device, lanes, self.rays >= D3D12_RAYTRACING_TIER_1_1.0, self.barycentrics && !left_out, wine)
    }
}

/// Whether a card is taken to have barycentrics, which `there` says of it. `LEONIDA_NATIVE_BARYCENTRICS=0` (`asked`): none has, and one that does gets
/// the programs made for those without, to see there what they draw. One without gets no others whatever is asked: it refuses them.
fn takes_barycentrics(there: bool, asked: Option<&str>) -> bool {
    there && asked.map(str::trim) != Some("0")
}

/// Whether [`takes_barycentrics`]'s switch leaves them out.
pub(super) fn leaves_barycentrics_out() -> bool {
    static OUT: OnceLock<bool> = OnceLock::new();
    *OUT.get_or_init(|| !takes_barycentrics(true, std::env::var("LEONIDA_NATIVE_BARYCENTRICS").ok().as_deref()))
}

/// The word `make-pack --card` takes (`leonida_native_pack::Card` reads it). Under Wine (`wine`) another compiler than the maker's takes the programs.
fn kind_of(vendor: u32, device: u32, lanes: u32, rays: bool, barycentrics: bool, wine: bool) -> String {
    let maker = match vendor {
        driver_profile::NVIDIA => "nvidia",
        0x1002 => "amd",
        _ if !wine && Intel::of(vendor, device).is_some() => "intel",
        _ => "other",
    };
    let care = match Radeon::of(vendor, device) {
        Some(Radeon::Rdna2) => "-rdna2",
        Some(Radeon::Rdna3) if !wine => "-rdna3",
        Some(_) => "-later",
        None => "",
    };
    let weights = if barycentrics { "" } else { "-without-barycentrics" };
    format!("{maker}-{}{care}{weights}{}", if lanes == 0 { 32 } else { lanes }, if rays { "" } else { "-without-rays" })
}

/// Makes the device of the first card that can do all it takes. An error says what each card lacks. Call once.
pub(super) fn make() -> Result<(), String> {
    watched();
    cvv::ask_windows();
    let mut refused = Vec::new();
    for (card, said) in in_turn()? {
        let name = name_of(&said);
        if said.VendorId == driver_profile::NVIDIA {
            driver_profile::ask_for_room();
        }
        // (It has to be there before the device.)
        streamline::before_device(&said, &name);
        let device = match device_of(&card) {
            Ok(device) => device,
            Err(why) => {
                refused.push(format!("{name}: {why}"));
                continue;
            }
        };
        let known = driver_of(&card);
        let driver = known.unwrap_or(0);
        let version = (0..4).rev().map(|i| (driver >> (16 * i) & 0xffff).to_string()).collect::<Vec<_>>().join(".");
        crawl::before(&name, &version, said.VendorId);
        let can = Can::of(&device, said.VendorId);
        crawl::chosen(can.in_place);
        tracing::info!("PC renderer: {name}: {}", abilities::line_of(&device, known));
        let bc_250 = is_bc_250(said.VendorId, said.DeviceId);
        let mut lacks = can.lacks();
        lacks.extend(can.lacks_as_a_bc_250().filter(|_| bc_250));
        if !lacks.is_empty() {
            refused.push(refusal(&name, bc_250, &lacks));
            continue;
        }
        if !can.in_place && !crawl::by_copies() {
            tracing::warn!(
                "PC renderer: the processor cannot write {name}'s memory in place (is Resizable BAR on in the computer's firmware?): what it writes goes there \
                 by copies, and small things are read over the bus, which is slower{}",
                cvv::advice(said.VendorId)
            );
        }
        hear(&device);
        // (Before the first queue: each has such memory of the driver's.)
        super::drivers_own::stays(said.VendorId == 0x1002, crate::panels::on_wine());
        // (What the game's heaps are made of is opened from here on, before the game has it.)
        crate::system::pieces::open_with(&device)?;
        // (Before anything else is made with the device.)
        let samplers = sampler_places::take(&device)?;
        let graphics = match streamline::device_made(&device) {
            Some(queue) => queue,
            None => Queue::of_kind(&device, D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err("the queue for graphics"))?,
        };
        tracing::info!("PC renderer: the card: {name}, {} MiB, driver {version}; {can:x?}{}", said.DedicatedVideoMemory >> 20, STOPS.get_or_init(|| stops(&device)));
        programs_go_by(said.VendorId, super::arch::is_geforce_rtx50(&device));
        RX_9000.get_or_init(|| of_rx_9000(said.VendorId, said.DeviceId) && !crate::panels::on_wine());
        if let Some(kind) = *RADEON.get_or_init(|| Radeon::of(said.VendorId, said.DeviceId)) {
            tracing::info!("PC renderer: one of AMD's cards ({kind:?}, {:#06x}): made for with the care its driver wants", said.DeviceId);
        }
        if let Some(kind) = *INTEL.get_or_init(|| Intel::of(said.VendorId, said.DeviceId).filter(|_| !crate::panels::on_wine())) {
            tracing::info!("PC renderer: one of Intel's cards ({kind:?}, {:#06x}): made for with the care its driver wants", said.DeviceId);
        }
        // (Behind both makers' cards: it goes by them.)
        if !copy_barriers() {
            tracing::info!("PC renderer: copies that build on one another or overlap go in submissions of their own, with no barrier (LEONIDA_COPY_QUEUE_BARRIER)");
        }
        let shares = is_inside_the_processor(&device);
        let memory = memory_for(said.DedicatedVideoMemory as u64, said.SharedSystemMemory as u64, shares);
        if shares {
            tracing::info!("PC renderer: the card shares the PC's memory: {} MiB of it count as the card's", memory >> 20);
        }
        let _ = CARD.set(Card { device, graphics, memory, shares, _samplers: samplers });
        ours::say("the device is just made");
        return Ok(());
    }
    Err(if refused.is_empty() { "this PC has no graphics card".into() } else { refused.join("; ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A preparation is named by what of ours runs in it, before there is a device. Which of the shorter programs are on was asked there first, and answered for
    /// the whole run before anybody had said whose card it is: on AMD's cards none was.
    #[test]
    fn whose_card_it_is_is_said_before_the_programs_are_named() {
        let told = |vendor: u32, device: u32| {
            let (mut told, card) = (None, DXGI_ADAPTER_DESC1 { VendorId: vendor, DeviceId: device, ..Default::default() });
            (named_early(&card, 0, |whose| told = Some(whose)).is_some(), told)
        };
        assert_eq!([told(0x1002, 0x744c), told(0x10de, 0x2684)], [(true, Some(0x1002)), (false, None)]);
    }

    #[test]
    fn a_card_is_short_until_there_is_some_more_room() {
        const MIB: u64 = 1 << 20;
        let room = 7000 * MIB;
        let with_left = |was, left| is_short(was, room - left, room);
        assert_eq!([with_left(false, SHORT), with_left(false, SHORT - 1)], [false, true]);
        assert_eq!([with_left(true, SHORT), with_left(true, NOT_SHORT - 1), with_left(true, NOT_SHORT)], [true, true, false]);
    }

    #[test]
    fn the_files_textures_count_less_than_what_nobody_ranks() {
        const MIB: u64 = 1 << 20;
        let usual = |own| files_go_first(None, own, false, false);
        assert_eq!([0, 5980 * MIB, 7956 * MIB, 24 << 30].map(usual), [false, false, true, true]);
        assert!(!files_go_first(None, 8 << 30, true, false) && !files_go_first(None, 8 << 30, false, true), "inside a processor, under Wine");
        assert!(files_go_first(Some("1"), 0, true, true) && !files_go_first(Some(" 0"), 8 << 30, false, false));
        let order = [D3D12_RESIDENCY_PRIORITY_MINIMUM, D3D12_RESIDENCY_PRIORITY_LOW, D3D12_RESIDENCY_PRIORITY_NORMAL, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_MAXIMUM];
        assert!(order.map(|p| p.0 as u32).is_sorted_by(|a, b| a < b), "old pictures, the files' textures, the rest, buffers, structures");
    }

    /// A card nobody says anything of is not a full one.
    #[test]
    fn no_memory_at_all_is_no_answer() {
        assert_eq!((given(0), given(7000 << 20)), (None, Some(7000 << 20)));
    }

    /// Empty heaps go back from a small card when it is short, from a larger one when there is no room left.
    #[test]
    fn a_larger_card_keeps_its_stock_until_it_is_all_but_full() {
        const MIB: u64 = 1 << 20;
        let room = 11_000 * MIB;
        assert!(is_short(false, room - 500 * MIB, room) && !is_full(room - 500 * MIB, room), "short, and not full");
        assert_eq!([is_full(room - FULL, room), is_full(room - FULL + 1, room)], [false, true]);
        assert_eq!([(true, true, false), (true, false, false)].map(|(small, short, full)| no_stock_with(small, short, full)), [true, false]);
        assert_eq!([(false, true, false), (false, true, true)].map(|(small, short, full)| no_stock_with(small, short, full)), [false, true]);
    }

    #[test]
    fn a_card_inside_a_processor_has_a_part_of_the_pcs_memory() {
        const GIB: u64 = 1 << 30;
        assert_eq!(memory_for(8 * GIB, 16 * GIB, false), 8 * GIB, "a card with its own");
        assert_eq!(memory_for(GIB / 8, 15 * GIB, true), 10 * GIB + GIB / 8, "an Arc B390 in a PC with 30 GiB");
        assert_eq!(memory_for(GIB / 8, 6 * GIB, true), 4 * GIB + GIB / 8);
        assert_eq!(memory_for(8 * GIB, 12 * GIB, true), 16 * GIB, "what the player set aside for it comes on top");
    }

    #[test]
    fn a_card_that_is_not_enough_is_told_all_it_lacks() {
        assert_eq!(Can::default().lacks().len(), 5);
        let enough = Can { model: 0x66, binding: 3, tiles: 2, mesh: 10, rays: 11, barriers: true, in_place: true, barycentrics: true };
        assert_eq!(enough.lacks(), Vec::<&str>::new());
        assert_eq!(Can { mesh: 0, barriers: false, ..enough }.lacks().iter().map(|l| &l[..6]).collect::<Vec<_>>(), ["mesh s", "enhanc"]);
        assert!([0, 10].iter().all(|&rays| Can { rays, ..enough }.lacks().is_empty()), "with ray tracing off");
        assert!(Can { barycentrics: false, ..enough }.lacks().is_empty(), "programs are made without");
        // What it says of itself is in the word for its programs, and so is the switch that has one do without.
        let (a750, rtx) = ([0x8086, 0x56a1], [0x10de, 1]);
        assert_eq!(Can { barycentrics: false, ..enough }.kind(a750, 32, false, false), "intel-32-without-barycentrics");
        assert_eq!([enough.kind(a750, 32, false, false), enough.kind(rtx, 32, false, false)], ["intel-32", "nvidia-32"]);
        assert_eq!(enough.kind(rtx, 32, true, false), "nvidia-32-without-barycentrics");
        assert_eq!(Can { rays: 0, ..enough }.kind(rtx, 32, false, false), "nvidia-32-without-rays");
        assert!(Can { in_place: false, ..enough }.lacks().is_empty(), "what the processor writes goes by copies there");
    }

    /// The driver it needs has both; the same words as ever for every other card, and barycentrics are asked of none.
    #[test]
    fn a_bc_250_is_told_the_driver_it_needs_and_no_other_card_is() {
        let with = |mesh, barycentrics| Can { model: 0x66, binding: 3, tiles: 2, mesh, rays: 11, barriers: true, in_place: true, barycentrics };
        let lacks = |can: Can| can.lacks().into_iter().chain(can.lacks_as_a_bc_250()).collect::<Vec<_>>();
        assert!(lacks(with(10, true)).is_empty(), "with DirectMesh");
        assert_eq!(lacks(with(0, false)).len(), 2, "with Mesa's own");
        assert_eq!(lacks(with(10, false)), ["where a pixel lies in its triangle (barycentrics)"], "with Mesa's own, and mesh shaders only said to be there");
        let said = refusal("A card", true, &["mesh shaders"]);
        assert!(said.starts_with("A card does not have mesh shaders (an ASRock BC-250 needs") && said.contains("a RADV with DirectMesh") && said.contains("installs that driver from PC Setup") && !said.contains("http"), "{said}");
        assert_eq!(refusal("A card", false, &["mesh shaders", "enhanced barriers"]), "A card does not have mesh shaders, enhanced barriers");
        assert!([0x13fe, 0x143f].iter().all(|&device| is_bc_250(0x1002, device)));
        for (vendor, device) in [(0x1002, 0x731f), (0x1002, 0x73df), (0x1002, 0x163f), (0x1002, 0x13c0), (0x10de, 0x13fe), (0x8086, 0x143f)] {
            assert!(!is_bc_250(vendor, device), "{vendor:#x} {device:#x}");
        }
    }

    #[test]
    fn a_player_chooses_among_real_cards() {
        let of = |all: &[(&str, u64)]| listed(&all.iter().map(|&(name, gib)| (name.to_owned(), gib << 30)).collect::<Vec<_>>());
        assert_eq!(of(&[("large", 16), ("in the processor", 0), ("small", 8), ("large", 16)]), [0, 2]);
        assert_eq!(of(&[("in the processor", 0)]), [0]);
        assert!(of(&[]).is_empty());
    }

    #[test]
    fn amds_cards_are_told_apart() {
        let of = |device| Radeon::of(0x1002, device);
        assert_eq!([0x73df, 0x73ff, 0x73ef].map(of), [Some(Radeon::Rdna2); 3]);
        assert_eq!([0x744c, 0x73f0, 0x7470, 0x7499].map(of), [Some(Radeon::Rdna3); 4]);
        assert_eq!([0x7550, 0x7590, 0x74a1].map(of), [Some(Radeon::Later); 3]);
        // Inside a processor: a 780M, an 890M, an 8060S; then the Steam Deck's, a 680M and a Ryzen 7000's.
        assert_eq!([0x15bf, 0x150e, 0x1586].map(of), [Some(Radeon::Rdna3); 3]);
        assert_eq!([0x163f, 0x1681, 0x164e].map(of), [Some(Radeon::Rdna2); 3]);
        // A BC-250 is not one nobody knows.
        assert_eq!([0x13fe, 0x143f].map(of), [Some(Radeon::Rdna2); 2]);
        assert!(goes_with_rx_7000(0x15bf, Some("x")) && !goes_with_rx_7000(0x15bf, Some(" 0 ")) && !goes_with_rx_7000(0x7550, None));
        assert_eq!(Radeon::of(0x10de, 0x73df), None);
    }

    #[test]
    fn intels_cards_are_told_apart() {
        let of = |device| Intel::of(0x8086, device);
        assert_eq!([0x56a0, 0x56a5, 0x7d55].map(of), [Some(Intel::First); 3], "an A770, an A380, a Core Ultra 7 155H");
        assert_eq!([0xe20b, 0x64a0].map(of), [Some(Intel::Second); 2], "a B580, a Core Ultra 7 258V");
        assert_eq!([0x9a49, 0xb080].map(of), [Some(Intel::Other); 2], "what is not known here");
        for maker in [0x10de, 0x1002, 0x1414, 0] {
            assert!([0xe20b, 0x56a0, 0x2820].iter().all(|&device| Intel::of(maker, device).is_none()), "{maker:#x}");
        }
    }

    /// The classic renderer's words for it, and by itself every kind of AMD's cards and of Intel's, and no other.
    #[test]
    fn lists_of_copies_have_no_barriers_with_amds_driver_or_intels_or_as_the_switch_says() {
        let said = |asked| [false, true].map(|spared| copy_barriers_for(asked, spared));
        for none in [None, Some(""), Some("?")] {
            assert_eq!(said(none), [true, false], "{none:?}");
        }
        for off in ["0", " off ", "False", "NO"] {
            assert_eq!(said(Some(off)), [false; 2], "{off:?}");
        }
        for on in ["1", " on ", "True", "YES"] {
            assert_eq!(said(Some(on)), [true; 2], "{on:?}");
        }
        assert!(!radeon_under_windows(), "no card of AMD's");
        TEST_INTEL.set(Some(Intel::Second));
        assert!(!radeon_under_windows(), "one of Intel's");
        TEST_INTEL.set(None);
        for card in [Radeon::Rdna2, Radeon::Rdna3, Radeon::Later] {
            TEST_RADEON.set(Some(card));
            assert!(radeon_under_windows(), "{card:?}");
        }
        TEST_RADEON.set(None);
    }

    #[test]
    fn what_intels_driver_is_spared_goes_by_the_card_and_its_switch() {
        let said = |asked| [for_intel(asked, Intel::any), for_intel(asked, Intel::careful)];
        assert_eq!([said(None), said(Some("?"))], [[false; 2]; 2], "no card of Intel's");
        assert_eq!([said(Some(" 1 ")), said(Some("off"))], [[true; 2], [false; 2]]);
        for (card, usual) in [(Intel::First, [true, false]), (Intel::Second, [true, true]), (Intel::Other, [true, true])] {
            TEST_INTEL.set(Some(card));
            assert_eq!([said(None), said(Some("0")), said(Some("on"))], [usual, [false; 2], [true; 2]], "{card:?}");
        }
        TEST_INTEL.set(None);
        TEST_RADEON.set(Some(Radeon::Rdna3));
        assert_eq!(said(None), [false; 2], "one of AMD's");
        TEST_RADEON.set(None);
    }

    /// Left out by itself on Intel's cards with their own driver, and nowhere else; what the switch says counts on every card.
    #[test]
    fn what_nobody_has_tried_on_intels_cards_is_left_out_there_alone() {
        use Untried::*;
        let all = || [None, Some("?"), Some("1"), Some(" On "), Some("0"), Some("off")].map(untried);
        let as_others = [On, On, On, On, Off, Off];
        // (NVIDIA's, one nobody knows, and one of Intel's under Wine: [`intel`] has none of them.)
        assert_eq!(all(), as_others);
        for card in [Radeon::Rdna2, Radeon::Rdna3, Radeon::Later] {
            TEST_RADEON.set(Some(card));
            assert_eq!(all(), as_others, "{card:?}");
        }
        TEST_RADEON.set(None);
        for card in [Intel::First, Intel::Second, Intel::Other] {
            TEST_INTEL.set(Some(card));
            assert_eq!(all(), [LeftOut, LeftOut, On, On, Off, Off], "{card:?}");
        }
        TEST_INTEL.set(None);
        assert_eq!(left_out("LEONIDA_IT", "this"), "PC renderer: this is left out: it has not been tried on one of Intel's cards yet (LEONIDA_IT=1 puts it in)");
    }

    /// Windows takes a card away that neither finishes its work nor stops it for a moment. One that can stop in the middle of a program may be in it for ever.
    #[test]
    fn where_a_card_can_stop_is_said() {
        assert_eq!(stops_at(0, 0), "Windows can stop it between lists alone for graphics, between lists alone for dispatches");
        assert_eq!(stops_at(3, 1), "Windows can stop it between pixels for graphics, between dispatches for dispatches");
        assert_eq!(stops_at(4, 4), "Windows can stop it anywhere in a program for graphics, anywhere in a program for dispatches");
        assert_eq!(stops_at(9, -1), "Windows can stop it at places of kind 9 for graphics, at places of kind -1 for dispatches");
    }

    #[test]
    fn memory_of_commands_stays_on_intels_cards_alone() {
        let commands = std::sync::Arc::new(());
        through_with(commands.clone());
        assert_eq!(std::sync::Arc::strong_count(&commands), 1);
        TEST_INTEL.set(Some(Intel::Second));
        through_with(commands.clone());
        TEST_INTEL.set(None);
        assert_eq!(std::sync::Arc::strong_count(&commands), 2);
    }

    #[test]
    fn an_rx_9000_is_known_by_its_number() {
        for device in [0x7550, 0x7551, 0x7590] {
            assert!(of_rx_9000(0x1002, device), "{device:#x}");
        }
        for (vendor, device) in [(0x1002, 0x744c), (0x1002, 0x73bf), (0x1002, 0x1586), (0x1002, 0x9999), (0x10de, 0x7550), (0x8086, 0xe20b)] {
            assert!(!of_rx_9000(vendor, device), "{vendor:#x} {device:#x}");
        }
    }

    #[test]
    fn barycentrics_can_be_left_out_but_not_asked_for() {
        let taken = |asked| [true, false].map(|there| takes_barycentrics(there, asked));
        assert_eq!([None, Some("1"), Some(" 0 ")].map(taken), [[true, false], [true, false], [false; 2]]);
    }

    #[test]
    fn a_cards_kind_is_one_word() {
        let of = |vendor, device, lanes| kind_of(vendor, device, lanes, true, true, false);
        assert_eq!([of(0x10de, 0x2820, 32), of(0x1002, 0x73df, 64), of(0x1002, 0x744c, 64), of(0x8086, 0xe20b, 0)], ["nvidia-32", "amd-64-rdna2", "amd-64-rdna3", "intel-32"]);
        assert_eq!(kind_of(0x10de, 1, 32, false, true, false), "nvidia-32-without-rays");
        // (An Arc A750 and a B580: it goes by what the card says, not by whose it is.)
        assert_eq!([(0x56a1, false), (0xe20b, true)].map(|(device, there)| kind_of(0x8086, device, 32, true, there, false)), ["intel-32-without-barycentrics", "intel-32"]);
        assert_eq!(kind_of(0x10de, 1, 32, false, false, false), "nvidia-32-without-barycentrics-without-rays");
        // (RX 9070 XT, and one nobody here knows: they keep the packs they have.)
        assert_eq!([of(0x1002, 0x7550, 64), of(0x1002, 1, 64)], ["amd-64-later"; 2]);
        assert_eq!(kind_of(0x1002, 0x744c, 64, true, true, true), "amd-64-later");
        // (A BC-250, which is only ever under Wine; an RX 5700 XT stays one nobody knows.)
        assert_eq!([0x13fe, 0x731f].map(|device| kind_of(0x1002, device, 64, true, true, true)), ["amd-64-rdna2", "amd-64-later"]);
        // Under Wine Intel's cards have another compiler, and what no maker's care is for is `other` anywhere.
        assert_eq!([kind_of(0x8086, 0xe20b, 32, true, true, true), kind_of(0x5143, 1, 0, true, true, false)], ["other-32", "other-32"]);
    }

    /// Every word a kind can have, as it is made here: those of RDNA 2 alone keep the sun's ray-traced shadows low, whatever the card lacks besides. (A new
    /// generation does not compile here until somebody says which it is.)
    #[test]
    fn of_all_kinds_those_of_rdna_2_alone_keep_the_suns_shadows_low() {
        use leonida_native_menu::does;
        let keeps = |kind: &str| does::keeps_the_sun_low(|name| (name == does::CARD).then(|| kind.to_owned()), false);
        let cards = [(0x1002, 0x73bf), (0x1002, 0x73df), (0x1002, 0x7420), (0x1002, 0x1681), (0x1002, 0x13fe), (0x1002, 0x744c), (0x1002, 0x7550), (0x1002, 0x731f), (0x10de, 0x2820), (0x8086, 0xe20b), (0x5143, 1)];
        let mut held = 0;
        for (vendor, device) in cards {
            let rdna2 = match Radeon::of(vendor, device) {
                Some(Radeon::Rdna2) => true,
                Some(Radeon::Rdna3 | Radeon::Later) | None => false,
            };
            for n in 0..24 {
                let (lanes, rays, barycentrics, wine) = ([0, 32, 64][n % 3], n / 3 % 2 == 0, n / 6 % 2 == 0, n / 12 == 0);
                let kind = kind_of(vendor, device, lanes, rays, barycentrics, wine);
                assert_eq!(keeps(&kind), rdna2, "{kind}");
                held += usize::from(rdna2);
            }
        }
        assert_eq!(held, 5 * 24);
    }

    #[test]
    fn what_is_said_of_many_objects_is_one_kind() {
        let said = |object, slot| kind(&format!("ID3D12Device::CreateView: Resource (0x{object:016X}:'window {object:#x}') in slot {slot} is no 2D texture"));
        assert_eq!(said(0x255_B8B8_5D10_u64, 7), said(0x9, 341_573));
        assert_ne!(said(9, 7), kind("ID3D12Device::CreateView: Resource (0x9:'window 0x9') in slot 7 is no 3D texture"));
    }

    /// No card is judged before the log has what it can do ([`abilities`]), and none has it twice.
    #[test]
    fn what_a_card_can_do_is_said_before_it_is_judged() {
        let source = include_str!("card.rs").replace("\r\n", "\n");
        for (function, says) in [("\npub fn enough(", "say(&format!("), ("\npub(super) fn make(", "tracing::info!(\"PC renderer: {name}: {}\"")] {
            let from = source.find(function).expect("a function");
            let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
            let (before, behind) = body.split_once("abilities::line_of(").expect("the line");
            assert!(before.contains(says) && !before.contains(".lacks()") && behind.contains(".lacks()"), "{function}");
            assert!(!behind.contains("abilities::line_of("), "{function}: once");
        }
    }

    /// (It asks every card of the PC, so it is for who asked for one: not for who draws on the processor.)
    #[test]
    fn the_card_the_tests_draw_with_is_enough() {
        if !crate::d3d::tests::may_open_a_real_card() || crate::render::testgpu::Gpu::get().is_none() {
            return;
        }
        let all = cards().unwrap();
        let enough = all.iter().any(|(card, _)| device_of(card).is_ok_and(|device| Can::of(&device, 0).lacks().is_empty()));
        assert!(enough, "{:?}", all.iter().map(|(card, _)| device_of(card).map(|d| Can::of(&d, 0))).collect::<Vec<_>>());
    }
}
