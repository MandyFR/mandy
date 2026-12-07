//! Diagnostics (bisection build): a census of the title's view slots whose record names a mip handle
//! (`crate::mips`), at the periodic line, at most once every [`EVERY_MS`].
//!
//! The host's shader-visible view heaps are walked in place, slot by slot up to the host heap's title slots (their
//! records read through the kernel in runs, so a page the title unmapped reads as not there). Each slot whose record
//! names a mip handle is compared with what shows it: the host slot's made key and kept texture
//! (`HostHeap::census_slot`), the object the descriptor was last written with and the view words it was last made
//! with (`crate::shows::census`), and the registry's entry for the handle (`crate::texevents::census_peek`, which counts
//! nothing). A slot is classed ([`Class`]); the first [`NAMED`] of each class but the good one are named by slot index
//! and handle (generation and index), and a null one by the path that last made it null (`HostHeap::note_nulled`).
//! Nothing is made, written or counted elsewhere.

/// The census runs at most this often.
const EVERY_MS: u64 = 5000;
/// Slots named per class.
const NAMED: usize = 16;

/// What a title slot naming a mip handle shows, against the registry's entry for the handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    /// The entry's texture, made from the record the slot holds.
    Entry,
    /// Nothing, while the entry's texture is there.
    Null,
    /// Another texture than the entry's.
    Stale,
    /// Made from another record than the one the slot holds.
    OtherRecord,
    /// Kept on what it showed by a hold, to be made again (`REMADE_AWAY`).
    RemadeAway,
    /// The registry has no texture for the record, by why ([`MISSES`]).
    Miss(usize),
}

/// The registry's misses, by [`crate::texevents::Miss`] and a texture the host has not made.
pub(super) const MISSES: [&str; 5] = ["no entry", "another description", "no memory", "creation view", "texture not made"];

/// What the census sees of one slot.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seen {
    /// The record's key (generation and view index) and the key the host slot was made from.
    pub(super) key: u64,
    pub(super) made: u64,
    /// The object the descriptor was last written with (0: none, a null view).
    pub(super) shown: usize,
    /// The registry's texture for the record (0: not made by the host), or why it has none ([`MISSES`]).
    pub(super) entry: Result<usize, usize>,
}

/// The [`Class`] of what a slot shows. `remade_away`: the host's key for a slot kept by a hold.
pub(super) fn class(seen: &Seen, remade_away: u64) -> Class {
    let entry = match seen.entry {
        Err(miss) => return Class::Miss(miss),
        Ok(0) => return Class::Miss(MISSES.len() - 1),
        Ok(texture) => texture,
    };
    if seen.made == remade_away {
        Class::RemadeAway
    } else if seen.made == 0 || seen.shown == 0 {
        Class::Null
    } else if seen.made != seen.key {
        Class::OtherRecord
    } else if seen.shown == entry {
        Class::Entry
    } else {
        Class::Stale
    }
}

/// The index of `miss` in [`MISSES`].
fn miss_index(miss: crate::texevents::Miss) -> usize {
    use crate::texevents::Miss;
    match miss {
        Miss::NoEntry => 0,
        Miss::Other => 1,
        Miss::NoMemory => 2,
        Miss::Creation => 3,
    }
}

/// A mip handle by its generation and index (the bits `crate::mips` gives them), for the names: no address.
fn handle_name(handle: u64) -> String {
    format!("g{} i{:#x}", (handle >> 24) & 0xffff, handle & 0xff_ffff)
}

/// A title slot naming a mip handle, as the walk found it.
struct Found {
    index: u32,
    key: u64,
    view: super::View,
    handle: u64,
}

/// The counts and names of one census.
#[derive(Default)]
struct Tally {
    looked: u64,
    heaps: u32,
    unreadable: u64,
    handles: u64,
    entry: u64,
    differs: u64,
    unrecorded: u64,
    kept_other: u64,
    null: u64,
    null_by: [u64; super::host::nulled::NAMES.len()],
    stale: u64,
    stale_waiting: u64,
    other: u64,
    away: u64,
    misses: [u64; MISSES.len()],
    named: [Vec<String>; 6],
}

/// The named classes, in the line's order.
const NAMED_CLASSES: [&str; 6] = ["null", "another texture", "another record", "REMADE_AWAY", "no texture", "description differs"];

impl Tally {
    fn name(&mut self, class: usize, what: impl FnOnce() -> String) {
        if self.named[class].len() < NAMED {
            let what = what();
            self.named[class].push(what);
        }
    }
}

/// Once every [`EVERY_MS`] at most, from the periodic line with event memory: the census, on one info line.
pub(crate) fn run() {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms().max(1);
    let last = LAST.load(Relaxed);
    if last != 0 && now.saturating_sub(last) < EVERY_MS {
        return;
    }
    LAST.store(now, Relaxed);
    let began = std::time::Instant::now();
    let mut t = Tally::default();
    {
        let heaps = super::SHADER_HEAPS.read().unwrap_or_else(|e| e.into_inner());
        for &(_, _, at) in heaps.iter() {
            // SAFETY: registered heaps stay alive until `Heap::drop`, which takes the `SHADER_HEAPS` lock held here.
            let heap = unsafe { &*(at as *const super::Heap) };
            if heap.samplers() {
                continue;
            }
            let Some(Some(host)) = heap.host.get() else { continue };
            t.heaps += 1;
            let found = walk(heap, host.count(), &mut t);
            for batch in found.chunks(1024) {
                tally(host, batch, &mut t);
            }
        }
    }
    let ms = began.elapsed().as_secs_f64() * 1e3;
    let by: Vec<String> = super::host::nulled::NAMES
        .iter()
        .zip(t.null_by)
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name} {n}"))
        .collect();
    let misses: Vec<String> = MISSES.iter().zip(t.misses).map(|(name, n)| format!("{name} {n}")).collect();
    let named: Vec<String> =
        NAMED_CLASSES.iter().zip(&t.named).map(|(class, names)| format!("{class} [{}]", names.join(", "))).collect();
    tracing::info!(
        "mip handle slots census ({ms:.1} ms, at most every {} s): title slots looked at {} in {} view heaps ({} pages \
         not readable), naming a mip handle {}: showing the entry {} (its view's words differ from the ones made now \
         {}, not recorded {}; the slot keeps another texture {}); null with the texture there {} (last made null by: \
         {}); another texture {} ({} with a newer one waiting); made from another record {}; kept by a hold \
         (REMADE_AWAY) {}; no texture in the registry: {}; first {} named: {}",
        EVERY_MS / 1000,
        t.looked,
        t.heaps,
        t.unreadable,
        t.handles,
        t.entry,
        t.differs,
        t.unrecorded,
        t.kept_other,
        t.null,
        if by.is_empty() { "none".to_owned() } else { by.join(", ") },
        t.stale,
        t.stale_waiting,
        t.other,
        t.away,
        misses.join(", "),
        NAMED,
        named.join("; "),
    );
}

/// The title slots of `heap` below `count` whose record names a mip handle: their records read through the kernel
/// in runs (a run that fails is read page by page, and a page that fails counted).
fn walk(heap: &super::Heap, count: u32, t: &mut Tally) -> Vec<Found> {
    const RUN: u32 = 4096;
    const PAGE: usize = 4096;
    let Some(step) = super::increment(heap.desc.kind) else { return Vec::new() };
    let step = step as usize;
    let count = count.min(heap.desc.count);
    let mut found = Vec::new();
    let mut bytes = vec![0u8; RUN as usize * step];
    let mut first = 0u32;
    while first < count {
        let n = RUN.min(count - first);
        let start = heap.start as usize + first as usize * step;
        let len = n as usize * step;
        let run = &mut bytes[..len];
        if !crate::host::read_into(start as *const u8, run) {
            // Page by page: what is there is read, what is not stays zeros (no record).
            run.fill(0);
            let mut at = 0;
            while at < len {
                let to = ((start + at) / PAGE * PAGE + PAGE - start).min(len);
                if !crate::host::read_into((start + at) as *const u8, &mut run[at..to]) {
                    run[at..to].fill(0);
                    t.unreadable += 1;
                }
                at = to;
            }
        }
        for k in 0..n as usize {
            t.looked += 1;
            let word = |w: usize| {
                let at = k * step + 4 * w;
                u32::from_le_bytes([run[at], run[at + 1], run[at + 2], run[at + 3]])
            };
            if word(0) != super::VIEW_TAG {
                continue;
            }
            let (i, generation) = (word(1), word(2));
            let Some(view) = super::view_at(i, generation) else { continue };
            if let Some(handle) = crate::texevents::mip_handle_of(&view) {
                found.push(Found { index: first + k as u32, key: u64::from(generation) << 32 | u64::from(i), view, handle });
            }
        }
        first += n;
    }
    found
}

/// Classes `batch` (slots of `host`'s heap) into `t`.
fn tally(host: &super::host::HostHeap, batch: &[Found], t: &mut Tally) {
    use windows::core::Interface;
    let views: Vec<super::View> = batch.iter().map(|f| f.view.clone()).collect();
    let peeks = crate::texevents::census_peek(&views);
    let slots: Vec<(u64, usize, u8, usize)> = batch.iter().map(|f| host.census_slot(f.index)).collect();
    let cpus: Vec<usize> = slots.iter().map(|s| s.3).collect();
    let shown = crate::shows::census(&cpus);
    for (((f, peek), &(made, kept, by, _)), &(object, words)) in batch.iter().zip(&peeks).zip(&slots).zip(&shown) {
        t.handles += 1;
        let texture = match &peek.found {
            Ok((hosted, _)) => Ok(hosted.made().map_or(0, |r| r.as_raw() as usize)),
            Err(miss) => Err(miss_index(*miss)),
        };
        let seen = Seen { key: f.key, made, shown: object, entry: texture };
        let name = || format!("slot {} {}", f.index, handle_name(f.handle));
        match class(&seen, super::host::REMADE_AWAY) {
            Class::Entry => {
                t.entry += 1;
                if kept != object {
                    t.kept_other += 1;
                }
                let now = match &peek.found {
                    Ok((hosted, words)) => hosted.made().and_then(|r| super::host::census_view_words(r, words)),
                    Err(_) => None,
                };
                match (words, now) {
                    (0, _) => t.unrecorded += 1,
                    (w, Some(now)) if w == crate::shows::view_hash(&now) => {}
                    _ => {
                        t.differs += 1;
                        t.name(5, name);
                    }
                }
            }
            Class::Null => {
                t.null += 1;
                if let Some(n) = t.null_by.get_mut(usize::from(by)) {
                    *n += 1;
                }
                let why = super::host::nulled::NAMES.get(usize::from(by)).copied().unwrap_or("?");
                t.name(0, || format!("{} by {why}", name()));
            }
            Class::Stale => {
                t.stale += 1;
                t.stale_waiting += u64::from(peek.waiting);
                t.name(1, || format!("{}{}", name(), if peek.waiting { " (newer waiting)" } else { "" }));
            }
            Class::OtherRecord => {
                t.other += 1;
                t.name(2, name);
            }
            Class::RemadeAway => {
                t.away += 1;
                t.name(3, name);
            }
            Class::Miss(miss) => {
                if let Some(n) = t.misses.get_mut(miss) {
                    *n += 1;
                }
                t.name(4, || format!("{} ({})", name(), MISSES.get(miss).copied().unwrap_or("?")));
            }
        }
    }
}

/// How a making of one of the registry's views went (`HostHeap::mirror`, [`count_making`]).
#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    /// Left null for a draw to make (a placed view made at the title's write, not for a draw).
    Later,
    /// Made of the registry's texture (`make_event_found`).
    Made,
    /// The registry had no texture for it (or the host could not show it): null.
    Missed,
    /// Kept on what it showed by a hold (`crate::texevents::hold`).
    Kept,
}

/// The makings of the registry's views since the last line, by [`Outcome`] (made: at a write, for a draw), of any
/// view and of a mip handle's.
static MAKINGS: [[std::sync::atomic::AtomicU64; 2]; 5] = [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; 5];
/// The heap texture pass's slots since the last line: passed over as unmapped at a mip handle, at title memory;
/// a mip handle's made through the registry (`LEONIDA_EVM_CUT=handle_now`), and one not made so (looked at again).
static PASS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// The cell of [`MAKINGS`] of `outcome`.
fn making_cell(outcome: Outcome, for_draw: bool) -> usize {
    match outcome {
        Outcome::Later => 0,
        Outcome::Made if for_draw => 2,
        Outcome::Made => 1,
        Outcome::Missed => 3,
        Outcome::Kept => 4,
    }
}

/// A making of `view`, one of the registry's (`for_draw`: for a draw, else at a write), went as `outcome`.
pub(crate) fn count_making(outcome: Outcome, for_draw: bool, view: &super::View) {
    use std::sync::atomic::Ordering::Relaxed;
    let cell = &MAKINGS[making_cell(outcome, for_draw)];
    cell[0].fetch_add(1, Relaxed);
    if crate::texevents::mip_handle_of(view).is_some() {
        cell[1].fetch_add(1, Relaxed);
    }
}

/// The heap texture pass passed over a slot whose placed view's address is not mapped: a mip handle, or not.
pub(crate) fn pass_unmapped(handle: bool) {
    PASS[usize::from(!handle)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The heap texture pass made a mip handle's slot through the registry (`LEONIDA_EVM_CUT=handle_now`), or did
/// not (`made` false: no texture yet, or kept by a hold).
pub(crate) fn pass_made_handle_now(made: bool) {
    PASS[2 + usize::from(!made)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The counts of [`MAKINGS`] now, for a test.
#[cfg(test)]
pub(crate) fn makings_now() -> [[u64; 2]; 5] {
    std::array::from_fn(|i| std::array::from_fn(|j| MAKINGS[i][j].load(std::sync::atomic::Ordering::Relaxed)))
}

/// The periodic line with event memory: [`MAKINGS`] and [`PASS`] per frame since the last one, on one info line.
pub(crate) fn makings_line(frames: f64) {
    use std::sync::atomic::Ordering::Relaxed;
    let m: [[f64; 2]; 5] = std::array::from_fn(|i| std::array::from_fn(|j| MAKINGS[i][j].swap(0, Relaxed) as f64 / frames));
    let p: [f64; 4] = std::array::from_fn(|i| PASS[i].swap(0, Relaxed) as f64 / frames);
    tracing::info!(
        "registry views' makings per frame (of a mip handle's in brackets): left null for a draw {:.2} ({:.2}); made \
         of the registry's texture at a write {:.2} ({:.2}), for a draw {:.2} ({:.2}); the registry had none {:.2} \
         ({:.2}); kept by a hold {:.2} ({:.2}); heap texture pass, slots passed over as unmapped: at a mip handle \
         {:.2}, at title memory {:.2}; mip handle slots it made through the registry (LEONIDA_EVM_CUT=handle_now) \
         {:.2}, not made so, looked at again {:.2}",
        m[0][0],
        m[0][1],
        m[1][0],
        m[1][1],
        m[2][0],
        m[2][1],
        m[3][0],
        m[3][1],
        m[4][0],
        m[4][1],
        p[0],
        p[1],
        p[2],
        p[3],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY: u64 = u32::MAX as u64;
    const KEY: u64 = 7 << 32 | 3;

    fn seen(made: u64, shown: usize, entry: Result<usize, usize>) -> Seen {
        Seen { key: KEY, made, shown, entry }
    }

    /// A slot is classed by the registry first (a miss, or a texture not made), then by what the host made it of:
    /// kept by a hold, nothing, another record; then by what its descriptor shows: the entry's texture or another.
    /// Red before: every slot was taken for the entry's.
    #[test]
    fn a_slot_is_classed_against_the_registry_and_what_its_descriptor_shows() {
        assert_eq!(class(&seen(KEY, 0x100, Ok(0x100)), AWAY), Class::Entry);
        assert_eq!(class(&seen(0, 0, Ok(0x100)), AWAY), Class::Null);
        assert_eq!(class(&seen(KEY, 0, Ok(0x100)), AWAY), Class::Null, "made, but the descriptor shows nothing");
        assert_eq!(class(&seen(KEY, 0x200, Ok(0x100)), AWAY), Class::Stale);
        assert_eq!(class(&seen(9 << 32 | 3, 0x100, Ok(0x100)), AWAY), Class::OtherRecord);
        assert_eq!(class(&seen(AWAY, 0x200, Ok(0x100)), AWAY), Class::RemadeAway);
        assert_eq!(class(&seen(KEY, 0x100, Err(3)), AWAY), Class::Miss(3));
        assert_eq!(class(&seen(KEY, 0x100, Ok(0)), AWAY), Class::Miss(4), "a texture the host has not made");
    }
}
