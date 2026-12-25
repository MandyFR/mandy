//! Copies of depth textures into their colour twins ([`crate::resource::Twin`])
//! that wait until a command needs them (`LEONIDA_TWIN_COPY_LATE`).
//!
//! Where a barrier of the title's takes a depth texture into unordered access,
//! its twin is given what the texture holds: the shaders behind it may read the
//! twin, or write a part of it only. Some do neither. A pass that brings a shadow
//! map to twice its size writes every texel and reads none, and one that writes
//! the depth plane of a texture with a stencil plane never looks at the stencil
//! plane, whose twin was filled for it and copied back behind it unchanged.
//!
//! With the switch on, the copy is not recorded at the barrier: the list's
//! [`Recorder`] owes it ([`Recorder::owe_twin`]), and records it ahead of the
//! next command that may read or write a texture ([`Recorder::textures_written`],
//! which every command but barriers and state goes through, a new one somewhere
//! in the crate included). Until then nothing has read the twin and nothing has
//! written the depth texture, which the title's barrier has in the layout the
//! copy reads it in, behind all that wrote it: the copy gives the twin the same
//! as at the barrier. It is left out for good in two cases alone:
//! - the command is a dispatch of a program known to store every texel of the
//!   twin, whatever it finds there ([`Reach::Covers`]);
//! - the title takes the texture out of unordered access, all of it by one entry
//!   that keeps its contents, and no command since could have reached the twin
//!   ([`ahead_of`]): it holds nothing the texture has not, so the copy back is
//!   left out too.
//!
//! In between, a program known to have unordered access to textures by fixed
//! entries of its tables only ([`Reach::Viewed`]) leaves the copies waiting that
//! are for none of them. Every other program counts as reaching all of them.
//! Only textures of one mip and one slice wait: of others, barriers and views may
//! name a part. What this file knows of a program is what its code does, read
//! once and tried on a card (`tests` below, and the coverage run in the notes of
//! the change); a program replaced by hand-written code is not known.
//!
//! The idea, of copies given at the first need, and three of the programs' reach
//! are another port's (`docs/credits.md`, GPL-3.0-or-later); how they wait here is
//! this layer's own.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;

use super::Recorder;
use crate::host::HostList;
use crate::resource::{HostTexture, Twin};

/// `LEONIDA_TWIN_COPY_LATE` (off unless asked for).
pub(crate) fn late() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_TWIN_COPY_LATE");
        if on {
            tracing::info!("depth textures: their twins are given what they hold at the first need (LEONIDA_TWIN_COPY_LATE)");
        }
        on
    })
}

/// A copy a list owes: depth texture `depth` into the colour twin of `twin`.
pub(super) struct Due {
    depth: Arc<HostTexture>,
    twin: Arc<Twin>,
}

impl Due {
    pub(super) fn is_of(&self, twin: &Arc<Twin>) -> bool {
        Arc::ptr_eq(&self.twin, twin)
    }

    /// Whether the twin stands for a stencil plane.
    fn stencil(&self) -> bool {
        self.twin.through.is_some()
    }

    fn size(&self) -> [u32; 2] {
        // SAFETY: a live texture.
        let d = unsafe { self.twin.colour.texture.GetDesc() };
        [u32::try_from(d.Width).unwrap_or(u32::MAX), d.Height]
    }

    /// Records the copy on `list`, as `HostList::twin_copy` does at the barrier:
    /// the twin from its resting state (unordered access) and back, the depth
    /// texture in the common layout.
    pub(super) fn give(&self, list: &Recorder) {
        COUNTS[GIVEN].fetch_add(1, Ordering::Relaxed);
        crate::resource::TWINS[3].fetch_add(1, Ordering::Relaxed);
        let (rest, dest) = (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_DEST);
        let colour = &self.twin.colour.texture;
        // SAFETY (all below): an open list and live resources, held by the list until
        // it is reset (`HostList::holds_twin`, `HostList::stated`).
        unsafe { list.ResourceBarrier(&[crate::host::transition(colour, rest, dest)]) };
        match &self.twin.through {
            None => unsafe { list.CopyResource(colour, &self.depth.texture) },
            Some(through) => self.give_stencil(list, through),
        }
        unsafe { list.ResourceBarrier(&[crate::host::transition(colour, dest, rest)]) };
    }

    /// The stencil plane into its twin, through the twin's buffer: one mip and one
    /// slice. The plane's subresource follows the depth plane's.
    fn give_stencil(&self, list: &Recorder, through: &ID3D12Resource) {
        let Some(row) = self.twin.through_rows.first() else { return };
        let place = |texture: &ID3D12Resource, index: u32| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index },
        };
        let placed = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(through) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *row },
        };
        let (common, source, dest) =
            (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: as in `give`; the buffer was made as big as the footprint, and rests
        // in the common state between copies.
        unsafe {
            list.ResourceBarrier(&[crate::host::transition(through, common, dest)]);
            list.CopyTextureRegion(&placed, 0, 0, 0, &place(&self.depth.texture, 1), None);
            list.ResourceBarrier(&[crate::host::transition(through, dest, source)]);
            list.CopyTextureRegion(&place(&self.twin.colour.texture, 0), 0, 0, 0, &placed, None);
            list.ResourceBarrier(&[crate::host::transition(through, source, common)]);
        }
    }
}

/// Whether the subresources `sub` a barrier names are all of a texture of one mip
/// and one slice, of `shape` (mips, slices, planes).
fn whole_of_one(sub: [u32; 6], shape: [u32; 3]) -> bool {
    let [mips, slices, planes] = shape;
    if (mips, slices) != (1, 1) {
        return false;
    }
    sub == super::WHOLE || super::twins::plane_range(sub, shape) == Some([0, 1, 0, 1, 0, planes])
}

/// Behind a barrier of the title's that takes the subresources `sub` of `depth`
/// into unordered access: whether the copy into `twin` is owed from here
/// (`HostList::twin_in` is not to be called).
pub(super) fn wait(list: &HostList, depth: &Arc<HostTexture>, twin: &Arc<Twin>, sub: [u32; 6]) -> bool {
    if !late() || !whole_of_one(sub, depth.shape()) {
        return false;
    }
    // (The depth plane's twin alone is drawn back by its range: [`out_unreached`].)
    if twin.through.is_some() && !(twin.through_rows.len() == 1 && super::twins::plane_ranges()) {
        return false;
    }
    // The pass recorder reads twins ahead of the commands it takes.
    #[cfg(feature = "diagnostics")]
    if crate::passrec::on() {
        return false;
    }
    // Two that are equal are not copied (`super::twins`).
    if super::twin_pair(depth, twin, sub).is_some_and(|pair| list.list.twins().covers(pair)) {
        return false;
    }
    if list.list.owes_twin(twin) {
        // Taken in twice, with no way out between.
        list.list.give_twins();
        return false;
    }
    list.holds_twin(twin);
    COUNTS[ASKED].fetch_add(1, Ordering::Relaxed);
    say();
    list.list.owe_twin(Due { depth: depth.clone(), twin: twin.clone() });
    true
}

/// Ahead of all that the title's call `read` records on `list`: the copies owed that
/// cannot wait behind it are recorded; those of textures it takes out of unordered
/// access whole, which no command reached, are forgotten, and their entries' places
/// in `read.twins` given back: `HostList::twin_out` has nothing to give there but
/// the depth plane's twin.
pub(super) fn ahead_of(list: &HostList, read: &super::Read) -> Vec<usize> {
    let mut unreached = Vec::new();
    if !list.list.owes_twins() {
        return unreached;
    }
    if read.unread {
        list.list.give_twins();
        return unreached;
    }
    list.list.settle_twins(|due| {
        let named = read.says.iter().filter(|says| Arc::ptr_eq(&read.copies[says.0], &due.depth)).count();
        if named == 0 {
            // A call that gives memory of the alias pool to another texture may take this one's.
            let taken = due.depth.pooled()
                && read.textures.iter().zip(&read.says).any(|(t, says)| super::discards(t) && read.copies[says.0].pooled());
            return if taken { Step::Give } else { Step::Keep };
        }
        let out = read.twins.iter().position(|(into, at, twin, sub)| {
            !into && due.is_of(twin) && Arc::ptr_eq(&read.copies[*at], &due.depth) && whole_of_one(*sub, due.depth.shape())
        });
        match out {
            Some(at) if named == 1 => {
                unreached.push(at);
                COUNTS[UNREACHED].fetch_add(1, Ordering::Relaxed);
                Step::Drop
            }
            _ => Step::Give,
        }
    });
    unreached
}

/// The copy back of an entry [`ahead_of`] gave: none of a depth texture with one
/// plane; of one with a stencil plane, the depth plane's twin alone, which a
/// dispatch may have written.
pub(super) fn out_unreached(list: &HostList, depth: &Arc<HostTexture>, twin: &Arc<Twin>) {
    if twin.plane.is_some() {
        list.twin_out(depth, twin, [0, 1, 0, 1, 0, 1]);
    }
}

/// What becomes of a copy owed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Keep,
    Give,
    Drop,
}

/// What a dispatch of a program reaches of the twins of depth textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// The one its table has an unordered view of at this root parameter and entry,
    /// and no other; it stores every texel within so many of a thread group's in x
    /// and y, from the first texel on, and reads none.
    Covers { slot: u8, entry: u32, group: [u32; 2] },
    /// Those its table has unordered views of at this root parameter, from entry
    /// `first` to `last`, and no other.
    Viewed { slot: u8, first: u32, last: u32 },
}

/// The compute programs whose reach is known, by hash, in order.
const REACH: &[(&str, Reach)] = &[
    // Scene tiles by material: writes the depth plane of the scene's depth texture (each pixel's material).
    ("bad01f53f53248e5", Reach::Viewed { slot: 1, first: 3, last: 10 }),
    // A shadow map brought to twice its size: each thread of 16x16 stores the four texels of its own 2x2, in the slice
    // its constants say (a texture whose copy waits has one).
    ("ec982aaadc623a49", Reach::Covers { slot: 0, entry: 1, group: [32, 32] }),
];

fn reach_of(hash: &str) -> Option<Reach> {
    REACH.binary_search_by(|(known, _)| (*known).cmp(hash)).ok().map(|i| REACH[i].1)
}

/// Whether an unordered view of a depth texture, described by `desc` (none: the
/// resource's own), is of its stencil plane: plane 1, or a stencil view's format (22,
/// 47). (`crate::descriptor::host` shows such a view the colour twin, any other the
/// depth plane's.)
fn of_stencil(desc: Option<&[u32; 10]>) -> bool {
    const TEXTURE2D: u32 = 4;
    const TEXTURE2D_ARRAY: u32 = 5;
    let Some(words) = desc else { return false };
    // (The format, the dimension, then the union, aligned to 8: mip, plane; or mip, first
    // slice, slices, plane.)
    let plane = match words[1] {
        TEXTURE2D => words[3],
        TEXTURE2D_ARRAY => words[5],
        _ => 0,
    };
    plane == 1 || matches!(crate::resource::pc_format(words[0]), 22 | 47)
}

/// Whether such a view is of the first mip and slice, all there is of a texture whose
/// copy waits.
fn of_the_first(desc: Option<&[u32; 10]>) -> bool {
    const TEXTURE2D: u32 = 4;
    const TEXTURE2D_ARRAY: u32 = 5;
    desc.is_none_or(|words| match words[1] {
        TEXTURE2D => words[2] == 0,
        TEXTURE2D_ARRAY => words[2] == 0 && words[3] == 0,
        _ => false,
    })
}

/// Ahead of a direct dispatch of `groups` thread groups of program `hash`, with copies
/// owed on `list`: those it may need are recorded, one it writes over whole is
/// forgotten. True where the others wait on behind it ([`Recorder::twins_aside`]);
/// false where nothing is known of the program: the dispatch has them all recorded.
/// `view`: the title's view at a root parameter's table and entry, as an unordered one:
/// its resource's twin, and its description.
pub(crate) fn ahead_of_dispatch<'a>(
    list: &HostList,
    hash: &str,
    groups: [u32; 3],
    view: impl Fn(u8, u32) -> Option<(Option<&'a Arc<Twin>>, Option<[u32; 10]>)>,
) -> bool {
    let Some(reach) = reach_of(hash) else { return false };
    match reach {
        Reach::Covers { slot, entry, group } => {
            // (A view that is not there, or of no kind known: nothing is known.)
            let Some((twin, desc)) = view(slot, entry) else { return false };
            let Some(twin) = twin else { return true };
            list.list.settle_twins(|due| {
                if !due.is_of(twin) {
                    return Step::Keep;
                }
                let covered = !due.stencil()
                    && of_the_first(desc.as_ref())
                    && groups[2] == 1
                    && covers(due.size(), group, groups);
                COUNTS[COVERED].fetch_add(u64::from(covered), Ordering::Relaxed);
                if covered { Step::Drop } else { Step::Give }
            });
        }
        Reach::Viewed { slot, first, last } => {
            let mut seen: Vec<(&Arc<Twin>, bool)> = Vec::new();
            for entry in first..=last {
                let Some((twin, desc)) = view(slot, entry) else { return false };
                seen.extend(twin.map(|twin| (twin, of_stencil(desc.as_ref()))));
            }
            list.list.settle_twins(|due| {
                // The colour twin is a stencil plane's where there is one, and then the depth
                // plane has a twin of its own.
                let reached = seen.iter().any(|(twin, stencil)| due.is_of(twin) && (!due.stencil() || *stencil));
                if reached { Step::Give } else { Step::Keep }
            });
        }
    }
    true
}

fn covers(size: [u32; 2], group: [u32; 2], groups: [u32; 3]) -> bool {
    (0..2).all(|d| size[d] <= group[d].saturating_mul(groups[d]))
}

/// Since the last line of the log: copies owed at a barrier; of them, recorded after
/// all; left out as a dispatch wrote all of the twin; left out with the copy back, as
/// nothing reached the twin.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const ASKED: usize = 0;
const GIVEN: usize = 1;
const COVERED: usize = 2;
const UNREACHED: usize = 3;
/// The frame of that line.
static SAID_AT: AtomicU64 = AtomicU64::new(0);
/// The frames between two lines.
const LINE_FRAMES: u64 = 1800;

fn say() {
    let (now, last) = (crate::queue::presented(), SAID_AT.load(Ordering::Relaxed));
    if now >= last + LINE_FRAMES && SAID_AT.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        let [asked, given, covered, unreached] =
            COUNTS.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / (now - last) as f64);
        tracing::info!(
            "twin copies that wait (LEONIDA_TWIN_COPY_LATE), per frame: {asked:.2} put off, {given:.2} recorded at the first \
             need, {covered:.2} left out as a dispatch wrote the whole twin, {unreached:.2} left out with the copy back"
        );
    }
}

#[cfg(test)]
mod device_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_of_a_texture_of_one_mip_and_slice_waits() {
        let whole = super::super::WHOLE;
        assert!(whole_of_one(whole, [1, 1, 1]));
        assert!(whole_of_one(whole, [1, 1, 2]));
        assert!(whole_of_one([0, 1, 0, 1, 0, 1], [1, 1, 1]));
        assert!(whole_of_one([0, 1, 0, 1, 0, 2], [1, 1, 2]));
        assert!(!whole_of_one([0, 1, 0, 1, 0, 1], [1, 1, 2]), "one plane of two");
        assert!(!whole_of_one([0, 1, 0, 1, 1, 1], [1, 1, 2]), "the other plane");
        assert!(!whole_of_one(whole, [2, 1, 1]));
        assert!(!whole_of_one(whole, [1, 6, 1]));
    }

    #[test]
    fn a_dispatch_covers_what_its_groups_reach() {
        assert!(covers([4096, 4096], [32, 32], [128, 128, 1]));
        assert!(covers([4095, 1], [32, 32], [128, 1, 1]));
        assert!(!covers([4097, 4096], [32, 32], [128, 128, 1]));
        assert!(!covers([4096, 4096], [32, 32], [128, 127, 1]));
        assert!(!covers([1, 1], [32, 32], [0, 1, 1]), "no group");
    }

    #[test]
    fn the_known_programs_are_in_order() {
        assert!(REACH.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(REACH.iter().all(|(hash, _)| hash.len() == 16 && reach_of(hash).is_some()));
        assert!(reach_of("0000000000000000").is_none());
    }

    #[test]
    fn a_view_of_the_stencil_plane_is_told_from_one_of_the_depth_plane() {
        // R16_UINT, TEXTURE2D, mip 0, plane 0.
        let mut words = [57, 4, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(!of_stencil(Some(&words)) && of_the_first(Some(&words)));
        words[3] = 1;
        assert!(of_stencil(Some(&words)));
        words[3] = 0;
        words[0] = 47;
        assert!(of_stencil(Some(&words)));
        words[2] = 1;
        assert!(!of_the_first(Some(&words)));
        assert!(!of_stencil(None) && of_the_first(None));
        // TEXTURE2DARRAY: mip, first slice, slices, plane.
        let mut words = [57, 5, 0, 0, 1, 0, 0, 0, 0, 0];
        assert!(!of_stencil(Some(&words)) && of_the_first(Some(&words)));
        words[5] = 1;
        assert!(of_stencil(Some(&words)));
        words[3] = 1;
        assert!(!of_the_first(Some(&words)));
    }
}
