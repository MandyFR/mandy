//! Which depth textures and colour twins ([`crate::resource::Twin`]) hold the
//! same at a point of a list, so that a copy between the two that changes
//! nothing is not recorded again. Taken over (whose it is: `docs/credits.md`,
//! GPL-3.0-or-later): the pairs, what a copy covers and the strips left of one.
//!
//! A copy makes both sides equal, whichever way it goes. They stay so until a
//! command of the list may write a texture. There every place that records a
//! command says so; here the list's [`super::Recorder`] does, at each command
//! that is not a barrier: a new one somewhere in the crate is counted without
//! knowing of this file. What writes no texture is let through by name
//! ([`super::Recorder::keeping`]): the layer's copies into its own constants, its
//! own textures' transitions, and the title's dispatches whose shader stores to
//! no image. A barrier that discards a texture ends it too. Nothing is carried
//! from one list to the next.
//!
//! With `LEONIDA_TWIN_READ_HOLD` ([`read_hold`], off unless asked for) a pair is
//! held where the barrier that took the depth texture out of unordered access
//! left it in a layout that holds reads alone ([`super::left_read_only`]). There
//! the title can write neither: not the depth texture, which no command writes
//! in such a layout, and not the twin, which its shaders write in the depth
//! texture's unordered access layout only. So a held pair also stays equal
//! through the title's own draws and dispatches (`crate::draw`), and through
//! those alone: every other command ends it as it ends the rest, and the next
//! barrier that names the depth texture lets go of it. A depth texture in the
//! alias pool's heap is never held, nor one a shader of ours draws beside
//! (`crate::shader_replace`).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TwinSync {
    depth: usize,
    colour: usize,
    mips: [u32; 2],
    slices: [u32; 2],
    /// The title's barriers have all of it in a layout nothing writes it in
    /// ([`TwinSyncTracker::hold`]).
    held: bool,
    /// It is known only for having been held: a draw or dispatch of the title's
    /// was recorded since the copy, which ends the pairs that are not.
    saved: bool,
}

impl TwinSync {
    pub(crate) fn for_copy(depth: usize, colour: usize, sub: [u32; 6], shape: [u32; 3], has_plane_pass: bool) -> Option<Self> {
        // Where there is also a depth plane pass, equality of the copied
        // stencil plane says nothing about the depth plane.
        let [mips, slices, planes] = shape;
        if has_plane_pass || mips == 0 || slices == 0 {
            return None;
        }
        let [first_mip, mip_count, first_slice, slice_count, first_plane, plane_count] = sub;
        let (mips, slices) = if sub == super::WHOLE {
            ([0, mips], [0, slices])
        } else if planes != 1 {
            return None;
        } else if mip_count == 0 {
            // With NumMipLevels zero, the first field is a flat index.
            let (mip, slice) = (first_mip % mips, first_mip / mips);
            if slice >= slices {
                return None;
            }
            ([mip, mip + 1], [slice, slice + 1])
        } else {
            let end_mip = first_mip.checked_add(mip_count)?;
            let end_slice = first_slice.checked_add(slice_count)?;
            if end_mip > mips || end_slice > slices || slice_count == 0 || first_plane != 0 || plane_count != 1 {
                return None;
            }
            ([first_mip, end_mip], [first_slice, end_slice])
        };
        Some(Self { depth, colour, mips, slices, held: false, saved: false })
    }

    fn covers(self, next: Self) -> bool {
        self.depth == next.depth
            && self.colour == next.colour
            && self.mips[0] <= next.mips[0]
            && next.mips[1] <= self.mips[1]
            && self.slices[0] <= next.slices[0]
            && next.slices[1] <= self.slices[1]
    }

    // A copy makes both sides equal, independent of its direction.
    // Grow that proof only by a single adjacent or overlapping strip.
    // A hole, an L shape or two uncovered ends requires the original copy.
    fn extend(self, next: Self) -> Option<(Self, [u32; 6])> {
        if self.depth != next.depth || self.colour != next.colour {
            return None;
        }
        // (The strip is another barrier's: where that left it is not known here.)
        let mut union = Self { held: false, ..self };
        let mut strip = next;
        let (old, new, span, needed) = if self.mips == next.mips {
            (self.slices, next.slices, &mut union.slices, &mut strip.slices)
        } else if self.slices == next.slices {
            (self.mips, next.mips, &mut union.mips, &mut strip.mips)
        } else {
            return None;
        };
        if old[0] <= new[0] && new[0] <= old[1] && old[1] < new[1] {
            span[1] = new[1];
            needed[0] = old[1];
        } else if new[0] < old[0] && old[0] <= new[1] && new[1] <= old[1] {
            span[0] = new[0];
            needed[1] = old[0];
        } else {
            return None;
        }
        let [m, end_m] = strip.mips;
        let [s, end_s] = strip.slices;
        Some((union, [m, end_m - m, s, end_s - s, 0, 1]))
    }

    pub(crate) fn is_whole(self, [mips, slices, planes]: [u32; 3]) -> bool {
        planes == 1 && self.mips == [0, mips] && self.slices == [0, slices]
    }
}

/// `LEONIDA_TWIN_VERSIONING` (on by default): a depth texture and its twin that
/// are equal already are not copied again. Off, every copy the title's barriers
/// ask for is made.
pub(crate) fn versioning() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_TWIN_VERSIONING"))
}

/// `LEONIDA_TWIN_STRIPS` (on by default, with [`versioning`]): of a copy whose
/// mips or slices are equal in part, only the rest is copied.
pub(crate) fn strips() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_TWIN_STRIPS"))
}

/// `LEONIDA_PLANE_RANGES` (on by default): a range of a depth texture with a
/// stencil plane is copied too, not only the whole of it.
pub(crate) fn plane_ranges() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PLANE_RANGES"))
}

/// `LEONIDA_TWIN_READ_HOLD` (off unless asked for; with [`versioning`]): a pair
/// whose depth texture the title's barriers left in a layout that holds reads
/// alone stays equal through the title's draws and dispatches (the module's
/// notes).
pub(crate) fn read_hold() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_TWIN_READ_HOLD"))
}

/// With [`read_hold`], since the last line of the log: the copies the title's
/// barriers asked for; those left out between two that were equal already;
/// those left out between two known to be equal only for being held; and those
/// between two that are never known to be (a plane's twin, a range of planes).
static ASKED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The frame of that line.
static SAID_AT: AtomicU64 = AtomicU64::new(0);
/// The frames between two lines.
const LINE_FRAMES: u64 = 600;

/// With [`read_hold`], ahead of a copy the title's barriers ask for, between
/// the textures of `pair` (none: never known to be equal), on a list where
/// `equal` are: counted for the log's line, which is written here every
/// [`LINE_FRAMES`] frames.
pub(crate) fn asked(pair: Option<TwinSync>, equal: &TwinSyncTracker) {
    let kind = equal.kind(pair);
    ASKED[0].fetch_add(1, Ordering::Relaxed);
    if kind != 0 {
        ASKED[kind].fetch_add(1, Ordering::Relaxed);
    }
    let (now, last) = (crate::queue::presented(), SAID_AT.load(Ordering::Relaxed));
    if now >= last + LINE_FRAMES && SAID_AT.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        let frames = (now - last) as f64;
        let [asked, equal, held, never] = ASKED.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames);
        tracing::info!(
            "twin copies asked per frame {asked:.2}: {equal:.2} left out between two equal already \
             (LEONIDA_TWIN_VERSIONING), {held:.2} more as the depth texture was read-only since the last copy \
             (LEONIDA_TWIN_READ_HOLD), {:.2} copied, {never:.2} of them a plane's twin, which is never left out",
            asked - equal - held,
        );
    }
}

/// Up to 8 pairs that are equal at once on one list.
#[derive(Default, Debug, Clone)]
pub(crate) struct TwinSyncTracker {
    entries: Vec<TwinSync>,
}

impl TwinSyncTracker {
    const CAP: usize = 8;

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn covers(&self, next: TwinSync) -> bool {
        self.entries.iter().any(|e| e.covers(next))
    }

    pub(crate) fn extend(&self, next: TwinSync) -> Option<(TwinSync, [u32; 6])> {
        self.entries.iter().find_map(|e| e.extend(next))
    }

    pub(crate) fn record(&mut self, entry: TwinSync) {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| e.depth == entry.depth && e.colour == entry.colour)
        {
            *slot = entry;
            return;
        }
        if self.entries.len() >= Self::CAP {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }

    pub(crate) fn invalidate_resource(&mut self, raw: usize) {
        self.entries.retain(|e| e.depth != raw && e.colour != raw);
    }

    /// Which of [`ASKED`] a copy between the textures of `pair` counts as beside
    /// the first: 0 for one that is made.
    fn kind(&self, pair: Option<TwinSync>) -> usize {
        match pair.map(|pair| self.entries.iter().find(|e| e.covers(pair))) {
            None => 3,
            Some(None) => 0,
            Some(Some(known)) => 1 + usize::from(known.saved),
        }
    }

    /// The title's barriers left the subresources of `within` (a pair, with all
    /// that one of them names) in a layout that holds reads alone: the pair that
    /// is equal there and nowhere else is held. Whether one is.
    pub(crate) fn hold(&mut self, within: TwinSync) -> bool {
        let known = self.entries.iter_mut().find(|e| within.covers(**e));
        known.map(|e| e.held = true).is_some()
    }

    /// A barrier names the texture `raw`: its pairs are held no longer (they stay
    /// equal as any other does). Whether one was.
    pub(crate) fn let_go(&mut self, raw: usize) -> bool {
        let mut any = false;
        for e in self.entries.iter_mut().filter(|e| e.depth == raw && e.held) {
            (e.held, any) = (false, true);
        }
        any
    }

    /// No pair is held any longer.
    pub(crate) fn let_go_all(&mut self) {
        self.entries.iter_mut().for_each(|e| e.held = false);
    }

    /// Whether a pair is held.
    pub(crate) fn holds(&self) -> bool {
        self.entries.iter().any(|e| e.held)
    }

    /// A draw or dispatch of the title's was recorded: only the held pairs are
    /// still equal.
    pub(crate) fn keep_held(&mut self) {
        self.entries.retain_mut(|e| {
            e.saved |= e.held;
            e.held
        });
    }
}

/// The mips, slices and planes `sub` (a barrier's range, as the title gave it)
/// names of a texture of this shape; none where it is not all inside it. A count
/// may be `u32::MAX`, all that remain.
pub(crate) fn plane_range(sub: [u32; 6], [mips, slices, planes]: [u32; 3]) -> Option<[u32; 6]> {
    let stride = mips.checked_mul(slices)?;
    if stride == 0 || planes == 0 {
        return None;
    }
    if sub == super::WHOLE {
        return Some([0, mips, 0, slices, 0, planes]);
    }
    if sub[1] == 0 {
        let index = sub[0];
        return (index / stride < planes).then_some([
            index % mips,
            1,
            index % stride / mips,
            1,
            index / stride,
            1,
        ]);
    }
    let mut sub = sub;
    for (range, end) in sub.chunks_exact_mut(2).zip([mips, slices, planes]) {
        if range[1] == u32::MAX {
            range[1] = end.saturating_sub(range[0]);
        }
        if range[1] == 0 || range[0].checked_add(range[1])? > end {
            return None;
        }
    }
    Some(sub)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_twin_copy_covers_only_contained_subresources_of_the_same_pair() {
        let whole = super::super::WHOLE;
        let shape = [3, 4, 1];
        let region = [1, 2, 1, 2, 0, 1];
        let flat = [5, 0, 0, 0, 0, 0];
        let pair = |sub| TwinSync::for_copy(1, 2, sub, shape, false).unwrap();
        let synced = pair(region);
        assert!(pair([0, 3, 0, 4, 0, 1]).is_whole(shape));
        assert!(!synced.is_whole(shape));
        assert!(!pair(whole).is_whole([3, 4, 2]));
        assert!(pair(whole).covers(synced));
        assert!(synced.covers(pair(flat)));
        assert_eq!(pair(flat), pair([2, 1, 1, 1, 0, 1]));
        assert!(!synced.covers(pair([2, 1, 1, 3, 0, 1])));
        assert!(!synced.covers(pair([0, 1, 1, 1, 0, 1])));
        assert!(!synced.covers(pair(whole)));
        assert!(!synced.covers(TwinSync::for_copy(3, 2, flat, shape, false).unwrap()));
        assert!(!synced.covers(TwinSync::for_copy(1, 3, flat, shape, false).unwrap()));
        assert!(TwinSync::for_copy(1, 2, whole, shape, true).is_none());
        assert!(TwinSync::for_copy(1, 2, flat, [3, 4, 2], false).is_none());
        assert!(TwinSync::for_copy(1, 2, [12, 0, 0, 0, 0, 0], shape, false).is_none());
        assert!(TwinSync::for_copy(1, 2, [0, 1, 0, 1, 1, 1], shape, false).is_none());
        let one = |sub| TwinSync::for_copy(1, 2, sub, [1, 1, 1], false);
        assert_eq!(one(whole), one([0; 6]));
        assert_eq!(one(whole), one([0, 1, 0, 1, 0, 1]));
    }

    #[test]
    fn twin_sync_tracker_preserves_unrelated_pairs_and_extends_strips() {
        let shape = [2, 4, 1];
        let a_part = TwinSync::for_copy(10, 20, [0, 2, 0, 2, 0, 1], shape, false).unwrap();
        let a_more = TwinSync::for_copy(10, 20, [0, 2, 1, 2, 0, 1], shape, false).unwrap();
        let b_whole = TwinSync::for_copy(30, 40, super::super::WHOLE, shape, false).unwrap();
        let mut tracker = TwinSyncTracker::default();
        tracker.record(a_part);
        tracker.record(b_whole);
        assert!(tracker.covers(a_part));
        assert!(tracker.covers(b_whole));
        // Extending pair A leaves pair B untouched and only requests uncovered slice 2.
        let (union, strip) = tracker.extend(a_more).expect("adjacent slice strip extends");
        assert_eq!(strip, [0, 2, 2, 1, 0, 1]);
        tracker.record(union);
        assert!(tracker.covers(a_more));
        assert!(tracker.covers(b_whole));
        // Invalidating an unrelated color RT (99) preserves both pairs; invalidating depth 10 drops only pair A.
        tracker.invalidate_resource(99);
        assert!(tracker.covers(a_more));
        assert!(tracker.covers(b_whole));
        tracker.invalidate_resource(10);
        assert!(!tracker.covers(a_more));
        assert!(tracker.covers(b_whole));
    }

    #[test]
    fn a_pair_is_held_inside_what_the_barrier_names_and_until_it_grows() {
        let (whole, shape) = (super::super::WHOLE, [1, 4, 1]);
        let pair = |sub| TwinSync::for_copy(1, 2, sub, shape, false).unwrap();
        let (two, more) = (pair([0, 1, 0, 2, 0, 1]), pair([0, 1, 1, 2, 0, 1]));
        let other = TwinSync::for_copy(10, 20, whole, shape, false).unwrap();
        let mut tracker = TwinSyncTracker::default();
        tracker.record(two);
        tracker.record(other);
        // Another pair's barrier, and one that names less than is equal, hold nothing of it.
        assert!(!tracker.hold(TwinSync::for_copy(1, 20, whole, shape, false).unwrap()));
        assert!(!tracker.hold(pair([0, 1, 0, 1, 0, 1])) && !tracker.holds());
        assert!(tracker.hold(two) && tracker.holds());
        // What a copy leaves out for it counts as equal already until a draw was recorded.
        assert_eq!([Some(two), Some(more), None].map(|p| tracker.kind(p)), [1, 0, 3]);
        // Grown by a strip another barrier names, it is held no longer.
        let (union, strip) = tracker.extend(more).unwrap();
        assert_eq!(strip, [0, 1, 2, 1, 0, 1]);
        tracker.record(union);
        assert!(!tracker.holds() && tracker.covers(more));
        // A barrier that names all of it holds it; a draw of the title's leaves it alone.
        assert!(tracker.hold(pair(whole)));
        tracker.keep_held();
        assert!(tracker.covers(two) && tracker.covers(more) && !tracker.covers(other));
        assert_eq!([Some(more), Some(other)].map(|p| tracker.kind(p)), [2, 0]);
        // Let go of by a barrier that names its depth texture, it is equal as any other is.
        assert!(!tracker.let_go(2) && !tracker.let_go(10) && tracker.let_go(1));
        assert!(!tracker.holds() && !tracker.let_go(1) && tracker.covers(more));
        assert_eq!(tracker.kind(Some(more)), 2);
        // The next copy between the two knows nothing of that.
        tracker.record(two);
        assert_eq!(tracker.kind(Some(two)), 1);
        tracker.keep_held();
        assert!(tracker.is_empty());
    }

    #[test]
    fn plane_pass_decodes_flat_stencil_and_partial_mips() {
        let shape = [4, 3, 2];
        assert_eq!(plane_range([18, 0, 0, 0, 0, 0], shape), Some([2, 1, 1, 1, 1, 1]));
        let partial = [1, 2, 2, 1, 0, 2];
        assert_eq!(plane_range(partial, shape), Some(partial));
        assert_eq!(plane_range(super::super::WHOLE, shape), Some([0, 4, 0, 3, 0, 2]));
        assert_eq!(plane_range([3, 2, 0, 1, 0, 1], shape), None);
    }

    #[test]
    fn all_that_remain_of_a_plane_are_counted_to_its_end() {
        let shape = [4, 3, 2];
        assert_eq!(plane_range([1, u32::MAX, 0, u32::MAX, 0, 1], shape), Some([1, 3, 0, 3, 0, 1]));
        assert_eq!(plane_range([4, u32::MAX, 0, 1, 0, 1], shape), None);
    }
}
