//! Where the heap events go (`crate::heap_events`, `LEONIDA_EVENT_MEMORY`): the GPU layer's fed heap, through
//! entries `leonida-hle` sets at the start ([`set`]). Before it is set, or with the switch off, nothing is told.

use std::sync::OnceLock;

/// What the title's announcement was, as the GPU layer's fed heap counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A cache write-back of cached heap memory.
    WriteBack,
    /// The frame heaps' flip.
    Flip,
    /// A transient page released.
    TransientRelease,
    /// A kept transient page at a kick, up to its cursor.
    TransientKick,
    /// A retired transient page still held, at the enqueue of lists that read it.
    TransientRetired,
    /// The material constants pool.
    Material,
    /// The record pool.
    RecordPool,
    /// The instance lists a view's finish job fills.
    InstanceLists,
}

/// A named part of the heap's title memory, `[from, to)`.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub name: &'static str,
    pub from: usize,
    pub to: usize,
}

/// The GPU layer's entries.
#[derive(Clone, Copy)]
pub struct Sink {
    pub on: fn() -> bool,
    pub hooked: fn(),
    pub written: fn(usize, usize, Event),
    pub cards_own: fn(&[(usize, usize)]),
    pub regions: fn(&[Region]),
    pub transient_pool: fn((usize, usize)),
    pub flipped: fn(),
    /// Diagnostics: a material's texture-index table named for the card, at [`TABLE_BIND`] or [`TABLE_HIT`]: the place, the
    /// material, the table, the record of view slot 0 and the table's slots.
    #[cfg(feature = "diagnostics")]
    pub table: fn(usize, usize, usize, u64, &[u32]),
}

/// Where the title names a material's table for the card: a draw's bind.
#[cfg(feature = "diagnostics")]
pub const TABLE_BIND: usize = 0;
/// Where the title names a material's table for the card: a ray-tracing hit record.
#[cfg(feature = "diagnostics")]
pub const TABLE_HIT: usize = 1;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Sets the entries (once; a second call is ignored).
pub fn set(sink: Sink) {
    let _ = SINK.set(sink);
    told_hooked();
}

/// Whether every hook of the heap events is in (`heap_events::place`).
static HOOKS_IN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The hooks are all in. The sink is given when the runtime's modules are made, after the image is loaded, so the
/// layer is told when both are there, whichever comes last.
pub(crate) fn hooks_in() {
    HOOKS_IN.store(true, std::sync::atomic::Ordering::Release);
    told_hooked();
}

fn told_hooked() {
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if HOOKS_IN.load(std::sync::atomic::Ordering::Acquire)
        && let Some(s) = SINK.get()
        && !TOLD.swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        (s.hooked)();
    }
}

pub(crate) fn on() -> bool {
    SINK.get().is_some_and(|s| (s.on)())
}
pub(crate) fn written(address: usize, len: usize, event: Event) {
    if let Some(s) = SINK.get() {
        (s.written)(address, len, event);
    }
}
pub(crate) fn cards_own(ranges: &[(usize, usize)]) {
    if let Some(s) = SINK.get() {
        (s.cards_own)(ranges);
    }
}
pub(crate) fn regions(named: &[Region]) {
    if let Some(s) = SINK.get() {
        (s.regions)(named);
    }
}
pub(crate) fn transient_pool(range: (usize, usize)) {
    if let Some(s) = SINK.get() {
        (s.transient_pool)(range);
    }
}
pub(crate) fn flipped() {
    if let Some(s) = SINK.get() {
        (s.flipped)();
    }
}
#[cfg(feature = "diagnostics")]
pub(crate) fn table(place: usize, material: usize, table: usize, base: u64, slots: &[u32]) {
    if let Some(s) = SINK.get() {
        (s.table)(place, material, table, base, slots);
    }
}
