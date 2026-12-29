//! A burst of streamed textures spread over some frames (`LEONIDA_MIPS_PACED`).
//!
//! The title counts the textures it makes finer in a frame, not their bytes nor those another road brings: a drive has
//! frames with 300 to 2,000 textures exchanged where about 110 are usual, and most of its long frames are among them
//! (RTX 4070 Laptop: 59 % of the long ones, 6 % of the others). Each has its copies recorded, its slots made again and
//! its bytes carried over the bus in front of one submission.
//!
//! A frame's submissions together take [`BYTES`] of uploads and leave the rest to the next. What may be left is only what
//! nothing shows yet: finer levels of a handle that goes on showing its texture until the copies are sent
//! (`crate::texevents::handle_shows`). Everything else goes at once:
//!
//! - a handle's first texture, one that is shown from the exchange on, coarser levels (their memory is wanted back)
//!   and what replaces a texture loaded whole, which the title may read back;
//! - and with it whatever is tied to it: the things to do are parted into groups that share no texture and no handle,
//!   and a group goes whole or stays whole, in its order. So no texture is read before it is filled, shown before its
//!   copies, or exchanged out of turn;
//! - what has no bytes to bring: copies on the card alone cost the bus nothing.
//!
//! The oldest group goes first, and those behind one that does not fit fill what is left of the share. One group a frame may
//! go past the share: the oldest, if the frame has sent nothing else or an op of it has waited [`FRAMES_AT_MOST`] frames.
//! With no new frame for [`FRAME_AT_MOST`] (a load) the time counts as one.
//!
//! All of it is after a GPL-3.0-or-later port (docs/credits.md), its numbers too. `LEONIDA_MIPS_PACED=0`: every op at every
//! drain.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::Op;
use crate::turns::Switch;

static PACED: Switch = Switch::on_by_default("LEONIDA_MIPS_PACED");

/// A frame's share of upload bytes. (The title counts textures: 20 of 16 MB leave over seven frames.)
const BYTES: u64 = 48 << 20;
/// The frames an op waits before its group may go past the share, one such group a frame.
const FRAMES_AT_MOST: u32 = 3;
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
    /// Those an earlier drain left, with the frames each has waited: before `ops` in the order.
    left: Vec<(Op, u32)>,
    frame: Frame,
}

/// What this frame's drains have taken.
struct Frame {
    number: u64,
    since: Option<Instant>,
    bytes: u64,
}

impl Waiting {
    pub(super) const fn new() -> Self {
        Self {
            ops: Vec::new(),
            now: Vec::new(),
            left: Vec::new(),
            frame: Frame { number: 0, since: None, bytes: 0 },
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
        let turned = self.frame.turns(frame, at);
        let fresh = std::mem::take(&mut self.ops);
        let now = std::mem::take(&mut self.now);
        if fresh.is_empty() && self.left.is_empty() {
            return fresh;
        }
        let before = self.left.len();
        let left = self.left.drain(..).map(|(op, waited)| (op, waited + u32::from(turned)));
        let ops: Vec<(Op, u32)> = left.chain(fresh.into_iter().map(|op| (op, 0))).collect();
        if !paced {
            return ops.into_iter().map(|(op, _)| op).collect();
        }
        // (Late at a frame's first drain alone: one late group a frame.)
        let mut items: Vec<Item> = ops.iter().map(|(op, waited)| Item::of(op, turned && *waited >= FRAMES_AT_MOST)).collect();
        now.iter().for_each(|&i| items[before + i].now = true);
        let goes = self.frame.share(&items);
        let mut taken = Vec::with_capacity(ops.len());
        for ((op, waited), goes) in ops.into_iter().zip(goes) {
            if goes { taken.push(op) } else { self.left.push((op, waited)) }
        }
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
    /// It goes with this drain.
    now: bool,
    /// It has waited its most.
    late: bool,
}

impl Item {
    fn of(op: &Op, late: bool) -> Self {
        // (Something may read it already, or a handle has it as it is.)
        let now = |t: &Arc<crate::texevents::Hosted>| t.ready() || t.rest() != crate::texevents::shader_read();
        let texture = |t: &Arc<crate::texevents::Hosted>| Arc::as_ptr(t) as usize as u64;
        match op {
            Op::Upload { into, copies, .. } => {
                let bytes = copies.iter().map(|(_, f)| bytes_of(f)).sum();
                Self { names: [texture(into); 2], bytes, now: now(into), late }
            }
            Op::Copy { from, into, .. } => Self { names: [texture(from), texture(into)], bytes: 0, now: now(into), late },
            Op::Shows { handle, hosted } => {
                Self { names: [*handle, texture(hosted)], bytes: 0, now: now(hosted), late }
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
    /// A drain of frame `number`: whether it is the frame's first, from which on its bytes are counted anew.
    fn turns(&mut self, number: u64, at: Instant) -> bool {
        if self.number == number && self.since.is_some_and(|since| at.duration_since(since) < FRAME_AT_MOST) {
            return false;
        }
        *self = Self { number, since: Some(at), bytes: 0 };
        true
    }

    /// Which of `items` go with this drain.
    fn share(&mut self, items: &[Item]) -> Vec<bool> {
        let all: u64 = items.iter().map(|item| item.bytes).sum();
        if self.bytes + all <= BYTES {
            self.bytes += all;
            return vec![true; items.len()];
        }
        #[derive(Clone, Copy, Default)]
        struct Group {
            bytes: u64,
            now: bool,
            late: bool,
            goes: bool,
        }
        let of = groups(items);
        let mut all = vec![Group::default(); items.len()];
        for (item, &g) in items.iter().zip(&of) {
            all[g].bytes += item.bytes;
            all[g].now |= item.now;
            all[g].late |= item.late;
        }
        // Those that may not wait count before any other.
        self.bytes += all.iter().filter(|g| g.now).map(|g| g.bytes).sum::<u64>();
        // (A group stands at the place of its first op: the oldest first.)
        let mut one = false;
        for (_, group) in all.iter_mut().enumerate().filter(|(i, _)| of[*i] == *i) {
            if group.now || group.bytes == 0 {
                group.goes = true;
            } else if self.bytes + group.bytes <= BYTES || (!one && (self.bytes == 0 || group.late)) {
                group.goes = true;
                self.bytes += group.bytes;
                one = true;
            }
        }
        of.iter().map(|&g| all[g].goes).collect()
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
fn note(left: &[(Op, u32)], frame: u64) {
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static MOST: AtomicU64 = AtomicU64::new(0);
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let textures = left.iter().filter(|(op, _)| matches!(op, Op::Shows { .. })).count() as u64;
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

    const MB: u64 = 1 << 20;

    /// A handle's exchange: its upload, the levels it keeps, and what it shows.
    fn exchange(handle: u64, from: u64, into: u64, bytes: u64) -> [Item; 3] {
        [
            Item { names: [into; 2], bytes, ..Item::default() },
            Item { names: [from, into], ..Item::default() },
            Item { names: [1 << 62 | handle, into], ..Item::default() },
        ]
    }

    fn upload(texture: u64, bytes: u64) -> Item {
        Item { names: [texture; 2], bytes, ..Item::default() }
    }

    /// A frame that has taken so many bytes.
    fn after(bytes: u64) -> Frame {
        Frame { number: 0, since: None, bytes }
    }

    #[test]
    fn a_group_goes_whole_and_small_ones_fill_what_is_left() {
        let mut items: Vec<Item> = (0..5).flat_map(|i| exchange(i, 100 + i, 200 + i, 20 * MB)).collect();
        // Two of 20, and the others stay.
        assert_eq!(after(0).share(&items), [[true; 6].as_slice(), &[false; 9]].concat());
        // A small one behind them goes: it is tied to none of them.
        items.extend(exchange(9, 109, 209, 8 * MB));
        assert_eq!(after(0).share(&items)[12..], [false, false, false, true, true, true]);
    }

    #[test]
    fn within_the_share_all_goes_and_what_brings_no_bytes_always_does() {
        let few: Vec<Item> = (0..3).flat_map(|i| exchange(i, 100 + i, 200 + i, 16 * MB)).collect();
        assert_eq!(after(0).share(&few), [true; 9]);
        let mut full = after(48 * MB);
        let items = [upload(1, 1), Item { names: [5, 6], ..Item::default() }, Item { names: [1 << 62 | 3, 6], ..Item::default() }];
        assert_eq!(full.share(&items), [false, true, true]);
    }

    #[test]
    fn what_is_shown_at_once_takes_all_it_is_tied_to_along() {
        let mut items: Vec<Item> = (0..4).flat_map(|i| exchange(i, 10 + i, 50 + i, 40 * MB)).collect();
        // Handle 3 goes on to another texture made of the one that waits, which a new handle shows at once.
        items.extend(exchange(3, 53, 90, 0));
        items.push(Item { names: [1 << 62 | 777, 90], now: true, ..Item::default() });
        // Its 40 MB are the share: none of the others goes along, though they are older.
        assert_eq!(after(0).share(&items), [[false; 9].as_slice(), &[true; 7]].concat());
    }

    #[test]
    fn a_spent_frame_sends_only_what_may_not_wait_and_one_late_group() {
        let late = |t| Item { late: true, ..upload(t, 16 * MB) };
        let now = |t| Item { now: true, ..upload(t, 16 * MB) };
        assert_eq!(after(BYTES).share(&[upload(1, 16 * MB), now(2)]), [false, true]);
        assert_eq!(after(BYTES).share(&[upload(1, 16 * MB), late(2), late(3)]), [false, true, false]);
        // One that has sent nothing takes its oldest, however large.
        assert_eq!(after(0).share(&[upload(1, 64 * MB), upload(2, 16 * MB)]), [true, false]);
        assert_eq!(after(16 * MB).share(&[upload(1, 64 * MB), upload(2, 16 * MB)]), [false, true]);
    }

    #[test]
    fn a_frame_counts_all_its_drains_and_a_load_without_one_still_goes_on() {
        let at = Instant::now();
        let big: Vec<Item> = (0..2).flat_map(|i| exchange(i, 10 + i, 20 + i, 100 * MB)).collect();
        let mut frame = after(0);
        assert!(frame.turns(1, at));
        assert_eq!(frame.share(&big), [true, true, true, false, false, false]);
        assert!(!frame.turns(1, at));
        assert_eq!(frame.share(&big[3..]), [false; 3], "the same frame");
        assert!(frame.turns(2, at));
        assert_eq!(frame.share(&big[3..]), [true; 3]);
        assert!(frame.turns(2, at + FRAME_AT_MOST), "a load that begins no frame");
        assert_eq!(frame.share(&big[..3]), [true; 3]);
    }

    #[test]
    fn twenty_of_the_finest_levels_leave_over_seven_frames() {
        let mut items: Vec<Item> = (0..20).flat_map(|i| exchange(i, 100 + i, 200 + i, 16 * MB)).collect();
        let (mut frame, at) = (after(0), Instant::now());
        let mut sent = Vec::new();
        for n in 1.. {
            // Four drains a frame.
            frame.turns(n, at);
            for _ in 0..4 {
                let goes = frame.share(&items);
                let mut goes = goes.iter();
                items.retain(|_| !goes.next().unwrap());
            }
            sent.push(frame.bytes / MB);
            if items.is_empty() {
                break;
            }
        }
        assert_eq!(sent, [48, 48, 48, 48, 48, 48, 32]);
    }

    #[test]
    fn items_that_share_nothing_are_apart() {
        let items: Vec<Item> = [[1, 2], [3, 4], [2, 5], [6, 6], [5, 3]]
            .map(|names| Item { names, ..Item::default() })
            .to_vec();
        assert_eq!(groups(&items), [0, 0, 0, 3, 0]);
    }
}
