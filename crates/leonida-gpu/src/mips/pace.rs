//! A burst of streamed textures spread over some frames (`LEONIDA_MIPS_PACED`, off).
//!
//! The title counts the textures it makes finer in a frame, not their bytes nor those another road brings: a drive has
//! frames with 300 to 2,000 textures exchanged where about 110 are usual, and most of its long frames are among them
//! (RTX 4070 Laptop: 59 % of the long ones, 6 % of the others). Each has its copies recorded, its slots made again and
//! its bytes carried over the bus in front of one submission.
//!
//! With the switch a frame's submissions together take a share, [`BYTES`] or [`TEXTURES`], and leave the rest to the
//! next. What may be left is only what nothing shows yet: finer levels of a handle that goes on showing its texture
//! until the copies are sent (`crate::texevents::handle_shows`). Everything else goes at once, as without it:
//!
//! - a handle's first texture, one that is shown from the exchange on, coarser levels (their memory is wanted back)
//!   and what replaces a texture loaded whole, which the title may read back;
//! - and with it whatever is tied to it: the things to do are parted into groups that share no texture and no handle,
//!   and a group goes whole or stays whole, in its order. So no texture is read before it is filled, shown before its
//!   copies, or exchanged out of turn.
//!
//! The oldest group goes first, and a frame always sends one. While something is left the share grows by one with every
//! second frame, so that a burst of 2,000 is through in six frames, none with more than three shares, and a demand that lasts is met.
//! With no new frame for [`FRAME_AT_MOST`] (a load) the time counts as one.
//!
//! The limit in bytes and the groups are after a GPL-3.0-or-later port (docs/credits.md); the limit in textures, the
//! growing share and the code are Leonida's.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::Op;
use crate::turns::Switch;

static PACED: Switch = Switch::off_by_default("LEONIDA_MIPS_PACED");

/// A frame's share: so many bytes of uploads, so many textures exchanged.
const BYTES: u64 = 48 << 20;
const TEXTURES: u32 = 192;
/// The longest a frame counts as one.
const FRAME_AT_MOST: Duration = Duration::from_millis(250);

/// Whether ops can be held in this run.
fn ever() -> bool {
    PACED.ever_on()
}

/// What waits for a submission: the ops in the order queued, and which of them may not be left for a later one.
pub(super) struct Waiting {
    ops: Vec<Op>,
    /// The places in `ops` of those that go with the next drain. Empty without the switch.
    now: Vec<usize>,
    /// Those an earlier drain left: before `ops` in the order.
    left: Vec<Op>,
    frame: Frame,
}

/// What this frame's drains have taken.
struct Frame {
    number: u64,
    since: Option<Instant>,
    bytes: u64,
    textures: u32,
    /// Whether the frame before left something, and for how many frames in a row that has been so.
    left: bool,
    behind: u32,
}

impl Waiting {
    pub(super) const fn new() -> Self {
        Self {
            ops: Vec::new(),
            now: Vec::new(),
            left: Vec::new(),
            frame: Frame { number: 0, since: None, bytes: 0, textures: 0, left: false, behind: 0 },
        }
    }

    pub(super) fn extend(&mut self, ops: impl IntoIterator<Item = Op>) {
        self.ops.extend(ops);
    }

    /// The last op queued goes with the next drain, and all that is tied to it.
    pub(super) fn last_goes_now(&mut self) {
        if ever() && !self.ops.is_empty() {
            self.now.push(self.ops.len() - 1);
        }
    }

    /// What the submission about to start takes, in order.
    pub(super) fn take(&mut self) -> Vec<Op> {
        if !ever() {
            return std::mem::take(&mut self.ops);
        }
        self.take_at(PACED.on(), crate::frame::current(), Instant::now())
    }

    fn take_at(&mut self, paced: bool, frame: u64, at: Instant) -> Vec<Op> {
        self.frame.turns(frame, at);
        let fresh = std::mem::take(&mut self.ops);
        let now = std::mem::take(&mut self.now);
        if fresh.is_empty() && self.left.is_empty() {
            return fresh;
        }
        let before = self.left.len();
        let mut ops = std::mem::take(&mut self.left);
        ops.extend(fresh);
        if !paced {
            self.frame.left = false;
            return ops;
        }
        let mut items: Vec<Item> = ops.iter().map(Item::of).collect();
        now.iter().for_each(|&i| items[before + i].now = true);
        let goes = self.frame.share(&items);
        let mut taken = Vec::with_capacity(ops.len());
        for (op, goes) in ops.into_iter().zip(goes) {
            if goes { taken.push(op) } else { self.left.push(op) }
        }
        self.frame.left = !self.left.is_empty();
        note(&self.left, frame);
        taken
    }
}

/// What the pacing looks at of an op.
#[derive(Clone, Debug, Default)]
struct Item {
    /// The textures and the handle it names: addresses, and the handle's number, which has a bit no address has ([`super::HANDLE`]).
    names: [u64; 2],
    bytes: u64,
    shows: bool,
    now: bool,
}

impl Item {
    fn of(op: &Op) -> Self {
        let texture = |t: &Arc<crate::texevents::Hosted>| Arc::as_ptr(t) as usize as u64;
        match op {
            Op::Upload { into, copies, .. } => {
                let bytes = copies.iter().map(|(_, f)| bytes_of(f)).sum();
                Self { names: [texture(into); 2], bytes, ..Self::default() }
            }
            Op::Copy { from, into, .. } => Self { names: [texture(from), texture(into)], ..Self::default() },
            Op::Shows { handle, hosted } => {
                Self { names: [*handle, texture(hosted)], shows: true, ..Self::default() }
            }
        }
    }
}

/// The bytes of a subresource in its upload buffer.
fn bytes_of(f: &windows::Win32::Graphics::Direct3D12::D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> u64 {
    let f = &f.Footprint;
    // (Blocks of four rows: the block-compressed formats' numbers.)
    let rows = if matches!(f.Format.0, 70..=84 | 94..=99) { f.Height.div_ceil(4) } else { f.Height };
    u64::from(f.RowPitch) * u64::from(rows) * u64::from(f.Depth.max(1))
}

impl Frame {
    /// A drain of frame `number`: whether anything is counted anew.
    fn turns(&mut self, number: u64, at: Instant) {
        if self.number == number && self.since.is_some_and(|since| at.duration_since(since) < FRAME_AT_MOST) {
            return;
        }
        self.behind = if self.left { self.behind + 1 } else { 0 };
        (self.number, self.since, self.bytes, self.textures) = (number, Some(at), 0, 0);
    }

    /// Which of `items` go with this drain.
    fn share(&mut self, items: &[Item]) -> Vec<bool> {
        let shares = 1 + self.behind / 2;
        let (most_bytes, most_textures) = (BYTES * u64::from(shares), TEXTURES * shares);
        let of = groups(items);
        #[derive(Clone, Copy, Default)]
        struct Group {
            bytes: u64,
            textures: u32,
            now: bool,
            goes: Option<bool>,
        }
        let mut all = vec![Group::default(); items.len()];
        for (item, &g) in items.iter().zip(&of) {
            all[g].bytes += item.bytes;
            all[g].textures += u32::from(item.shows);
            all[g].now |= item.now;
        }
        // Those that may not wait first: they count as well.
        for g in all.iter_mut().filter(|g| g.now) {
            g.goes = Some(true);
            self.bytes += g.bytes;
            self.textures += g.textures;
        }
        // The rest by the place of its first op: the oldest first. Once one stays, all behind it do.
        let mut full = false;
        for &g in &of {
            let group = &mut all[g];
            if group.goes.is_some() {
                continue;
            }
            let first = self.bytes == 0 && self.textures == 0;
            let fits = self.bytes + group.bytes <= most_bytes && self.textures + group.textures <= most_textures;
            full |= !(first || fits);
            group.goes = Some(!full);
            if !full {
                self.bytes += group.bytes;
                self.textures += group.textures;
            }
        }
        of.iter().map(|&g| all[g].goes == Some(true)).collect()
    }
}

/// Of each item the place of the first one it is tied to, by the names they share.
fn groups(items: &[Item]) -> Vec<usize> {
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut up: Vec<usize> = (0..items.len()).collect();
    let mut by_name: HashMap<u64, usize> = HashMap::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        for name in item.names {
            let other = *by_name.entry(name).or_insert(i);
            let (a, b) = (root(&mut up, i), root(&mut up, other));
            up[a.max(b)] = a.min(b);
        }
    }
    (0..items.len()).map(|i| root(&mut up, i)).collect()
}

/// The ops left, said now and then.
fn note(left: &[Op], frame: u64) {
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static MOST: AtomicU64 = AtomicU64::new(0);
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let textures = left.iter().filter(|op| matches!(op, Op::Shows { .. })).count() as u64;
    if textures == 0 || LAST.swap(frame, Relaxed) == frame {
        return;
    }
    let most = MOST.fetch_max(textures, Relaxed).max(textures);
    let n = LEFT.fetch_add(1, Relaxed) + 1;
    if crate::perf_flags::worth_saying(n) {
        tracing::info!(
            frames = n,
            textures,
            most,
            "streamed textures: frames that left some of a burst to the next (LEONIDA_MIPS_PACED)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handle's exchange: its upload, the levels it keeps, and what it shows.
    fn exchange(handle: u64, from: u64, into: u64, bytes: u64) -> [Item; 3] {
        [
            Item { names: [into; 2], bytes, ..Item::default() },
            Item { names: [from, into], ..Item::default() },
            Item { names: [1 << 62 | handle, into], shows: true, ..Item::default() },
        ]
    }

    fn fresh() -> Frame {
        Frame { number: 0, since: None, bytes: 0, textures: 0, left: false, behind: 0 }
    }

    #[test]
    fn a_group_goes_whole_and_the_oldest_first() {
        let mut items = Vec::new();
        for i in 0..5 {
            items.extend(exchange(i, 100 + i, 200 + i, 20 << 20));
        }
        // 48 MB: two of 20, and the third stays with all behind it.
        assert_eq!(fresh().share(&items), [[true; 6].as_slice(), &[false; 9]].concat());
        // A small one behind it does not pass it: levels come in their order.
        let small = exchange(9, 109, 209, 1);
        items.extend(small);
        assert_eq!(fresh().share(&items)[15..], [false; 3]);
    }

    #[test]
    fn what_is_shown_at_once_takes_all_it_is_tied_to_along() {
        let mut items: Vec<Item> = (0..400).flat_map(|i| exchange(i, 1000 + i, 5000 + i, 0)).collect();
        // Handle 399 goes on to another texture made of the one that waits, which a new handle shows at once.
        items.extend(exchange(399, 5399, 9000, 0));
        items.push(Item { names: [1 << 62 | 777, 9000], shows: true, now: true, ..Item::default() });
        let goes = fresh().share(&items);
        assert!(goes[399 * 3..].iter().all(|&g| g), "the chain of handle 399");
        // (Its three textures count: 189 of the others.)
        assert_eq!(goes[..399 * 3].iter().filter(|&&g| g).count(), 189 * 3);
    }

    #[test]
    fn one_larger_than_the_share_goes_alone_and_a_frame_counts_all_its_drains() {
        let at = Instant::now();
        let big: Vec<Item> = (0..2).flat_map(|i| exchange(i, 10 + i, 20 + i, 100 << 20)).collect();
        let mut frame = fresh();
        frame.turns(1, at);
        assert_eq!(frame.share(&big), [true, true, true, false, false, false]);
        frame.turns(1, at);
        assert_eq!(frame.share(&big[3..]), [false; 3], "the same frame");
        frame.turns(2, at);
        assert_eq!(frame.share(&big[3..]), [true; 3]);
        // A load that begins no frame.
        frame.turns(2, at + FRAME_AT_MOST);
        assert_eq!(frame.share(&big[..3]), [true; 3]);
    }

    #[test]
    fn a_burst_is_through_in_six_frames() {
        let mut items: Vec<Item> = (0..2000).flat_map(|i| exchange(i, 10_000 + i, 20_000 + i, 0)).collect();
        let (mut frame, at) = (fresh(), Instant::now());
        let mut sent = Vec::new();
        for n in 1.. {
            frame.turns(n, at);
            let goes = frame.share(&items);
            sent.push(goes.iter().filter(|&&g| g).count() / 3);
            let mut goes = goes.iter();
            items.retain(|_| !goes.next().unwrap());
            frame.left = !items.is_empty();
            if items.is_empty() {
                break;
            }
        }
        assert_eq!(sent, [192, 192, 384, 384, 576, 272]);
        frame.turns(7, at);
        assert_eq!(frame.behind, 0, "the share is the usual one again");
    }

    #[test]
    fn items_that_share_nothing_are_apart() {
        let items: Vec<Item> = [[1, 2], [3, 4], [2, 5], [6, 6], [5, 3]]
            .map(|names| Item { names, ..Item::default() })
            .to_vec();
        assert_eq!(groups(&items), [0, 0, 0, 3, 0]);
    }
}
