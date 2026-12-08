//! Diagnostics: who in the title writes the GPU memory we track, and who
//! binds root views, by call chain, to find the engine code that knows what
//! it writes and how big its buffers are (hooks there could replace finding
//! out after the fact: guards, write watching, snapshots and compares).
//!
//! A guard fault (`crate::watch`) is the first write to a guarded block of
//! view memory since it was copied: its chain is unwound from the faulting
//! context. Memory the kernel write-watches takes no fault, so its writers
//! are unknown; with `LEONIDA_WRITERS=1` ([`observing`]) its blocks are made
//! read-only too after each refresh, only to take that fault and name the
//! writer (`crate::watch::observe`). Chains are kept per reservation
//! (`crate::regions`), and each is logged at least once. A fault names the
//! byte written exactly (the fault's address), so each chain's faults are
//! counted by the creation holding that byte (`crate::event_bufobj::seen`,
//! either heap), with the buffer object there and what the title's events
//! say of the byte at the fault (inside an open write lock, final, ended by
//! a write of ours, outside any lock, or memory whose locks are not
//! followed); and, since only a block's first write faults, how many
//! faults fell in blocks other creations meet too (their later writers go
//! unseen until a refresh marks the block again). A chain whose nearest
//! frame in the title's image or the layer's module is the layer's is
//! marked: a write of the layer's that tells the write watch nothing.
//! A root view is bound by the title calling the command list
//! (`crate::list`): its chain is the title's frames above our method, taken
//! with `LEONIDA_WRITERS=1` only (a stack walk at each of some thousands of
//! binds a frame, on the recording threads).
//! Addresses are raw; the log's "image mapped base=..." lines turn them into
//! offsets in the title's image. The module is a direct copy of the model's
//! writers diagnostics (GPL-3.0-or-later; the model is credited in the
//! README), with the differences this header lists.
//!
//! The port has no final ranges of the write-combined heap, so a write
//! there is told as inside an open lock or outside any; the model's final
//! and ended-by-us states need that table (`docs/event-memory-gaps.md`).
//! A fault's chain stops at code of ours outside every module (renderer
//! port #2's store stubs, which the title enters by a jump) and where the
//! stack pointer leaves the stack or does not move up; the model's walk
//! takes the top of the stack for a return address there, which in our
//! runtime unwound title data and faulted (`chain_from`).

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
    GetModuleHandleW,
};

/// Frames kept per chain.
pub(crate) const DEPTH: usize = 6;

#[cfg(feature = "diagnostics")]
use std::collections::HashMap;
#[cfg(feature = "diagnostics")]
use std::sync::Mutex;
#[cfg(feature = "diagnostics")]
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER,
};
#[cfg(feature = "diagnostics")]
use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

#[cfg(feature = "diagnostics")]
#[derive(Default, Clone, Copy)]
struct Seen {
    count: u64,
    lowest: u64,
    highest: u64,
}

#[cfg(feature = "diagnostics")]
impl Seen {
    fn note(&mut self, address: u64) {
        if self.count == 0 {
            (self.lowest, self.highest) = (address, address);
        }
        self.count += 1;
        self.lowest = self.lowest.min(address);
        self.highest = self.highest.max(address);
    }
}

/// What the written byte was in at a fault, as the title's events say.
#[cfg(feature = "diagnostics")]
const ATS: usize = 5;
#[cfg(feature = "diagnostics")]
const AT_OPEN: usize = 0;
#[cfg(feature = "diagnostics")]
const AT_FINAL: usize = 1;
#[cfg(feature = "diagnostics")]
const AT_OURS: usize = 2;
#[cfg(feature = "diagnostics")]
const AT_OUTSIDE: usize = 3;
#[cfg(feature = "diagnostics")]
const AT_UNTRACKED: usize = 4;
#[cfg(feature = "diagnostics")]
const AT_WORDS: [&str; ATS] = [
    "inside an open write lock",
    "in a final range",
    "in bytes a write of ours ended",
    "outside any open lock",
    "where locks are not followed",
];

/// The block [`crate::watch::observe`] marks read-only.
#[cfg(feature = "diagnostics")]
const BLOCK: usize = 64 * 1024;

/// The faults of one chain into one creation (or into none).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Hit {
    count: u64,
    lowest: u64,
    highest: u64,
    at: [u64; ATS],
    /// Of them, into a 64 KiB block that another creation meets too.
    shared: u64,
    /// The buffer object of `crate::event_bufobj` there at the last fault:
    /// `Some(None)` in the class, `Some(Some(why))` left it.
    object: Option<Option<&'static str>>,
}

/// The faults of one chain into one reservation.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Writes {
    seen: Seen,
    at: [u64; ATS],
    /// Faults into a 64 KiB block that another creation meets too.
    shared: u64,
    /// By the innermost creation holding the written address
    /// (`crate::event_bufobj::seen`; `None`: in none).
    hits: HashMap<Option<crate::event_bufobj::seen::Desc>, Hit>,
}

/// By chain and the base of the reservation written (0: in none).
#[cfg(feature = "diagnostics")]
static FAULTS: Mutex<Option<HashMap<([u64; DEPTH], usize), Writes>>> = Mutex::new(None);
/// The chains a report has shown.
#[cfg(feature = "diagnostics")]
static SHOWN: Mutex<Option<std::collections::HashSet<([u64; DEPTH], usize)>>> = Mutex::new(None);

/// `LEONIDA_WRITERS=1`: the first write to each 64 KiB block of
/// write-watched title memory after a refresh took it is named too, as the
/// writes to view memory are. The kernel's write watch stays what the
/// copies go by; the read-only blocks only tell who writes. Each such write
/// costs a fault and each refresh a protection change per block opened
/// since, so a run with it says nothing about frame time. The binders of
/// root views are named with it too ([`view`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn observing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_WRITERS").is_some_and(|v| v == "1"))
}
#[cfg(feature = "diagnostics")]
static VIEWS: Mutex<Option<HashMap<([u64; DEPTH], u8), Seen>>> = Mutex::new(None);
/// Those of them the engine's setters gave no size for (`crate::rootsize`).
#[cfg(feature = "diagnostics")]
static SIZELESS: Mutex<Option<HashMap<([u64; DEPTH], u8), Seen>>> = Mutex::new(None);

/// A guard fault at `at`, from the faulting thread's `context`: unwinds the
/// title's frames from it.
#[cfg(feature = "diagnostics")]
pub(crate) fn fault(context: *const CONTEXT, at: usize) {
    // SAFETY: the system's context of the faulting thread.
    let chain = chain_from(unsafe { &*context });
    write_fault(chain, at);
}

/// Whether a walk goes on from `pc`, which no function table covers, as
/// from a leaf function (its return address on top of the stack): only in
/// a module's code, the title's images among them. The stubs of renderer
/// port #2's patched stores (`crate::port_descriptors`) are code of ours
/// outside every module, which the title enters by a jump from the middle
/// of its function: the top of the stack is then the title's data, and a
/// walk that took it for a return address unwound garbage and faulted.
#[cfg(feature = "diagnostics")]
fn goes_on_as_leaf(pc: u64) -> bool {
    module_of(pc as usize) != 0
}

/// Whether the word at `rsp` lies in the stack `low..high`.
#[cfg(feature = "diagnostics")]
fn on_stack(rsp: u64, low: usize, high: usize) -> bool {
    rsp >= low as u64 && rsp.checked_add(8).is_some_and(|end| end <= high as u64)
}

/// A `CONTEXT` at the 16-byte alignment `RtlVirtualUnwind`'s stores need
/// (windows-sys declares it 8-byte aligned).
#[cfg(feature = "diagnostics")]
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// The calling thread's frames from `context` (one of its own, as a fault's
/// is), nearest first: by each image's unwind data, and as a leaf where a
/// module's code has none ([`goes_on_as_leaf`]). The walk stops at code of
/// ours outside every module, and where the stack pointer leaves the
/// thread's stack or does not move up (an older frame's is higher).
#[cfg(feature = "diagnostics")]
fn chain_from(context: &CONTEXT) -> [u64; DEPTH] {
    let (mut low, mut high) = (0, 0);
    // SAFETY: writes the current thread's stack bounds.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let mut chain = [0u64; DEPTH];
    // Copied before use.
    let mut aligned = Aligned(*context);
    let ctx = &mut aligned.0;
    for slot in chain.iter_mut() {
        let pc = ctx.Rip;
        if pc == 0 {
            break;
        }
        *slot = pc;
        let rsp = ctx.Rsp;
        if !on_stack(rsp, low, high) {
            break;
        }
        let mut base = 0u64;
        // SAFETY: plain lookups and an unwind of a copied context; the
        // stack it reads is the thread's own, which is live, from `rsp` up.
        unsafe {
            let entry = RtlLookupFunctionEntry(pc, &mut base, std::ptr::null_mut());
            if entry.is_null() {
                if !goes_on_as_leaf(pc) {
                    break;
                }
                // After a garbage unwind `rsp` may not be 8-byte aligned.
                ctx.Rip = (rsp as *const u64).read_unaligned();
                ctx.Rsp = rsp + 8;
            } else {
                let mut data = std::ptr::null_mut();
                let mut frame = 0u64;
                RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, pc, entry, ctx, &mut data, &mut frame, std::ptr::null_mut());
            }
        }
        if ctx.Rsp <= rsp {
            break;
        }
    }
    chain
}

/// Counts the fault at `at` by its `chain`.
#[cfg(feature = "diagnostics")]
fn write_fault(chain: [u64; DEPTH], at: usize) {
    // What the written byte is in now: the creation holding it, the buffer
    // object there, whether a write lock is open over it. Each lock is
    // taken alone (the guards' is not held: `crate::watch`'s handler lets
    // it go first), as the hooks take them. These tables are leaf locks
    // here: the hooks hold them only while reading or updating their own
    // state, never while writing title memory, so a fault cannot re-enter
    // this handler still holding one of them.
    let desc = crate::event_bufobj::seen::holding(at);
    let object = crate::event_bufobj::holding(at);
    // An object in the class counts its own write locks; one that left it
    // is a mirrored buffer again, whose locks only the write-combined
    // heap's hooks follow (`crate::wcheap`). The write-combined heap's
    // final ranges are not kept here, so a write there is open or outside.
    let class = match &object {
        Some(o) if o.in_class() && o.lock_open() => AT_OPEN,
        Some(o) if o.in_class() => AT_OUTSIDE,
        _ if crate::regions::in_wc_heap(at, 1) => {
            if crate::wcheap::lock_open_at(at) { AT_OPEN } else { AT_OUTSIDE }
        }
        _ => AT_UNTRACKED,
    };
    let block = at & !(BLOCK - 1);
    let shared = crate::event_bufobj::seen::meeting(block, block + BLOCK, 0).1 > 1;
    let state = object.as_ref().map(|o| o.left_words());
    let key = (chain, crate::regions::base_of(at));
    let mut map = FAULTS.lock().unwrap_or_else(|e| e.into_inner());
    let w = map.get_or_insert_with(HashMap::new).entry(key).or_default();
    w.seen.note(at as u64);
    w.at[class] += 1;
    w.shared += u64::from(shared);
    let hit = w
        .hits
        .entry(desc)
        .or_insert(Hit { count: 0, lowest: at as u64, highest: at as u64, at: [0; ATS], shared: 0, object: None });
    hit.count += 1;
    hit.lowest = hit.lowest.min(at as u64);
    hit.highest = hit.highest.max(at as u64);
    hit.at[class] += 1;
    hit.shared += u64::from(shared);
    hit.object = state;
}

/// The layer's frame that made a write, if the chain's nearest frame in
/// the title's image or the layer's module is the layer's (frames in
/// other modules, such as the runtime's copy routines, are passed over):
/// its offset in the layer's module.
#[cfg(feature = "diagnostics")]
fn layers_frame(chain: &[u64; DEPTH]) -> Option<u64> {
    let ours = ours() as u64;
    for &f in chain.iter().take_while(|&&f| f != 0) {
        if module_of(f as usize) as u64 == ours {
            return Some(f - ours);
        }
        if crate::event_bufobj::rings::in_title(f) != Some(false) {
            return None;
        }
    }
    None
}

/// Counts by what the written byte was in, as the lines print them.
#[cfg(feature = "diagnostics")]
fn at_words(at: &[u64; ATS]) -> String {
    let parts: Vec<String> =
        AT_WORDS.iter().zip(at).filter(|(_, n)| **n > 0).map(|(w, n)| format!("{w} {n}")).collect();
    if parts.is_empty() { "none".to_owned() } else { parts.join(", ") }
}

/// A buffer object's state at the last fault, as the lines print it.
#[cfg(feature = "diagnostics")]
fn object_words(object: Option<Option<&'static str>>) -> String {
    match object {
        None => String::new(),
        Some(None) => " (a buffer object in the class)".to_owned(),
        Some(Some(why)) => format!(" (a buffer object that left the class: {why})"),
    }
}

/// The title bound a root view at `address` (`compute`, root `slot`): the
/// title's frames above ours. `sizeless`: the hooks in the engine's setters
/// are in and none of them stored a size for this address, so the chain
/// leads to a setter not hooked yet. With [`observing`] only: the walk
/// up the stack is made at every bind.
#[cfg(feature = "diagnostics")]
pub(crate) fn view(compute: bool, slot: u32, address: u64, sizeless: bool) {
    if !observing() {
        return;
    }
    let chain = title_chain();
    let key = (chain, (slot as u8) | if compute { 0x80 } else { 0 });
    let mut map = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    map.get_or_insert_with(HashMap::new).entry(key).or_default().note(address);
    drop(map);
    if sizeless {
        let mut map = SIZELESS.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(HashMap::new).entry(key).or_default().note(address);
    }
}

/// The calling thread's frames outside our module, nearest first: the
/// title's above a method or a detour of ours.
pub(crate) fn title_chain() -> [u64; DEPTH] {
    title_chain_within::<16>()
}

/// [`title_chain`] from the nearest `FRAMES` frames of the stack, ours
/// among them: for asks made deep in the layer.
pub(crate) fn title_chain_within<const FRAMES: usize>() -> [u64; DEPTH] {
    let mut frames = [std::ptr::null_mut(); FRAMES];
    // SAFETY: room for the frames asked for.
    let n = unsafe { RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let ours = ours();
    let mut chain = [0u64; DEPTH];
    for (slot, &f) in chain.iter_mut().zip(frames[..n as usize].iter().filter(|&&f| module_of(f as usize) != ours)) {
        *slot = f as u64;
    }
    chain
}

/// A chain as the reports print it.
pub(crate) fn chain_text(chain: &[u64; DEPTH]) -> String {
    chain.iter().take_while(|&&f| f != 0).map(|f| format!("{f:#x}")).collect::<Vec<_>>().join(" < ")
}

pub(crate) fn module_of(address: usize) -> usize {
    let mut module = std::ptr::null_mut();
    // SAFETY: a lookup by address that takes no reference.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    };
    module as usize
}

fn ours() -> usize {
    static OURS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    // SAFETY: our own executable's handle.
    *OURS.get_or_init(|| unsafe { GetModuleHandleW(std::ptr::null()) } as usize)
}

/// Logs the chains seen since the last report, most frequent first, then
/// those no report has shown yet, and starts over.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    use crate::event_bufobj::seen::{Desc, Kind};
    let chain = chain_text;
    let faults = FAULTS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let total: u64 = faults.values().map(|w| w.seen.count).sum();
    let mut faults: Vec<_> = faults.into_iter().collect();
    faults.sort_by_key(|(_, w)| std::cmp::Reverse(w.seen.count));
    let layers: u64 = faults.iter().filter(|(k, _)| layers_frame(&k.0).is_some()).map(|(_, w)| w.seen.count).sum();
    tracing::debug!(
        "  writers: {total} guard faults in {} chains ({layers} of them by chains whose writing frame is the layer's); \
         the most frequent follow, each with what the written bytes were in at the fault and the creations they lie in \
         (each fault's own address; only the first write to a 64 KiB block after a refresh marked it faults)",
        faults.len()
    );
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let shown = shown.get_or_insert_with(Default::default);
    for (i, (key, w)) in faults.iter().enumerate() {
        let new = shown.insert(*key);
        if i < 25 || new {
            let s = &w.seen;
            let mut hits: Vec<(&Option<Desc>, &Hit)> = w.hits.iter().collect();
            hits.sort_by_key(|h| std::cmp::Reverse(h.1.count));
            let named: Vec<String> = hits
                .iter()
                .take(3)
                .map(|(d, h)| match d {
                    Some(d) => format!("{}x {}{}", h.count, d.words(), object_words(h.object)),
                    None => format!("{}x in no creation seen, at {:#x}..={:#x}", h.count, h.lowest, h.highest),
                })
                .collect();
            tracing::debug!(
                "  writer {}x in {:#x} at {:#x}..={:#x}: {}{}; at the fault: {}; {} in 64 KiB blocks other creations \
                 meet too; written in {} creations{}: {}{}",
                s.count,
                key.1,
                s.lowest,
                s.highest,
                chain(&key.0),
                match layers_frame(&key.0) {
                    Some(off) => format!(" (the layer's write, at leonida.exe+{off:#x})"),
                    None => String::new(),
                },
                at_words(&w.at),
                w.shared,
                w.hits.keys().filter(|d| d.is_some()).count(),
                if w.hits.contains_key(&None) { " and in none" } else { "" },
                named.join("; "),
                if hits.len() > 3 { format!("; and {} more", hits.len() - 3) } else { String::new() },
            );
        }
    }
    // By what was written: every kind of creation (all but start and size)
    // and the bytes in none, per reservation.
    #[derive(Default)]
    struct Group {
        faults: u64,
        creations: std::collections::HashSet<usize>,
        chains: std::collections::HashSet<[u64; DEPTH]>,
        layers: u64,
        at: [u64; ATS],
        shared: u64,
        len: (usize, usize),
        span: (u64, u64),
        left: std::collections::BTreeMap<&'static str, u64>,
        in_class: u64,
    }
    let mut groups: HashMap<(usize, Option<Kind>), Group> = HashMap::new();
    for ((c, base), w) in &faults {
        let layer = layers_frame(c).is_some();
        for (d, h) in &w.hits {
            let g = groups.entry((*base, d.map(|d| d.kind()))).or_default();
            if g.faults == 0 {
                g.len = (usize::MAX, 0);
                g.span = (u64::MAX, 0);
            }
            g.faults += h.count;
            g.chains.insert(*c);
            g.layers += if layer { h.count } else { 0 };
            for (a, n) in g.at.iter_mut().zip(h.at) {
                *a += n;
            }
            if let Some(d) = d {
                g.creations.insert(d.start);
                g.len = (g.len.0.min(d.len), g.len.1.max(d.len));
            }
            g.span = (g.span.0.min(h.lowest), g.span.1.max(h.highest));
            g.shared += h.shared;
            match h.object {
                Some(Some(why)) => *g.left.entry(why).or_default() += h.count,
                Some(None) => g.in_class += h.count,
                None => {}
            }
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, g)| std::cmp::Reverse(g.faults));
    tracing::debug!(
        "  writers by what they wrote: {} kinds of creation (alike but for start and size) and memory in none, by \
         reservation; each with its faults, creations, writer chains, what the bytes were in at the fault",
        groups.len()
    );
    for ((base, kind), g) in &groups {
        let objects = if g.in_class + g.left.values().sum::<u64>() == 0 {
            String::new()
        } else {
            let left: Vec<String> = g.left.iter().map(|(w, n)| format!("{n} in one that left it by {w}")).collect();
            format!(
                "; buffer objects: {} faults in one in the class{}{}",
                g.in_class,
                if left.is_empty() { "" } else { ", " },
                left.join(", ")
            )
        };
        let what = match kind {
            Some(kind) => format!(
                "{} creations of {}, {}",
                g.creations.len(),
                if g.len.0 == g.len.1 { format!("{} B", g.len.0) } else { format!("{} to {} B", g.len.0, g.len.1) },
                Desc::kind_words(kind)
            ),
            None => "in no creation seen".to_owned(),
        };
        tracing::debug!(
            "  written in {base:#x}: {}x at {:#x}..={:#x}, by {} chains ({} faults by the layer's writes); at the fault: \
             {}; {} in 64 KiB blocks other creations meet too{objects}; {what}",
            g.faults,
            g.span.0,
            g.span.1,
            g.chains.len(),
            g.layers,
            at_words(&g.at),
            g.shared,
        );
    }
    if !observing() {
        return;
    }
    let views = VIEWS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let total: u64 = views.values().map(|s| s.count).sum();
    let mut views: Vec<_> = views.into_iter().collect();
    views.sort_by_key(|(_, s)| std::cmp::Reverse(s.count));
    tracing::debug!("  root view binders: {total} binds in {} chains; the most frequent follow", views.len());
    for ((c, slot), s) in views.iter().take(25) {
        let kind = if slot & 0x80 != 0 { "compute" } else { "graphics" };
        tracing::debug!(
            "  binder {}x {kind} slot {} at {:#x}..={:#x}: {}",
            s.count,
            slot & 0x7f,
            s.lowest,
            s.highest,
            chain(c)
        );
    }
    // With the hooks in only: the binds they do not cover.
    let Some(sizeless) = SIZELESS.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let total: u64 = sizeless.values().map(|s| s.count).sum();
    let mut sizeless: Vec<_> = sizeless.into_iter().collect();
    sizeless.sort_by_key(|(_, s)| std::cmp::Reverse(s.count));
    tracing::debug!(
        "  root view binders without an engine size: {total} binds in {} chains; the most frequent follow",
        sizeless.len()
    );
    for ((c, slot), s) in sizeless.iter().take(25) {
        let kind = if slot & 0x80 != 0 { "compute" } else { "graphics" };
        tracing::debug!(
            "  sizeless binder {}x {kind} slot {} at {:#x}..={:#x}: {}",
            s.count,
            slot & 0x7f,
            s.lowest,
            s.highest,
            chain(c)
        );
    }
}

#[cfg(all(test, feature = "diagnostics"))]
mod tests {
    use super::*;

    #[test]
    fn a_chain_is_printed_nearest_first_and_stops_at_zero() {
        let chain = [0x10, 0x20, 0, 0x40, 0, 0];
        assert_eq!(chain_text(&chain), "0x10 < 0x20");
    }

    #[test]
    fn the_states_of_a_fault_have_words() {
        let at = [1, 0, 0, 2, 0];
        assert_eq!(at_words(&at), "inside an open write lock 1, outside any open lock 2");
        assert_eq!(at_words(&[0; ATS]), "none");
    }

    #[test]
    fn an_objects_state_is_printed_as_the_class_sees_it() {
        assert_eq!(object_words(None), "");
        assert_eq!(object_words(Some(None)), " (a buffer object in the class)");
        assert_eq!(
            object_words(Some(Some("a write lock"))),
            " (a buffer object that left the class: a write lock)"
        );
    }

    /// A page of code of ours outside every module, as the stubs of renderer port #2's patched stores are:
    /// `nop`s. [`Stub::with_frame_pointer`] gives it unwind data too.
    struct Stub {
        page: usize,
        /// The function table registered for it, at +0x200 of the page.
        table: bool,
    }

    impl Stub {
        fn new() -> Self {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
            // SAFETY: a fresh page of ours, filled before anything runs or reads it.
            let page = unsafe {
                let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
                assert!(!page.is_null());
                std::ptr::write_bytes(page.cast::<u8>(), 0x90, 0x1000);
                page as usize
            };
            Self { page, table: false }
        }

        /// A function at +0 (0x10 bytes) whose unwind data says `rbp` is its frame pointer (`UWOP_SET_FPREG`,
        /// no prolog): unwinding it moves the stack pointer to `rbp`, wherever `rbp` points.
        fn with_frame_pointer() -> Self {
            use windows_sys::Win32::System::Diagnostics::Debug::{
                IMAGE_RUNTIME_FUNCTION_ENTRY, IMAGE_RUNTIME_FUNCTION_ENTRY_0, RtlAddFunctionTable,
            };
            let mut stub = Self::new();
            let page = stub.page as *mut u8;
            // Version 1, no flags; prolog 0 bytes; one code; frame register 5 (rbp) at offset 0. The code: at
            // offset 0, UWOP_SET_FPREG (3). Padded to an even count of codes.
            let unwind = [0x01u8, 0x00, 0x01, 0x05, 0x00, 0x03, 0x00, 0x00];
            let entry = IMAGE_RUNTIME_FUNCTION_ENTRY {
                BeginAddress: 0,
                EndAddress: 0x10,
                Anonymous: IMAGE_RUNTIME_FUNCTION_ENTRY_0 { UnwindData: 0x100 },
            };
            // SAFETY: the page is ours and writable; the table lies in it, so it lives as long as the
            // registration (taken back in `drop` before the page goes).
            unsafe {
                std::ptr::copy_nonoverlapping(unwind.as_ptr(), page.add(0x100), unwind.len());
                let table = page.add(0x200).cast::<IMAGE_RUNTIME_FUNCTION_ENTRY>();
                table.write(entry);
                assert!(RtlAddFunctionTable(table, 1, stub.page as u64));
            }
            stub.table = true;
            stub
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Diagnostics::Debug::{IMAGE_RUNTIME_FUNCTION_ENTRY, RtlDeleteFunctionTable};
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            // SAFETY: the table registered in `with_frame_pointer`, then the page allocated in `new`.
            unsafe {
                if self.table {
                    RtlDeleteFunctionTable((self.page + 0x200) as *const IMAGE_RUNTIME_FUNCTION_ENTRY);
                }
                VirtualFree(self.page as *mut _, 0, MEM_RELEASE);
            }
        }
    }

    /// The start of a function of ours that has unwind data, as a return address into it.
    fn our_function() -> u64 {
        let at = chain_text as fn(&[u64; DEPTH]) -> String as usize as u64;
        let mut image = 0;
        // SAFETY: looks up the function table entry covering `at`; nothing keeps it past this call.
        let entry = unsafe { RtlLookupFunctionEntry(at, &mut image, std::ptr::null_mut()) };
        assert!(!entry.is_null(), "unwind data for chain_text");
        // SAFETY: a non-null entry belongs to `image`, which the lookup wrote.
        image + u64::from(unsafe { (*entry).BeginAddress })
    }

    /// A chain as `fault` takes it, from a context with these registers.
    fn chain_at(rip: u64, rsp: u64, rbp: u64) -> [u64; DEPTH] {
        // SAFETY: a zeroed CONTEXT is valid.
        let mut context: CONTEXT = unsafe { std::mem::zeroed() };
        (context.Rip, context.Rsp, context.Rbp) = (rip, rsp, rbp);
        chain_from(&context)
    }

    #[test]
    fn code_in_a_module_is_a_leaf_and_code_of_ours_outside_one_is_not() {
        let stub = Stub::new();
        assert!(goes_on_as_leaf(our_function()));
        assert!(goes_on_as_leaf(our_function() + 1));
        assert!(!goes_on_as_leaf(stub.page as u64));
        assert!(!goes_on_as_leaf(stub.page as u64 + 0x10));
    }

    #[test]
    fn a_chain_stops_at_code_of_ours_outside_every_module() {
        let stub = Stub::new();
        // The title jumped into the stub: the top of the stack is the title's data, here a word that reads as a
        // return address into a function of ours, then garbage.
        let stack = [our_function(), 1, 0, 0];
        std::hint::black_box(&stack);
        let chain = chain_at(stub.page as u64 + 0x10, stack.as_ptr() as u64, 0);
        std::hint::black_box(&stack);
        assert_eq!(chain, [stub.page as u64 + 0x10, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_chain_stops_where_the_stack_pointer_leaves_the_stack() {
        // Off the thread's stack, a word that reads as a return address into a function of ours.
        let heap = Box::new([our_function(), 0, 0, 0]);
        let chain = chain_at(our_function(), heap.as_ptr() as u64, 0);
        assert_eq!(chain, [our_function(), 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_chain_stops_where_the_stack_pointer_does_not_move_up() {
        let stub = Stub::with_frame_pointer();
        // `rbp` points below `rsp`, at a word that reads as a return address into a function of ours.
        let stack = [our_function(), 0, 0, 0, 0, 0, 0, 0];
        std::hint::black_box(&stack);
        let chain = chain_at(stub.page as u64 + 4, stack.as_ptr() as u64 + 32, stack.as_ptr() as u64);
        std::hint::black_box(&stack);
        assert_eq!(chain, [stub.page as u64 + 4, 0, 0, 0, 0, 0]);
    }

    // A leaf function of this module without unwind data, as the title's leaf functions are: `ret`.
    std::arch::global_asm!(".globl leonida_writers_test_leaf", "leonida_writers_test_leaf:", "ret");
    unsafe extern "C" {
        fn leonida_writers_test_leaf();
    }

    #[test]
    fn a_leafs_return_address_is_read_on_a_misaligned_stack() {
        let leaf = leonida_writers_test_leaf as unsafe extern "C" fn() as usize as u64;
        let mut image = 0;
        // SAFETY: looks up the function table entry covering `leaf`, if any.
        let entry = unsafe { RtlLookupFunctionEntry(leaf, &mut image, std::ptr::null_mut()) };
        assert!(entry.is_null(), "the leaf has no unwind data");
        // After a garbage unwind (an odd `rbp`) the stack pointer can be on the stack and not 8-byte aligned. One
        // byte in: the leaf's return address, into a function of ours; then 0.
        let mut stack = [0u64; 4];
        let rsp = stack.as_mut_ptr().cast::<u8>().wrapping_add(1);
        // SAFETY: bytes 1..9 of `stack`.
        unsafe { rsp.cast::<u64>().write_unaligned(our_function()) };
        std::hint::black_box(&stack);
        let chain = chain_at(leaf, rsp as u64, 0);
        std::hint::black_box(&stack);
        assert_eq!(chain, [leaf, our_function(), 0, 0, 0, 0]);
    }

    #[test]
    fn the_stack_is_the_threads_own_to_its_last_word() {
        let (low, high) = (0x1000, 0x2000);
        assert!(on_stack(0x1000, low, high));
        assert!(on_stack(0x1ff8, low, high));
        assert!(!on_stack(0x1ff9, low, high));
        assert!(!on_stack(0xfff, low, high));
        assert!(!on_stack(u64::MAX - 3, low, high));
    }
}
