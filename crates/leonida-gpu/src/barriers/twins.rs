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

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TwinSync {
    depth: usize,
    colour: usize,
    mips: [u32; 2],
    slices: [u32; 2],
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
        Some(Self { depth, colour, mips, slices })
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
        let mut union = self;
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
