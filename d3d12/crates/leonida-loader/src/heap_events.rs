//! The title's statements that a range of its graphics heap is written, told to the GPU layer's fed heap
//! (`LEONIDA_EVENT_MEMORY=1` or `=check`, off by default).
//!
//! Each event is a function of the title after which a range of the heap is final: a detour runs the function as it
//! was and then tells the layer the range (`leonida_gpu::fed_heap`; the layer is above this crate, its entries are
//! given with [`set_sink`] by the crate that knows both). The layer takes the heap over only once every detour of
//! the table is placed ([`Sink::hooked`]): a write it is not told of would never reach the card.
//!
//! The events needed, as [`Event`] numbers them: the cache write-back of a range, the flip of the frame heaps (heaps 1
//! to 3 written bottom up, heap 4 the card's own), the transient pages at their release, the kick and the enqueue of
//! a command buffer, the writers of material constants, the record pool's writer, the draw record's writer, and the
//! instance lists the view finish job fills (which excludes `LEONIDA_VIEW_FINISH_GUARD`, a detour of the same job).
//!
//! A hook is an RVA of the 1.0.2.1 image, the function's first whole instructions (the bytes the detour displaces,
//! compared before anything is written) and the offsets of their RIP-relative displacements, as the other detours
//! here. Only those go in the repository: no name of the title's and no disassembly. Every site is checked before
//! any is written, and if one is missing or differs, none is placed: each refusal says `hook … not placed` and the
//! layer keeps the heap as without the switch.
//!
//! The place of seven of the nine is known ([`Located`], in each hook's `known`): the others (the release of transient
//! pages and the material writers) have no single function in the 1.0.2.1 image, and the table says so. A hook gets a
//! [`Site`] only with its detour, which is not written yet, so [`HOOKS`] has no site and the switch places nothing.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `LEONIDA_EVENT_MEMORY=1` (or `=check`): the title's statements are heard and its graphics heap fed by them (the
/// layer reads the same switch).
pub const EVENT_MEMORY_ENV: &str = "LEONIDA_EVENT_MEMORY";

/// What a statement says was written, numbered as `leonida_gpu::fed_heap::written` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Event {
    /// A range written back from the CPU's caches.
    WriteBack = 0,
    /// A frame heap's used part, at the flip.
    Flip = 1,
    /// A transient page, at its release.
    Transient = 2,
    /// A command buffer, at its kick.
    Kick = 3,
    /// A command buffer's entry, at its enqueue.
    Enqueue = 4,
    /// Material constants.
    Material = 5,
    /// A record of the record pool.
    RecordPool = 6,
    /// A draw record.
    DrawRecord = 7,
    /// The instance lists the view finish job filled.
    ViewInstances = 8,
}

/// A named region of the heap the loader found (a frame heap, the transient pool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub name: &'static str,
    pub from: usize,
    pub to: usize,
}

/// The layer's entries.
#[derive(Clone, Copy)]
pub struct Sink {
    /// Whether the layer's switch is on.
    pub on: fn() -> bool,
    /// `placed` of the `wanted` detours are placed: the layer takes the heap over only with all.
    pub hooked: fn(usize, usize),
    /// `[address, address + len)` written, final until the title says otherwise.
    pub written: fn(usize, usize, Event),
    /// `[address, address + len)` is written by the card alone from now on.
    pub cards_own: fn(usize, usize),
    /// The regions found in the heap.
    pub regions: fn(&[Region]),
    /// The transient pages' pool is `[from, to)`.
    pub transient_pool: fn(usize, usize),
    /// The frame heaps were flipped.
    pub flipped: fn(),
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// Gives the layer's entries. Called once, before the title's code runs; a second call is ignored.
pub fn set_sink(sink: Sink) {
    if SINK.set(sink).is_ok() {
        tell();
    }
}

/// Whether the switch asks for the detours: `1` or `check`.
pub fn asked() -> bool {
    std::env::var(EVENT_MEMORY_ENV).is_ok_and(|v| {
        let v = v.trim();
        v == "1" || v.eq_ignore_ascii_case("check")
    })
}

/// Where a hook goes: its offset in the 1.0.2.1 image, the function's first whole instructions, the offsets in them
/// of RIP-relative displacements, our function in its place and where the function as it was is kept.
pub(crate) struct Site {
    pub(crate) rva: usize,
    pub(crate) entry: &'static [u8],
    pub(crate) rip_relative: &'static [usize],
    pub(crate) detour: fn() -> usize,
    pub(crate) as_was: &'static AtomicUsize,
}

/// Where a function is in the 1.0.2.1 image, before it has a detour: the same three facts as a [`Site`] has.
// Read by the placement once a hook gets its detour; until then only the tests read the entry and displacements.
#[allow(dead_code)]
pub(crate) struct Located {
    pub(crate) rva: usize,
    pub(crate) entry: &'static [u8],
    pub(crate) rip_relative: &'static [usize],
}

/// A hook of the table: the event it tells, what the function does (in our words), where the function is if known,
/// and its site once it has a detour.
pub(crate) struct Hook {
    pub(crate) event: Event,
    pub(crate) what: &'static str,
    pub(crate) known: Option<Located>,
    pub(crate) site: Option<Site>,
}

/// The hooks the fed heap needs (see the module's comment). No detour is written yet, so no site.
pub(crate) static HOOKS: [Hook; 9] = [
    Hook { event: Event::WriteBack, what: "the cache write-back of a range", known: Some(Located { rva: 0x04E4_B670, entry: &[0x48, 0x8D, 0x44, 0x0A, 0xFF], rip_relative: &[] }), site: None },
    Hook { event: Event::Flip, what: "the frame heaps' flip", known: Some(Located { rva: 0x0267_84B0, entry: &[0x0F, 0xB6, 0x05, 0x4D, 0x5E, 0x13, 0x05], rip_relative: &[3] }), site: None },
    Hook { event: Event::Transient, what: "the release of transient pages", known: None, site: None },
    Hook { event: Event::Kick, what: "the kick of a command buffer", known: Some(Located { rva: 0x0005_7300, entry: &[0x41, 0x57, 0x41, 0x56, 0x56], rip_relative: &[] }), site: None },
    Hook { event: Event::Enqueue, what: "the enqueue of a command buffer", known: Some(Located { rva: 0x002A_42D0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] }), site: None },
    Hook { event: Event::Material, what: "the writers of material constants", known: None, site: None },
    Hook { event: Event::RecordPool, what: "the record pool's writer", known: Some(Located { rva: 0x04F3_F640, entry: &[0x41, 0x56, 0x56, 0x57, 0x53], rip_relative: &[] }), site: None },
    Hook { event: Event::DrawRecord, what: "the draw record's writer", known: Some(Located { rva: 0x035A_3B80, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] }), site: None },
    Hook { event: Event::ViewInstances, what: "the view finish job's instance lists", known: Some(Located { rva: 0x0003_1890, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] }), site: None },
];

/// Detours placed, and whether placement was tried (`usize::MAX`: not yet).
static PLACED: AtomicUsize = AtomicUsize::new(usize::MAX);

/// The layer told how many detours are placed, once both the sink and the placement are there.
fn tell() {
    let placed = PLACED.load(Ordering::Acquire);
    if placed == usize::MAX {
        return;
    }
    if let Some(sink) = SINK.get()
        && (sink.on)()
    {
        (sink.hooked)(placed, HOOKS.len());
    }
}

/// Places the detours for the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and the
/// build is 1.0.2.1. Returns whether all were placed (none is placed otherwise).
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    // SAFETY: as ours.
    let placed = unsafe { place_if(asked(), base, hash, &HOOKS) };
    if asked() {
        PLACED.store(placed, Ordering::Release);
        tell();
    }
    placed == HOOKS.len()
}

/// [`place`], with the switch's answer and the table given; the number of detours placed (0 or all).
///
/// # Safety
/// As [`place`], for every site of `hooks`.
unsafe fn place_if(asked: bool, base: usize, hash: &blake3::Hash, hooks: &[Hook]) -> usize {
    if !asked {
        return 0;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{EVENT_MEMORY_ENV}: not the 1.0.2.1 executable; the graphics heap is kept as without the switch");
        return 0;
    }
    // Every site is checked before any is written.
    let mut refused = 0;
    for hook in hooks {
        match &hook.site {
            None => {
                let place = hook.known.as_ref().map_or_else(|| "none known".to_string(), |k| format!("function at {:#x}, no detour yet", k.rva));
                tracing::warn!("{EVENT_MEMORY_ENV}: hook {} ({:?}) not placed: no site of this build ({place})", hook.what, hook.event);
                refused += 1;
            }
            // SAFETY: the site lies in the mapped image (as ours); only read.
            Some(site) if !unsafe { entry_is(base + site.rva, site.entry) } => {
                tracing::warn!(
                    "{EVENT_MEMORY_ENV}: hook {} ({:?}) not placed: its first bytes at {:#x} are not the ones named",
                    hook.what,
                    hook.event,
                    base + site.rva
                );
                refused += 1;
            }
            Some(_) => {}
        }
    }
    if refused > 0 {
        tracing::warn!("{EVENT_MEMORY_ENV}: {refused} of {} hooks missing; none placed, the graphics heap is kept as without the switch", hooks.len());
        return 0;
    }
    let mut placed = 0;
    for (hook, site) in hooks.iter().filter_map(|h| h.site.as_ref().map(|s| (h, s))) {
        // SAFETY: the entry's bytes are compared by `detour` before it writes; no title code runs yet.
        match unsafe { crate::detour::detour(base + site.rva, site.entry, site.rip_relative, (site.detour)(), site.as_was) } {
            Ok(()) => placed += 1,
            Err(e) => {
                // A detour already written stays: it tells a layer that, with one missing, takes nothing over.
                tracing::warn!("{EVENT_MEMORY_ENV}: hook {} ({:?}) not placed: {e}", hook.what, hook.event);
            }
        }
    }
    placed
}

/// Whether the bytes at `at` are `entry`.
///
/// # Safety
/// `[at, at + entry.len())` is readable.
unsafe fn entry_is(at: usize, entry: &[u8]) -> bool {
    // SAFETY: as ours.
    unsafe { std::slice::from_raw_parts(at as *const u8, entry.len()) == entry }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hash of the 1.0.2.1 build's prefix.
    fn build_hash() -> blake3::Hash {
        let hex = format!("b99f876b74d4a77f{}", "0".repeat(48));
        blake3::Hash::from_hex(hex).expect("64 hex digits")
    }

    #[test]
    fn the_table_names_every_event_once_in_order() {
        for (i, hook) in HOOKS.iter().enumerate() {
            assert_eq!(hook.event as usize, i, "{}", hook.what);
        }
    }

    #[test]
    fn sites_named_are_whole_displaced_prologues_with_their_displacements_inside() {
        for site in HOOKS.iter().filter_map(|h| h.site.as_ref()) {
            assert!((5..=15).contains(&site.entry.len()));
            assert!(site.rip_relative.iter().all(|&at| at + 4 <= site.entry.len()));
        }
    }

    #[test]
    fn the_places_known_are_whole_prologues_and_distinct() {
        let mut seen = Vec::new();
        for hook in &HOOKS {
            let Some(at) = &hook.known else { continue };
            assert!((5..=15).contains(&at.entry.len()), "{}", hook.what);
            assert!(at.rip_relative.iter().all(|&o| o + 4 <= at.entry.len()), "{}", hook.what);
            assert!(!seen.contains(&at.rva), "{}: a place named twice", hook.what);
            seen.push(at.rva);
        }
        // The release of transient pages and the material writers have no single function.
        let missing: Vec<_> = HOOKS.iter().filter(|h| h.known.is_none()).map(|h| h.event).collect();
        assert_eq!(missing, [Event::Transient, Event::Material]);
    }

    #[test]
    fn nothing_is_placed_while_off() {
        let image = [0u8; 64];
        // SAFETY: nothing is read or written: off returns first.
        assert_eq!(unsafe { place_if(false, image.as_ptr() as usize, &build_hash(), &HOOKS) }, 0);
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let image = [0u8; 64];
        let other = blake3::hash(b"another build");
        // SAFETY: nothing is read or written: the hash is refused first.
        assert_eq!(unsafe { place_if(true, image.as_ptr() as usize, &other, &HOOKS) }, 0);
    }

    static AS_WAS: AtomicUsize = AtomicUsize::new(0);
    fn ours() -> usize {
        0
    }

    #[test]
    fn with_one_hook_missing_none_is_placed() {
        let mut code = vec![0x90u8; 64];
        code[..5].copy_from_slice(&[0x41, 0x57, 0x41, 0x56, 0x53]);
        let before = code.clone();
        let hooks = [
            Hook {
                event: Event::WriteBack,
                what: "a function of ours",
                known: None,
                site: Some(Site { rva: 0, entry: &[0x41, 0x57, 0x41, 0x56, 0x53], rip_relative: &[], detour: ours, as_was: &AS_WAS }),
            },
            Hook { event: Event::Flip, what: "a function with no site", known: None, site: None },
        ];
        // SAFETY: a buffer of ours; one hook has no site, so nothing is written.
        assert_eq!(unsafe { place_if(true, code.as_ptr() as usize, &build_hash(), &hooks) }, 0);
        assert_eq!(code, before);
    }

    #[test]
    fn with_one_entry_differing_none_is_placed() {
        let code = vec![0x90u8; 64];
        let before = code.clone();
        let hooks = [Hook {
            event: Event::Kick,
            what: "a function of ours",
            known: None,
            site: Some(Site { rva: 0, entry: &[0x41, 0x57, 0x41, 0x56, 0x53], rip_relative: &[], detour: ours, as_was: &AS_WAS }),
        }];
        // SAFETY: a buffer of ours; the bytes differ, so nothing is written.
        assert_eq!(unsafe { place_if(true, code.as_ptr() as usize, &build_hash(), &hooks) }, 0);
        assert_eq!(code, before);
    }

    #[test]
    fn the_switch_reads_one_and_check() {
        // The parse alone (the environment is the process's).
        let parse = |v: &str| v.trim() == "1" || v.trim().eq_ignore_ascii_case("check");
        assert!(parse("1") && parse(" CHECK ") && !parse("0") && !parse("on"));
    }
}
