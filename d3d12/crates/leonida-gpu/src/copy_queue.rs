//! The host's copy queue, for the fed graphics heap's copies (`LEONIDA_EVENT_MEMORY`).
//!
//! The copies into the heap's buffer in the card's memory that a title event says are final (`crate::heapfeed`)
//! go to a queue of their own, a copy queue, beside the host's queue that runs the lists. The lists' queue does
//! not run them first: it goes behind them by a fence wait (`ID3D12CommandQueue::Wait` on the copy queue's
//! fence), at a value already signalled, put before the lists of the submission that follows the copies
//! ([`behind`]), and only where there are copies the queue was not behind yet. The card copies on the copy
//! engine while the lists draw; a submission waits for the copies sent before it and for nothing else.
//!
//! The title keeps lists still to run from depending on those bytes as they were (a CPU write there is seen by
//! all GPU work that has not run, on the console), so a copy orders against no list of an earlier submission.
//!
//! Called under the submission lock: [`send`] and [`signal`]; [`behind`] by the thread that sends the lists,
//! under its own lock, which every send to the queue that follows the wait has taken after it.
//!
//! A copy all of whose bytes later copies write is left out; copies whose bytes no other copy of the send writes
//! are one run, and their neighbours that touch in the card buffer and in their upload buffer are one copy. A
//! copy that writes a byte an earlier copy of the run writes begins the next run, which the queue runs after it
//! (a barrier between runs in one list, or a list of its own where the list takes no barrier).
//!
//! With `LEONIDA_HEAP_SCATTER` (ours, not the model's; off by default) a send goes to a compute queue beside the copy
//! queue instead, and the fed heap's copies out of arenas go as rows of one dispatch a run ([`scatter`]); the other
//! classes' copies stay copies in the same list. Both queues signal the one fence, and a send to the other queue than
//! the last send's first waits for what that queue was sent ([`turn`]), so the fence's values are reached in order and
//! [`behind`] is unchanged.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::host::{COPY_CLASSES, CopyClass, CopyRef};

mod scatter;

use scatter::{Row, Step};

/// The queue, its fence and what was said to it.
struct Queue {
    /// The device the queue was made on. A host of another device gets no value to wait for ([`signal`]) and its
    /// queue is not put behind the copies ([`behind`]): a wait across two devices is refused. The game has one
    /// device; the tests have the card's host beside a copy queue a test made on the software adapter.
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    /// The compute queue the sends go to with the fed heap's copies as rows ([`scatter`]), made at the first such
    /// send; `None` if it could not be made. It signals the same fence.
    compute: OnceLock<Option<ID3D12CommandQueue>>,
    /// The [`Kind`] of the queue the last send went to, which [`signal`] signals.
    last: AtomicU8,
    fence: ID3D12Fence,
    /// The last value signalled on `fence`, moved under the submission lock.
    sent: AtomicU64,
    /// By host queue, the value it was told to wait for last (held across the wait, so that nothing is sent to
    /// the queue after a thread found it behind a value before that thread's wait is on the queue), and whether
    /// the queue is of `device`. The model's `copy_waited`, by its queues' numbers; ours numbers none, so each
    /// queue is held with its value.
    waited: Mutex<Vec<(ID3D12CommandQueue, u64, bool)>>,
    /// Copies were sent that the fence is not signalled behind yet ([`signal`]).
    unsignalled: AtomicBool,
    /// Values signalled and when, until seen reached ([`observe`]).
    pending: Mutex<VecDeque<(u64, Instant)>>,
}

impl Queue {
    /// Whether `device` is the one the queue was made on: the same interface, or the same object behind another.
    fn made_on(&self, device: &ID3D12Device) -> bool {
        let object = |d: &ID3D12Device| d.cast::<windows::core::IUnknown>().map(|u| u.as_raw()).ok();
        self.device.as_raw() == device.as_raw() || object(&self.device).is_some_and(|o| object(device) == Some(o))
    }

    /// Whether a host queue whose device is `asked` (`None`: `GetDevice` failed or gave none) is put behind the
    /// copies ([`behind`]): unless it is known to be of another device, it waits, as before its device was asked.
    fn waits_for(&self, asked: Option<&ID3D12Device>) -> bool {
        asked.is_none_or(|d| self.made_on(d))
    }

    /// The queue of `kind`: the copy queue, or the compute queue, made at its first ask (`None` if it could not be).
    fn of(&self, kind: Kind) -> Option<&ID3D12CommandQueue> {
        match kind {
            Kind::Copy => Some(&self.queue),
            Kind::Compute => self
                .compute
                .get_or_init(|| {
                    // SAFETY: plain creation.
                    let made: windows::core::Result<ID3D12CommandQueue> = unsafe {
                        self.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                            Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                            ..Default::default()
                        })
                    };
                    match made {
                        Ok(queue) => {
                            crate::host::name(&queue, || "the fed graphics heap's compute queue".to_string());
                            tracing::info!(
                                "the fed graphics heap's copies go as rows of a dispatch to a compute queue of their own \
                                 (LEONIDA_HEAP_SCATTER)"
                            );
                            Some(queue)
                        }
                        Err(e) => {
                            tracing::warn!(
                                "no compute queue for the fed graphics heap's rows ({e}); they stay copies on the copy \
                                 queue (LEONIDA_HEAP_SCATTER)"
                            );
                            None
                        }
                    }
                })
                .as_ref(),
        }
    }

    /// The queue the last send went to.
    fn last_queue(&self) -> &ID3D12CommandQueue {
        match self.last.load(Ordering::Acquire) {
            1 => self
                .compute
                .get()
                .and_then(Option::as_ref)
                .unwrap_or(&self.queue),
            _ => &self.queue,
        }
    }
}

/// A host or a host queue of another device than the copy queue's was turned away ([`signal`], [`behind`]): a
/// warning the first time. The game has one device and never writes it; a host on a second device would see its
/// lists no longer wait for the copies.
fn turned_away(what: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.load(Ordering::Relaxed) && !SAID.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "{what} of another device than the copy queue's: its lists do not wait for the fed graphics heap's \
             copies (said once)"
        );
    }
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Queue {}
// SAFETY: as above.
unsafe impl Sync for Queue {}

/// The copy queue, made at the first send; `None` if it could not be made.
static QUEUE: OnceLock<Option<Queue>> = OnceLock::new();

fn queue(device: &ID3D12Device) -> Option<&'static Queue> {
    QUEUE
        .get_or_init(|| {
            // SAFETY: plain creation.
            let made = unsafe {
                (|| -> windows::core::Result<(ID3D12CommandQueue, ID3D12Fence)> {
                    let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_COPY,
                        ..Default::default()
                    })?;
                    let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                    Ok((queue, fence))
                })()
            };
            match made {
                Ok((queue, fence)) => {
                    crate::host::name(&queue, || "the fed graphics heap's copy queue".to_string());
                    tracing::info!("the fed graphics heap's copies go to a copy queue of their own (LEONIDA_EVENT_MEMORY)");
                    Some(Queue {
                        device: device.clone(),
                        queue,
                        compute: OnceLock::new(),
                        last: AtomicU8::new(Kind::Copy as u8),
                        fence,
                        sent: AtomicU64::new(0),
                        waited: Mutex::new(Vec::new()),
                        unsignalled: AtomicBool::new(false),
                        pending: Mutex::new(VecDeque::new()),
                    })
                }
                Err(e) => {
                    tracing::warn!("no copy queue ({e}); the fed graphics heap's copies do not go up");
                    None
                }
            }
        })
        .as_ref()
}

/// A list that records sends to the queue of its kind, and the submission that last carried it. On the compute
/// queue, the table of rows its dispatches read ([`scatter`]): upload memory of the recorder's own, so that it lives
/// as long as the list's commands, used again when the list is.
struct Recorder {
    kind: Kind,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent_in: u64,
    table: Option<Table>,
    /// Staged ([`scatter::stage`]): the staging buffer in the card's memory, and its bytes; used again with the list.
    stage: Option<(ID3D12Resource, u64)>,
}

/// Upload memory for rows, mapped for as long as it lives, and its bytes.
struct Table {
    buffer: ID3D12Resource,
    data: *mut u8,
    bytes: u64,
}

// SAFETY: D3D12 objects are free-threaded; the recorders (and their tables' mappings) are used under their lock only.
unsafe impl Send for Recorder {}

static RECORDERS: Mutex<Vec<Recorder>> = Mutex::new(Vec::new());

/// Since the last line: copies queued by the callers, copies and bytes sent (after the ones covered are left out
/// and neighbours are joined), lists, `ExecuteCommandLists` calls (sends), fence signals; then submissions put
/// behind the copies, and of them those the copy queue had not reached; then values seen reached, the
/// microseconds from their signal to being seen so, and the longest; the copies left out; the runs of the sends
/// ([`runs`]: one barrier, or one list more, between two).
static COUNTS: [AtomicU64; 13] = [const { AtomicU64::new(0) }; 13];
const QUEUED: usize = 0;
const COPIES: usize = 1;
const BYTES: usize = 2;
const LISTS: usize = 3;
const SENDS: usize = 4;
const SIGNALS: usize = 5;
const BEHIND: usize = 6;
const NOT_REACHED: usize = 7;
const SEEN: usize = 8;
const SEEN_US: usize = 9;
const SEEN_MAX_US: usize = 10;
const LEFT_OUT: usize = 11;
const RUNS: usize = 12;

fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

/// What a send asks for ([`choose`]): its copies on the copy queue (the switch off); on the compute queue, as copies
/// (`LEONIDA_HEAP_SCATTER=queue`, what the queue costs apart from the rows); the fed heap's as rows ([`scatter`]); or
/// as staged rows ([`scatter::stage`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    Copies,
    QueueCopies,
    Rows,
    Staged,
}

/// The queue a send goes to: the copy queue, or with the fed heap's copies as rows (`LEONIDA_HEAP_SCATTER`,
/// [`scatter`]) a compute queue beside it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Kind {
    Copy = 0,
    Compute = 1,
}

/// Since the last line, the fed graphics heap's copies as rows ([`scatter`]): sends whose copies of the fed heap went
/// as rows; sends with copies of the fed heap that went as copies, because one came from an upload buffer of its own,
/// for another reason ([`scatter::Kept`]), or with no pass or compute queue made; the copies taken as rows, the rows
/// and their bytes; dispatches; barriers between runs in those sends; words written in part; sends kept as copies
/// for a copy past its card's or source's last word ([`scatter::Kept::Past`]); bytes of
/// rows written to the tables; changes of queue between two sends; bytes the check compared, those a copy writes that
/// differed from its bytes, and those around the copies that no copy writes and that changed; with the staging
/// ([`scatter::stage`]), its copies to the card's memory and their bytes; sends of copies on the compute queue
/// (`=queue`).
static SCATTER: [AtomicU64; 19] = [const { AtomicU64::new(0) }; 19];
const S_SENDS: usize = 0;
const S_KEPT_OWN: usize = 1;
const S_KEPT_OTHER: usize = 2;
const S_KEPT_PASS: usize = 3;
const S_COPIES: usize = 4;
const S_ROWS: usize = 5;
const S_BYTES: usize = 6;
const S_DISPATCHES: usize = 7;
const S_BARRIERS: usize = 8;
const S_MASKED: usize = 9;
const S_REFUSED: usize = 10;
const S_TABLE: usize = 11;
const S_CHANGES: usize = 12;
const S_CHECKED: usize = 13;
const S_DIFFERING: usize = 14;
const S_BESIDE: usize = 15;
const S_STAGE_COPIES: usize = 16;
const S_STAGE_BYTES: usize = 17;
const S_QUEUE_COPIES: usize = 18;

/// Since the last line: per [`crate::host::CopyClass`], the copies the copy queue was sent and their bytes (the
/// model's `COPY_COUNTS` by class).
static CLASS_COUNTS: [AtomicU64; 2 * COPY_CLASSES] = [const { AtomicU64::new(0) }; 2 * COPY_CLASSES];

/// Disjoint ranges `[from, to)` by their start, those that touch joined.
#[derive(Default)]
struct Spans(BTreeMap<u64, u64>);

impl Spans {
    /// Whether one range holds all of `[from, to)`.
    fn covers(&self, from: u64, to: u64) -> bool {
        self.0.range(..=from).next_back().is_some_and(|(_, &end)| end >= to)
    }

    /// Whether a range shares a byte with `[from, to)`.
    fn meets(&self, from: u64, to: u64) -> bool {
        self.0.range(..to).next_back().is_some_and(|(_, &end)| end > from)
    }

    fn add(&mut self, mut from: u64, mut to: u64, scratch: &mut Vec<u64>) {
        #[cfg(test)]
        tests::SPANS_ADDED.with(|n| n.set(n.get() + 1));
        if let Some((&a, &b)) = self.0.range(..=from).next_back()
            && b >= from
        {
            from = a;
            to = to.max(b);
        }
        scratch.clear();
        scratch.extend(self.0.range(from..=to).map(|(&a, _)| a));
        for &a in scratch.iter() {
            if let Some(b) = self.0.remove(&a) {
                to = to.max(b);
            }
        }
        self.0.insert(from, to);
    }
}

/// The copies `(at, len)` in the order they were taken, as runs: indices, in order. The same bytes are the same
/// offsets of the one destination. A copy all of whose bytes later copies write is left out (those hold later
/// bytes); a copy that writes a byte an earlier copy of the run writes begins the next run, which the queue runs
/// after it. Copies of no length are left out. By groups of copies that overlap where [`runs_grouped`] says so
/// ([`grouped_runs`]), else every copy through the span maps ([`plain_runs`]): the same runs either way for every copy
/// whose end `at + len` is at most `u64::MAX`, which every buffer copy is (its end is within the buffer's width). Debug
/// builds refuse a copy past that; the two paths would answer it differently (or overflow).
fn runs(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
    debug_assert!(
        copies.iter().all(|&(_, at, len)| at.checked_add(len).is_some()),
        "a copy's end past 2^64: no buffer copy is"
    );
    if runs_grouped() {
        return grouped_runs(copies);
    }
    plain_runs(copies)
}

/// `LEONIDA_COPY_RUNS_GROUPED` (on by default, as the model always runs; `=0` the old path; `LEONIDA_AB` can switch
/// it, diagnostics builds): the copy queue's runs by the model's grouping, where a copy that overlaps no other copy of
/// its send goes through no span map; at `0`, every copy goes through them twice, as before. The same runs either way.
/// On by default since an in-run A/B on an RTX 3090 (two drives of 480 s): about 3 ms a frame less work on the
/// submitting thread and a median frame 2 ms shorter, the card as busy. The variable is read once in the process (its
/// value kept); named in `LEONIDA_AB`, the switch is the phase's at each ask instead. [`runs`] asks once a send, so a
/// send never takes both paths.
fn runs_grouped() -> bool {
    crate::toggled!("LEONIDA_COPY_RUNS_GROUPED")
}

/// [`runs`] with every copy through the span maps: a pass from the last copy that leaves out those the later ones
/// cover, then a pass in order that begins a run at each copy meeting its run. Copies no two of which overlap are one
/// run at once.
fn plain_runs(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
    let n = copies.len();
    // The common case first: no two copies touch, one run of them all.
    let mut order: Vec<usize> = (0..n).filter(|&i| copies[i].2 != 0).collect();
    order.sort_unstable_by_key(|&i| (copies[i].0, copies[i].1));
    if order.windows(2).all(|w| {
        let (a, b) = (copies[w[0]], copies[w[1]]);
        a.0 != b.0 || a.1 + a.2 <= b.1
    }) {
        let mut all: Vec<usize> = order;
        all.sort_unstable();
        return if all.is_empty() { Vec::new() } else { vec![all] };
    }
    let mut scratch = Vec::new();
    let mut later: std::collections::HashMap<usize, Spans> = std::collections::HashMap::new();
    let mut kept = vec![false; n];
    for (i, &(to, at, len)) in copies.iter().enumerate().rev() {
        let later = later.entry(to).or_default();
        if len != 0 && !later.covers(at, at + len) {
            kept[i] = true;
            later.add(at, at + len, &mut scratch);
        }
    }
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run: std::collections::HashMap<usize, Spans> = std::collections::HashMap::new();
    for (i, &(to, at, len)) in copies.iter().enumerate().filter(|&(i, _)| kept[i]) {
        if runs.is_empty() || run.get(&to).is_some_and(|s| s.meets(at, at + len)) {
            runs.push(Vec::new());
            run.clear();
        }
        run.entry(to).or_default().add(at, at + len, &mut scratch);
        if let Some(last) = runs.last_mut() {
            last.push(i);
        }
    }
    runs
}

/// One destination's spans in the runs' pass of [`grouped_runs`], with the run they are of: a run that begins makes
/// the last one's spans stale without freeing them. The model's `GenSpans`.
#[derive(Default)]
struct GenSpans {
    gen_id: u32,
    spans: Spans,
}

/// Past this many bytes, the map of [`grouped_runs`]' runs' pass is let go of instead of kept for the next send (the
/// model's `KEEP_BYTES`).
const KEEP_BYTES: usize = 256 << 10;

thread_local! {
    /// What [`grouped_runs`] keeps on a thread from one send to the next: the copies sorted, their states, a group's
    /// spans, the runs' map, `Spans::add`'s scratch and the runs' generation. (The model's, declared in its function;
    /// here beside it, so that a test can set the generation.)
    static COPY_RUNS_SCRATCH: std::cell::RefCell<(
        Vec<(usize, u64, u64, u32)>,
        Vec<u8>,
        Spans,
        crate::host::FastMap<usize, GenSpans>,
        Vec<u64>,
        u32,
    )> = std::cell::RefCell::new((
        Vec::new(),
        Vec::new(),
        Spans::default(),
        crate::host::FastMap::default(),
        Vec::new(),
        0,
    ));
}

/// [`runs`] by groups of copies that overlap. Sorted by destination and start, the copies fall into groups, each copy
/// beginning before the furthest end of those before it in its group, so that copies of two groups share no byte. A
/// copy alone in its group can be covered by no later copy and meets no copy of its run: it goes through no span map.
/// A group of two is decided by hand, a group whose copies all begin and end together keeps its last copy, and only
/// the other groups go through a span map to leave out the copies later ones cover. The runs' pass then keeps spans
/// for the copies of groups only, by run (`GenSpans`), in maps kept by the thread from one send to the next.
///
/// A copy's end is `at + len` saturated at `u64::MAX`, in both passes (a buffer copy never reaches it, see [`runs`]);
/// copies are counted in a `u32`, so a send holds at most 2^32 of them. What the thread keeps between sends, as the
/// model: the copies' sort and states at the largest send's size (33 bytes a copy) and the runs' map up to
/// [`KEEP_BYTES`] of table, whose stale entries keep their spans until their destination is met again.
///
/// The model's `copy_runs_core` (gamingwithhomie/larp 56e8ad0, `crates/larp-gpu/src/host.rs`, GPL-3.0-or-later), with
/// the copies as ours hands them. Where ours differs: a copy of no length is left out before the grouping, as
/// [`plain_runs`] leaves it out, where the model groups it with the others (it can join two groups that touch, and a
/// group of one such copy is kept); so none is in a group here, and the model's cases for them (`any_zero`) are not.
/// The second pass saturates its ends as the grouping does, and the copies' vector is reserved for the whole send.
fn grouped_runs(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
    let n = copies.len();
    let get = |i: usize| copies[i];
    debug_assert!(n <= u32::MAX as usize + 1, "{n} copies in one send: the grouping counts them in a u32");
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        // Ours: a copy of no length is left out.
        return if copies[0].2 == 0 { Vec::new() } else { vec![vec![0]] };
    }
    COPY_RUNS_SCRATCH.with(|cell| {
        let (items, state, cluster_spans, run_map, scratch, gen_ctr) = &mut *cell.borrow_mut();
        items.clear();
        // (The model's `reserve(n - items.capacity())` asks for less than `n` once the vector is cleared.)
        items.reserve(n);
        // 0 = dropped (covered by later copies), 1 = kept & disjoint, 2 = kept & clustered.
        state.clear();
        state.resize(n, 1);
        let mut kept_count = n;
        for i in 0..n {
            let (to, at, len) = get(i);
            if len == 0 {
                // Ours: left out, in no group.
                state[i] = 0;
                kept_count -= 1;
                continue;
            }
            items.push((to, at, at.saturating_add(len), i as u32));
        }
        let grouped = items.len();
        // Sort by (buffer, start offset) so overlapping intervals on the same
        // buffer are contiguous connected components.
        items.sort_unstable_by_key(|&(to, at, _, _)| (to, at));

        let mut any_clustered = false;

        let mut start = 0usize;
        while start < grouped {
            let to = items[start].0;
            let mut max_end = items[start].2;
            let mut end = start + 1;
            while end < grouped && items[end].0 == to {
                let cur_at = items[end].1;
                if cur_at < max_end {
                    if items[end].2 > max_end {
                        max_end = items[end].2;
                    }
                    end += 1;
                } else {
                    break;
                }
            }
            let clen = end - start;
            if clen == 1 {
                // Singleton: cannot be covered by or conflict with any other copy.
            } else if clen == 2 {
                let mut a = items[start];
                let mut b = items[start + 1];
                if a.3 > b.3 {
                    std::mem::swap(&mut a, &mut b);
                }
                // `a` is earlier than `b`.
                if b.1 <= a.1 && b.2 >= a.2 {
                    state[a.3 as usize] = 0;
                    kept_count -= 1;
                    // `b` is now alone in this component; stays `1` (disjoint).
                } else {
                    state[a.3 as usize] = 2;
                    state[b.3 as usize] = 2;
                    any_clustered = true;
                }
            } else if items[start].1 == items[end - 1].1
                && max_end != u64::MAX
                && items[start..end].iter().all(|item| item.2 == max_end)
            {
                // Sorted starts agree at both ends, and every write ends at
                // max_end. Only the last input write survives. The sort is
                // unstable, so take the greatest original index explicitly.
                let mut last = 0;
                for &(_, _, _, idx) in &items[start..end] {
                    state[idx as usize] = 0;
                    last = last.max(idx as usize);
                }
                state[last] = 1;
                kept_count -= clen - 1;
            } else {
                let cluster = &mut items[start..end];
                // (The model's `sort_unstable_by(|a, b| b.3.cmp(&a.3))`, as our lints want it.)
                cluster.sort_unstable_by_key(|item| std::cmp::Reverse(item.3));
                cluster_spans.0.clear();
                let mut survivors = 0usize;
                let mut last_survivor = 0usize;
                for &(_, at, end_at, idx) in cluster.iter() {
                    if !cluster_spans.covers(at, end_at) {
                        cluster_spans.add(at, end_at, scratch);
                        survivors += 1;
                        last_survivor = idx as usize;
                    } else {
                        state[idx as usize] = 0;
                        kept_count -= 1;
                    }
                }
                if survivors >= 2 {
                    for &(_, _, _, idx) in cluster.iter() {
                        if state[idx as usize] != 0 {
                            state[idx as usize] = 2;
                        }
                    }
                    any_clustered = true;
                } else if survivors == 1 {
                    // Only one copy survived in this component: disjoint in pass 2.
                    state[last_survivor] = 1;
                }
            }
            start = end;
        }

        if kept_count == 0 {
            return Vec::new();
        }
        if !any_clustered {
            let mut only = Vec::with_capacity(kept_count);
            for (i, &st) in state.iter().enumerate() {
                if st != 0 {
                    only.push(i);
                }
            }
            return vec![only];
        }

        // General pass 2: only clustered copies (`state == 2`) touch `run_map`.
        // Generation tagging avoids freeing `BTreeMap`s on every run split.
        *gen_ctr = gen_ctr.wrapping_add(1);
        if *gen_ctr == 0 {
            run_map.clear();
            *gen_ctr = 1;
        }
        let mut cur_gen = *gen_ctr;
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for i in 0..n {
            let st = state[i];
            if st == 0 {
                continue;
            }
            if st == 1 {
                if runs.is_empty() {
                    runs.push(Vec::new());
                }
                runs.last_mut().unwrap().push(i);
                continue;
            }
            let (to, at, len) = get(i);
            // (Saturated as the grouping's ends are; the model adds.)
            let end_at = at.saturating_add(len);
            let conflict = runs.is_empty()
                || run_map
                    .get(&to)
                    .is_some_and(|g| g.gen_id == cur_gen && g.spans.meets(at, end_at));
            if conflict {
                runs.push(Vec::new());
                *gen_ctr = gen_ctr.wrapping_add(1);
                if *gen_ctr == 0 {
                    run_map.clear();
                    *gen_ctr = 1;
                }
                cur_gen = *gen_ctr;
            }
            let entry = run_map.entry(to).or_default();
            if entry.gen_id != cur_gen {
                entry.spans.0.clear();
                entry.gen_id = cur_gen;
            }
            entry.spans.add(at, end_at, scratch);
            runs.last_mut().unwrap().push(i);
        }
        if run_map.capacity().saturating_mul(std::mem::size_of::<(usize, GenSpans)>()) > KEEP_BYTES {
            run_map.clear();
            run_map.shrink_to_fit();
        }
        runs
    })
}

/// The copies of one run, joined: sorted by their upload buffer and place, those of one class whose upload buffer is
/// the same and whose bytes follow each other in it and in the destination are one. `(first copy, length)` of each.
fn joined(copies: &[CopyRef<'_>], run: &mut [usize]) -> Vec<(usize, u64)> {
    if run.len() > 2 {
        run.sort_unstable_by_key(|&i| (copies[i].to.as_raw() as usize, copies[i].from.as_raw() as usize, copies[i].at));
    }
    let mut out = Vec::with_capacity(run.len());
    let mut i = 0;
    while i < run.len() {
        let start = i;
        let first = &copies[run[i]];
        let mut len = first.len;
        while i + 1 < run.len() {
            let next = &copies[run[i + 1]];
            if next.class == first.class
                && next.to.as_raw() == first.to.as_raw()
                && next.from.as_raw() == first.from.as_raw()
                && first.at + len == next.at
                && first.offset + len == next.offset
            {
                len += next.len;
                i += 1;
            } else {
                break;
            }
        }
        out.push((run[start], len));
        i += 1;
    }
    out
}

/// The list to record a send to the queue of `kind` in: a recorder of that kind whose submission has finished, or a
/// new one.
fn recorder(
    device: &ID3D12Device,
    recorders: &mut Vec<Recorder>,
    finished: u64,
    kind: Kind,
) -> windows::core::Result<usize> {
    if let Some(at) = recorders
        .iter()
        .position(|r| r.kind == kind && r.sent_in <= finished)
    {
        let r = &recorders[at];
        // SAFETY: the card is done with what the allocator held (the submission behind the copies has finished).
        unsafe {
            r.allocator.Reset()?;
            r.list.Reset(&r.allocator, None)?;
        }
        return Ok(at);
    }
    let (of, what) = match kind {
        Kind::Copy => (
            D3D12_COMMAND_LIST_TYPE_COPY,
            "the fed graphics heap's copies (copy queue)",
        ),
        Kind::Compute => (
            D3D12_COMMAND_LIST_TYPE_COMPUTE,
            "the fed graphics heap's rows and copies (compute queue)",
        ),
    };
    // SAFETY: plain creation; the list is open.
    let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(of)? };
    // SAFETY: as above.
    let list: ID3D12GraphicsCommandList =
        unsafe { device.CreateCommandList(0, of, &allocator, None)? };
    crate::host::name(&list, || what.to_string());
    recorders.push(Recorder {
        kind,
        allocator,
        list,
        sent_in: 0,
        table: None,
        stage: None,
    });
    Ok(recorders.len() - 1)
}

/// `rows` written to the table of `recorder` (made, or made larger, by doubles, where it is short), and its place on
/// the card.
fn table_with(
    device: &ID3D12Device,
    recorder: &mut Recorder,
    rows: &[Row],
) -> windows::core::Result<u64> {
    let bytes = size_of_val(rows) as u64;
    if recorder.table.as_ref().is_none_or(|t| t.bytes < bytes) {
        let size = bytes.next_power_of_two().max(64 << 10);
        let mut made: Option<ID3D12Resource> = None;
        let mut data = std::ptr::null_mut();
        // SAFETY: plain descriptions that outlive the call; an upload buffer, mapped whole for as long as it lives.
        unsafe {
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_UPLOAD,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut made,
            )?;
            let buffer = made.ok_or_else(windows::core::Error::empty)?;
            buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))?;
            crate::host::name(&buffer, || "the fed graphics heap's rows".to_string());
            recorder.table = Some(Table {
                buffer,
                data: data.cast(),
                bytes: size,
            });
        }
    }
    let table = recorder
        .table
        .as_ref()
        .ok_or_else(windows::core::Error::empty)?;
    // SAFETY: the table's mapping holds `bytes` (made so above); the card is done with what it held (its recorder's
    // submission has finished).
    unsafe {
        std::ptr::copy_nonoverlapping(rows.as_ptr().cast::<u8>(), table.data, bytes as usize);
        Ok(table.buffer.GetGPUVirtualAddress())
    }
}

/// A staging buffer of at least `bytes` in the card's memory for `recorder` (made, or made larger, by doubles, where
/// it is short), in the common state at a boundary.
fn stage_with(
    device: &ID3D12Device,
    recorder: &mut Recorder,
    bytes: u64,
) -> windows::core::Result<ID3D12Resource> {
    if let Some((buffer, held)) = &recorder.stage
        && *held >= bytes
    {
        return Ok(buffer.clone());
    }
    let size = bytes.next_power_of_two().max(1 << 20);
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain descriptions that outlive the call.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut made,
        )?;
    }
    let buffer = made.ok_or_else(windows::core::Error::empty)?;
    crate::host::name(&buffer, || {
        "the fed graphics heap's rows' staging".to_string()
    });
    recorder.stage = Some((buffer.clone(), size));
    Ok(buffer)
}

/// What a send's dispatches read ([`scatter`]): the pass, the card buffer and its bytes, the sources and theirs (both
/// taken down to 4), the rows, and staged, the staging copies (the rows read the staging buffer, source 0).
struct Scatter<'a> {
    pass: &'static scatter::Pass,
    card: &'a ID3D12Resource,
    card_bytes: u32,
    sources: Vec<(&'a ID3D12Resource, u32)>,
    rows: Vec<Row>,
    staging: Option<Staging<'a>>,
}

/// A send's staging ([`scatter::stage`]): `(source, from, len, at)` copies into the staging buffer, and its bytes.
struct Staging<'a> {
    copies: Vec<(&'a ID3D12Resource, u64, u64, u64)>,
    bytes: u64,
}

/// Whether the fed heap's copies go as rows (`LEONIDA_HEAP_SCATTER=1`, or `check`; off by default, `LEONIDA_AB` can
/// switch it): one dispatch on a compute queue writes the bytes of all the fed heap's copies of a send, in place of
/// a copy each on the copy queue ([`scatter`]; ours, not the model's).
fn scatter_asked() -> bool {
    crate::asked!("LEONIDA_HEAP_SCATTER")
}

/// Whether the rows are staged ([`scatter::stage`]): `LEONIDA_HEAP_SCATTER=staged` or `=staged-check` (read once), or
/// `LEONIDA_HEAP_SCATTER_STAGED=1` (off by default; `LEONIDA_AB` can switch it, so that one run compares the copies,
/// the rows and the staged rows: `LEONIDA_AB=4,LEONIDA_HEAP_SCATTER,LEONIDA_HEAP_SCATTER_STAGED`).
fn staged() -> bool {
    variant().staged || crate::asked!("LEONIDA_HEAP_SCATTER_STAGED")
}

/// What `LEONIDA_HEAP_SCATTER`'s value asks besides the rows ([`scatter::variant`]), read once.
fn variant() -> scatter::Variant {
    static VALUE: OnceLock<scatter::Variant> = OnceLock::new();
    *VALUE.get_or_init(|| scatter::variant(std::env::var("LEONIDA_HEAP_SCATTER").ok().as_deref()))
}

/// The bytes of a buffer.
fn width(buffer: &ID3D12Resource) -> u64 {
    // SAFETY: a plain query on a live buffer.
    unsafe { buffer.GetDesc() }.Width
}

/// The queue a send asked to go to the queue of `asked` goes to, its steps and, for rows, what its dispatches read:
/// the copy queue's steps where the copy queue was asked, or where the pass or the compute queue could not be made
/// (counted where the send has copies of the fed heap); else the compute queue's, rows where the plan has them
/// ([`scatter::plan`]), copies where it keeps the send as copies (counted by why).
fn choose<'a>(
    q: &Queue,
    copies: &[CopyRef<'a>],
    runs: Vec<Vec<usize>>,
    way: Way,
) -> (Kind, Vec<Step>, Option<Scatter<'a>>) {
    let staged = way == Way::Staged;
    if way == Way::Copies {
        return (Kind::Copy, scatter::copy_steps(runs), None);
    }
    if way == Way::QueueCopies {
        if q.of(Kind::Compute).is_none() {
            return (Kind::Copy, scatter::copy_steps(runs), None);
        }
        scount(S_QUEUE_COPIES, 1);
        return (Kind::Compute, scatter::copy_steps(runs), None);
    }
    let card = runs
        .iter()
        .flatten()
        .map(|&i| &copies[i])
        .find(|c| c.class == CopyClass::Heap)
        .map(|c| c.to);
    let (Some(pass), Some(_)) = (scatter::pass(&q.device), q.of(Kind::Compute)) else {
        if card.is_some() {
            scount(S_KEPT_PASS, 1);
        }
        return (Kind::Copy, scatter::copy_steps(runs), None);
    };
    let Some(card) = card else {
        return (Kind::Compute, scatter::copy_steps(runs), None);
    };
    let _zone = leonida_tracy::zone!("copy_queue::send: rows");
    // SAFETY: a plain query on a live buffer.
    let desc = unsafe { card.GetDesc() };
    if desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 == 0 {
        scount(S_KEPT_OTHER, 1);
        return (Kind::Compute, scatter::copy_steps(runs), None);
    }
    // The sources by number, in the order of their first copy, with their bytes.
    let mut sources: Vec<(&'a ID3D12Resource, u64)> = Vec::new();
    let items: Vec<scatter::Item> = copies
        .iter()
        .map(|c| {
            let heap = c.class == CopyClass::Heap;
            // (Staged, a copy out of an upload buffer of its own is a source too.)
            let source = if heap && (c.arena || staged) {
                sources
                    .iter()
                    .position(|(s, _)| s.as_raw() == c.from.as_raw())
                    .unwrap_or_else(|| {
                        sources.push((c.from, width(c.from)));
                        sources.len() - 1
                    })
            } else {
                0
            };
            let to = c.to.as_raw() as usize;
            scatter::Item {
                to,
                source,
                offset: c.offset,
                at: c.at,
                len: c.len,
                heap,
                arena: c.arena,
            }
        })
        .collect();
    let widths: Vec<u64> = sources.iter().map(|&(_, w)| w).collect();
    // Staged, the rows read one source: the staging buffer in the card's memory.
    let (items, widths, stage) = if staged {
        let (stage, items) = scatter::stage(&items, &runs, &widths, scatter::STAGE_OWN_MOST);
        let bytes = stage.bytes;
        (items, vec![bytes], Some(stage))
    } else {
        (items, widths, None)
    };
    match scatter::plan(&items, &runs, desc.Width, &widths) {
        Ok(plan) => {
            for (at, n) in [
                (S_SENDS, u64::from(plan.dispatches > 0)),
                (S_COPIES, plan.copies),
                (S_ROWS, plan.rows.len() as u64),
                (S_BYTES, plan.bytes),
                (S_DISPATCHES, plan.dispatches),
                (S_BARRIERS, plan.barriers),
                (S_MASKED, plan.masked),
                (S_TABLE, size_of_val(plan.rows.as_slice()) as u64),
            ] {
                scount(at, n);
            }
            if plan.rows.is_empty() {
                return (Kind::Compute, plan.steps, None);
            }
            let staging = stage.map(|stage| {
                scount(S_STAGE_COPIES, stage.copies.len() as u64);
                scount(S_STAGE_BYTES, stage.copies.iter().map(|c| c.len).sum());
                let copies = stage
                    .copies
                    .iter()
                    .map(|c| (sources[c.source].0, c.from, c.len, c.at))
                    .collect();
                Staging {
                    copies,
                    bytes: stage.bytes,
                }
            });
            let scatter = Scatter {
                pass,
                card,
                card_bytes: (desc.Width & !3) as u32,
                sources: sources
                    .into_iter()
                    .map(|(s, w)| (s, (w & !3) as u32))
                    .collect(),
                rows: plan.rows,
                staging,
            };
            (Kind::Compute, plan.steps, Some(scatter))
        }
        Err(kept) => {
            scount(
                if kept == scatter::Kept::Own {
                    S_KEPT_OWN
                } else {
                    S_KEPT_OTHER
                },
                1,
            );
            if kept == scatter::Kept::Past {
                scount(S_REFUSED, 1);
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        "the fed graphics heap's rows: a copy ends past its card's or its source's last word; its send \
                         goes as copies (LEONIDA_HEAP_SCATTER, said once)"
                    );
                }
            }
            (Kind::Compute, scatter::copy_steps(runs), None)
        }
    }
}

/// Ahead of host submission `number`'s lists, under the submission lock: `copies`, on the copy queue (on the compute
/// queue, the fed heap's as rows, with `LEONIDA_HEAP_SCATTER`: [`scatter_asked`]), in the order given (the model's
/// `copy_send_refs`: one call a submission, `Host::small_and_heap_send`, for the copies of every class). Not
/// signalled: the fence is signalled behind everything sent since its last signal where the submission's lists are
/// prepared ([`signal`]). The upload buffers and the destinations are the caller's to keep until `number` has
/// finished (its queue goes behind the copies). False if nothing went to the queue.
pub(crate) fn send(device: &ID3D12Device, number: u64, copies: &[CopyRef<'_>]) -> bool {
    let way = match scatter_asked() {
        false => Way::Copies,
        true if variant().queue => Way::QueueCopies,
        true if staged() => Way::Staged,
        true => Way::Rows,
    };
    send_as(device, number, copies, way)
}

/// [`send`], the way `way` asks ([`choose`]).
fn send_as(device: &ID3D12Device, number: u64, copies: &[CopyRef<'_>], way: Way) -> bool {
    let Some(q) = queue(device) else { return false };
    count(QUEUED, copies.len() as u64);
    let all = runs(
        &copies
            .iter()
            .map(|c| (c.to.as_raw() as usize, c.at, c.len))
            .collect::<Vec<_>>(),
    );
    count(LEFT_OUT, (copies.len() - all.iter().map(Vec::len).sum::<usize>()) as u64);
    if all.is_empty() {
        return false;
    }
    count(RUNS, all.len() as u64);
    let (kind, steps, scatter) = choose(q, copies, all, way);
    send_chosen(device, q, number, copies, kind, steps, scatter.as_ref())
}

/// [`send_on`] once the queue, the steps and the rows are chosen ([`choose`]).
fn send_chosen(
    device: &ID3D12Device,
    q: &Queue,
    number: u64,
    copies: &[CopyRef<'_>],
    kind: Kind,
    mut steps: Vec<Step>,
    scatter: Option<&Scatter<'_>>,
) -> bool {
    let Some(queue) = q.of(kind) else {
        return false;
    };
    turn(q, queue, kind);
    let finished = crate::host::finished_submission();
    let mut recorders = RECORDERS.lock().unwrap_or_else(|e| e.into_inner());
    let sent = record(
        device,
        q,
        queue,
        number,
        finished,
        &mut recorders,
        copies,
        kind,
        &mut steps,
        scatter,
    );
    drop(recorders);
    match sent {
        Ok(()) => {
            q.unsignalled.store(true, Ordering::Release);
            true
        }
        Err(e) => crate::host::fail(format_args!(
            "copies could not be sent on the {kind:?} queue ({e})"
        )),
    }
}

/// `queue`, of `kind`, made ready for a send: where the last send went to the other queue, it waits for what that
/// queue was sent (signalled there first if it was not yet), one wait a change of queue, so that the sends run in
/// the order they were made and the fence's values are reached in order; and it waits for the tile mappings a send
/// asked for ([`behind_tiles`]).
fn turn(q: &Queue, queue: &ID3D12CommandQueue, kind: Kind) {
    let before = q.last.swap(kind as u8, Ordering::AcqRel);
    // (Before the first send the last queue is the copy queue, which was sent nothing.)
    if before != kind as u8
        && (q.sent.load(Ordering::Acquire) != 0 || q.unsignalled.load(Ordering::Acquire))
    {
        if q.unsignalled.swap(false, Ordering::AcqRel) {
            let other = if before == Kind::Compute as u8 {
                Kind::Compute
            } else {
                Kind::Copy
            };
            if let Some(other) = q.of(other) {
                signal_on(q, other);
            }
        }
        let value = q.sent.load(Ordering::Acquire);
        // SAFETY: a plain query.
        if value != 0 && unsafe { q.fence.GetCompletedValue() } < value {
            // SAFETY: our queue and its fence, at a value whose signal is on the other queue.
            if let Err(e) = unsafe { queue.Wait(&q.fence, value) } {
                crate::host::fail(format_args!(
                    "the {kind:?} queue could not be told to wait for the other ({e})"
                ));
            }
        }
        scount(S_CHANGES, 1);
    }
    tiles_before(queue, kind);
}

/// `steps` recorded and sent to `queue`, of `kind`, for submission `number`: in one list where the list takes a
/// barrier between runs (a group barrier of the copies' own sync and access, and of the rows' where there are rows),
/// else in a list for each run. The rows' table goes in the first list's recorder. With the check on, about once a
/// second, the card's bytes around the send's copies are read back before the send's lists and after them
/// ([`check_begin`], [`check_end`]).
#[allow(clippy::too_many_arguments)]
fn record(
    device: &ID3D12Device,
    q: &Queue,
    queue: &ID3D12CommandQueue,
    number: u64,
    finished: u64,
    recorders: &mut Vec<Recorder>,
    copies: &[CopyRef<'_>],
    kind: Kind,
    steps: &mut [Step],
    scatter: Option<&Scatter<'_>>,
) -> windows::core::Result<()> {
    // (Its list is sent before any recorder is taken for the send's.)
    let check = match scatter {
        Some(s) if checking() => {
            check_begin(device, queue, number, finished, recorders, copies, s)?
        }
        _ => None,
    };
    let mut at = recorder(device, recorders, finished, kind)?;
    let table = match scatter {
        Some(s) => table_with(device, &mut recorders[at], &s.rows)?,
        None => 0,
    };
    // Staged: the rows' sources copied to the staging buffer first, one copy a range, and read as a shader's.
    let staged_at = match scatter.and_then(|s| s.staging.as_ref()) {
        Some(staging) => {
            let buffer = stage_with(device, &mut recorders[at], staging.bytes)?;
            let list = &recorders[at].list;
            // SAFETY: an open list; the sources live until `number` has finished (the caller keeps them), the staging
            // buffer with the recorder; the staging buffer is common at the boundary, promoted to a copy's
            // destination by its first copy, then moved to a shader's read.
            unsafe {
                for &(source, from, len, to) in &staging.copies {
                    list.CopyBufferRegion(&buffer, to, source, from, len);
                }
                list.ResourceBarrier(&[crate::host::transition(
                    &buffer,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                )]);
            }
            // SAFETY: a plain query on a live buffer.
            Some((
                unsafe { buffer.GetGPUVirtualAddress() },
                (staging.bytes & !3) as u32,
            ))
        }
        None => None,
    };
    let mut barrier = recorders[at].list.cast::<ID3D12GraphicsCommandList7>().ok();
    let (mut lists, mut sends, mut bytes, mut copied) = (0u64, 0u64, 0u64, 0u64);
    let mut local = [0u64; 2 * COPY_CLASSES];
    let (sync, access) = match scatter {
        Some(_) => (
            D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_COPY.0 | D3D12_BARRIER_SYNC_COMPUTE_SHADING.0),
            D3D12_BARRIER_ACCESS(
                D3D12_BARRIER_ACCESS_COPY_DEST.0 | D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0,
            ),
        ),
        None => (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_DEST),
    };
    let group = D3D12_GLOBAL_BARRIER {
        SyncBefore: sync,
        SyncAfter: sync,
        AccessBefore: access,
        AccessAfter: access,
    };
    let groups = [D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pGlobalBarriers: &group,
        },
    }];
    let send = |list: &ID3D12GraphicsCommandList| -> windows::core::Result<()> {
        // SAFETY: the list is open and recorded.
        unsafe { list.Close()? };
        // SAFETY: a closed list of the queue's type.
        unsafe { queue.ExecuteCommandLists(&[Some(list.cast()?)]) };
        Ok(())
    };
    let (mut open, mut bound) = (true, false);
    for step in steps.iter_mut() {
        if !open {
            at = recorder(device, recorders, finished, kind)?;
            barrier = recorders[at].list.cast::<ID3D12GraphicsCommandList7>().ok();
            (open, bound) = (true, false);
        }
        let list = recorders[at].list.clone();
        match step {
            Step::Barrier => match &barrier {
                // SAFETY: a global barrier on the open list, which the group borrows only for the call.
                Some(b) => unsafe { b.Barrier(&groups) },
                // The next run goes in a list of its own, after this one.
                None => {
                    send(&list)?;
                    recorders[at].sent_in = number;
                    (lists, sends, open) = (lists + 1, sends + 1, false);
                }
            },
            Step::Copies(run) => {
                for (first, len) in joined(copies, run) {
                    let c = &copies[first];
                    // SAFETY: both buffers live (the caller keeps them until `number` has finished); the
                    // destination is promoted to COPY_DEST by its first copy, and decays to common after.
                    unsafe { list.CopyBufferRegion(c.to, c.at, c.from, c.offset, len) };
                    copied += 1;
                    bytes += len;
                    local[2 * c.class as usize] += 1;
                    local[2 * c.class as usize + 1] += len;
                }
            }
            &mut Step::Dispatch {
                first,
                count,
                group,
            } => {
                let s = scatter.ok_or_else(windows::core::Error::empty)?;
                dispatch(
                    &list,
                    s,
                    table,
                    (first, count),
                    slots(s, group, staged_at),
                    !bound,
                );
                bound = true;
            }
        }
    }
    if open {
        let list = recorders[at].list.clone();
        send(&list)?;
        recorders[at].sent_in = number;
        (lists, sends) = (lists + 1, sends + 1);
    }
    count(COPIES, copied);
    count(BYTES, bytes);
    count(LISTS, lists);
    count(SENDS, sends);
    for (at, n) in local.into_iter().enumerate() {
        if n != 0 {
            CLASS_COUNTS[at].fetch_add(n, Ordering::Relaxed);
        }
    }
    if let (Some(s), Some(check)) = (scatter, check) {
        check_end(device, q, queue, number, finished, recorders, s, check)?;
    }
    Ok(())
}

/// `LEONIDA_HEAP_SCATTER=check`: about once a second, a send of rows reads the card's bytes around the fed heap's
/// copies back before its lists and after them, and once the fence has passed that send, a signal compares them with
/// the copies' bytes ([`compare`]): "differing" and "beside" in the line must stay 0. Read once.
fn checking() -> bool {
    variant().check
}

/// The card's bytes in `ranges` (packed one after the other) read back before a send of rows and after it; the bytes
/// the send's copies put there and which of them a copy writes ([`scatter::expected`]); and the fence value after
/// which both read-backs hold them.
struct Check {
    before: ID3D12Resource,
    after: ID3D12Resource,
    ranges: Vec<(u64, u64)>,
    expected: Vec<u8>,
    held: Vec<bool>,
    value: u64,
}

// SAFETY: D3D12 objects (free-threaded) and plain data.
unsafe impl Send for Check {}

/// The check waiting for its fence, and when the last was sent.
static CHECK: Mutex<(Option<Check>, Option<Instant>)> = Mutex::new((None, None));

/// A read-back buffer of `bytes`.
fn read_back_buffer(device: &ID3D12Device, bytes: u64) -> windows::core::Result<ID3D12Resource> {
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain descriptions that outlive the call.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_READBACK,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes.max(1),
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut made,
        )?;
    }
    made.ok_or_else(windows::core::Error::empty)
}

/// The card's `ranges` copied into `into`, packed, by a list of their own sent to `queue` for submission `number`
/// (the card is promoted to a copy's source by its first copy: it is common at a boundary).
#[allow(clippy::too_many_arguments)]
fn read_back_into(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    number: u64,
    finished: u64,
    recorders: &mut Vec<Recorder>,
    card: &ID3D12Resource,
    ranges: &[(u64, u64)],
    into: &ID3D12Resource,
) -> windows::core::Result<()> {
    let at = recorder(device, recorders, finished, Kind::Compute)?;
    let list = recorders[at].list.clone();
    let mut packed = 0;
    for &(place, len) in ranges {
        // SAFETY: an open list; the card lives until `number` has finished, the read-back until compared.
        unsafe { list.CopyBufferRegion(into, packed, card, place, len) };
        packed += len;
    }
    // SAFETY: the list is open and recorded; a closed list of the queue's type.
    unsafe {
        list.Close()?;
        queue.ExecuteCommandLists(&[Some(list.cast()?)]);
    }
    recorders[at].sent_in = number;
    Ok(())
}

/// [`checking`], before a send of rows `s`: where no check waits and the last is a second old, the card's bytes around
/// the send's copies of the fed heap ([`scatter::check_ranges`]) are read back before the send's lists, and the bytes
/// the copies put there are taken from the copies' sources now, in queue order ([`scatter::expected`]: from the
/// copies, not the rows). `None` where no check is due, or where a copy lies past its source or the card (none
/// should: such a send goes as copies, [`scatter::Kept::Past`]).
#[allow(clippy::too_many_arguments)]
fn check_begin(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    number: u64,
    finished: u64,
    recorders: &mut Vec<Recorder>,
    copies: &[CopyRef<'_>],
    s: &Scatter<'_>,
) -> windows::core::Result<Option<Check>> {
    let mut state = CHECK.lock().unwrap_or_else(|e| e.into_inner());
    if state.0.is_some()
        || state
            .1
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1))
    {
        return Ok(None);
    }
    let heap: Vec<&CopyRef<'_>> = copies
        .iter()
        .filter(|c| c.class == CopyClass::Heap && c.to.as_raw() == s.card.as_raw())
        .collect();
    let card_bytes = u64::from(s.card_bytes);
    // The sources, each mapped once for reading, with its bytes.
    let mut mapped: Vec<(&ID3D12Resource, *const u8, u64)> = Vec::new();
    for c in &heap {
        if mapped.iter().any(|(m, ..)| m.as_raw() == c.from.as_raw()) {
            continue;
        }
        let bytes = width(c.from);
        let mut data = std::ptr::null_mut();
        // SAFETY: an upload buffer, mapped for reading whole.
        unsafe {
            c.from.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: bytes as usize,
                }),
                Some(&mut data),
            )?
        };
        mapped.push((c.from, data.cast_const().cast(), bytes));
    }
    let source = |c: &CopyRef<'_>| {
        mapped
            .iter()
            .find(|(m, ..)| m.as_raw() == c.from.as_raw())
            .map(|&(_, at, bytes)| (at, bytes))
    };
    let inside = heap.iter().all(|&c| {
        c.at + c.len <= card_bytes && source(c).is_some_and(|(_, bytes)| c.offset + c.len <= bytes)
    });
    let made = inside.then(|| {
        let places: Vec<(u64, u64)> = heap.iter().map(|c| (c.at, c.len)).collect();
        let ranges = scatter::check_ranges(&places, card_bytes);
        let (expected, held) = scatter::expected(&places, &ranges, |i| {
            let (at, _) = source(heap[i]).expect("mapped above");
            // SAFETY: inside the source's mapping (`inside`).
            unsafe {
                std::slice::from_raw_parts(at.add(heap[i].offset as usize), heap[i].len as usize)
            }
        });
        (ranges, expected, held)
    });
    for &(source, ..) in &mapped {
        // SAFETY: mapped above; nothing was written.
        unsafe { source.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 })) };
    }
    let Some((ranges, expected, held)) = made else {
        return Ok(None);
    };
    let total = expected.len() as u64;
    let (before, after) = (
        read_back_buffer(device, total)?,
        read_back_buffer(device, total)?,
    );
    read_back_into(
        device, queue, number, finished, recorders, s.card, &ranges, &before,
    )?;
    state.1 = Some(Instant::now());
    Ok(Some(Check {
        before,
        after,
        ranges,
        expected,
        held,
        value: 0,
    }))
}

/// [`check_begin`]'s check, after the send's lists: the second read-back, and the check waits for the fence value the
/// next signal gives, behind this send.
#[allow(clippy::too_many_arguments)]
fn check_end(
    device: &ID3D12Device,
    q: &Queue,
    queue: &ID3D12CommandQueue,
    number: u64,
    finished: u64,
    recorders: &mut Vec<Recorder>,
    s: &Scatter<'_>,
    mut check: Check,
) -> windows::core::Result<()> {
    read_back_into(
        device,
        queue,
        number,
        finished,
        recorders,
        s.card,
        &check.ranges,
        &check.after,
    )?;
    check.value = q.sent.load(Ordering::Acquire) + 1;
    CHECK.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(check);
    Ok(())
}

/// [`checking`]: the check waiting, once the fence has passed its value, compared ([`scatter::compare`]) and counted
/// (a warning, once, at the first byte that differed or changed).
fn compare(q: &Queue) {
    let landed = {
        let mut check = CHECK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a plain query.
        let done = unsafe { q.fence.GetCompletedValue() };
        check.0.take_if(|c| c.value <= done)
    };
    let Some(c) = landed else { return };
    let len = c.expected.len();
    let read = |buffer: &ID3D12Resource| -> Option<Vec<u8>> {
        let mut data = std::ptr::null_mut();
        // SAFETY: a read-back buffer of at least `len` bytes, which the card is done with; its mapping, `len` bytes;
        // nothing was written.
        unsafe {
            buffer
                .Map(
                    0,
                    Some(&D3D12_RANGE { Begin: 0, End: len }),
                    Some(&mut data),
                )
                .ok()?;
            let bytes = std::slice::from_raw_parts(data.cast_const().cast::<u8>(), len).to_vec();
            buffer.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            Some(bytes)
        }
    };
    let (Some(before), Some(after)) = (read(&c.before), read(&c.after)) else {
        return;
    };
    let seen = scatter::compare(&before, &after, &c.expected, &c.held);
    scount(S_CHECKED, len as u64);
    scount(S_DIFFERING, seen.differing);
    scount(S_BESIDE, seen.beside);
    if let Some(first) = seen.first {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            let (mut packed, mut place) = (0u64, 0u64);
            for &(at, n) in &c.ranges {
                if (first as u64) < packed + n {
                    place = at + (first as u64 - packed);
                    break;
                }
                packed += n;
            }
            tracing::warn!(
                "the fed graphics heap's rows: of {len} bytes read back, {} differ from the copies' and {} beside them \
                 changed, the first at {place:#x} of the card buffer (LEONIDA_HEAP_SCATTER=check, said once)",
                seen.differing,
                seen.beside
            );
        }
    }
}

/// The places and bytes of the sources dispatch `group` reads, a slot each: the group's sources (a source there is
/// none of is the group's first again, with no bytes, which no row names), or `staged`'s buffer in slot 0 (and in the
/// others, with no bytes).
fn slots(
    s: &Scatter<'_>,
    group: u32,
    staged: Option<(u64, u32)>,
) -> [(u64, u32); scatter::SOURCES] {
    if let Some((place, bytes)) = staged {
        return std::array::from_fn(|i| (place, if i == 0 { bytes } else { 0 }));
    }
    let base = group as usize * scatter::SOURCES;
    std::array::from_fn(|i| match s.sources.get(base + i).or(s.sources.get(base)) {
        // SAFETY: a plain query on a live buffer.
        Some(&(source, bytes)) => (
            unsafe { source.GetGPUVirtualAddress() },
            if s.sources.get(base + i).is_some() {
                bytes
            } else {
                0
            },
        ),
        None => (0, 0),
    })
}

/// One dispatch of rows `[first, first + count)` (`rows`) of the table at `table` on the card, reading the sources at
/// `sources` ([`slots`]), into open compute list `list`; `bind`: the pass is set on the list first.
fn dispatch(
    list: &ID3D12GraphicsCommandList,
    s: &Scatter<'_>,
    table: u64,
    rows: (u32, u32),
    sources: [(u64, u32); scatter::SOURCES],
    bind: bool,
) {
    let (first, count) = rows;
    let mut constants = [first, count, s.card_bytes, 0, 0, 0, 0, 0];
    for (i, &(_, bytes)) in sources.iter().enumerate() {
        constants[4 + i] = bytes;
    }
    // SAFETY: an open compute list; the sources, the table and the card live until the submission has finished (the
    // caller's, and the recorder's), each a root view at a multiple of 4; the card's bytes and the sources' bound
    // every access (`scatter::SOURCE`).
    unsafe {
        if bind {
            list.SetComputeRootSignature(&s.pass.root);
            list.SetPipelineState(&s.pass.pso);
        }
        list.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
        for (i, &(place, _)) in sources.iter().enumerate() {
            list.SetComputeRootShaderResourceView(1 + i as u32, place);
        }
        list.SetComputeRootShaderResourceView(5, table);
        list.SetComputeRootUnorderedAccessView(6, s.card.GetGPUVirtualAddress());
        list.Dispatch(count, 1, 1);
    }
}

/// The frame line's throttle ([`line`]): at most one line a second; the frames of the calls in between are held for
/// the next line, and the counts stay where they are until a line takes them.
struct Throttle {
    /// When the last line was written, in milliseconds from the first call (0: none yet).
    last: AtomicU64,
    frames: Mutex<f64>,
}

impl Throttle {
    const fn new() -> Self {
        Throttle {
            last: AtomicU64::new(0),
            frames: Mutex::new(0.0),
        }
    }

    /// At `now` (milliseconds, more than 0), with `frames` since the last call: the frames since the last line where
    /// a line is due, else `None`, the frames held for it.
    fn due(&self, now: u64, frames: f64) -> Option<f64> {
        let mut held = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        *held += frames;
        let last = self.last.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < 1000 {
            return None;
        }
        self.last.store(now, Ordering::Relaxed);
        Some(std::mem::take(&mut *held))
    }
}

/// The scatter's part of the frame line ([`line`]): `c` the counts of [`SCATTER`] over `frames`; nothing where they
/// are all 0 (the switch off).
fn scatter_words(c: &[u64; 19], frames: f64) -> String {
    if c.iter().all(|&v| v == 0) {
        return String::new();
    }
    let n = |at: usize| c[at] as f64 / frames;
    format!(
        "; as rows (LEONIDA_HEAP_SCATTER), per frame: {:.1} sends of rows, {:.1} kept as copies ({:.1} for an upload \
         buffer of its own, {:.1} for another reason, {:.1} with no pass), {:.1} sends of copies on the compute queue \
         (=queue), {:.0} copies as {:.0} rows ({:.2} MB) in {:.1} dispatches, {:.1} barriers between runs, {:.0} words \
         written in part, {:.2} KB of rows, {:.1} copies of the rows' sources to the card's memory ({:.2} MB); since the \
         last line: {} sends with a copy past its card's or source's last word (as copies), {} changes of queue, {} \
         bytes checked, {} of them differing, {} beside the copies changed",
        n(S_SENDS),
        n(S_KEPT_OWN) + n(S_KEPT_OTHER) + n(S_KEPT_PASS),
        n(S_KEPT_OWN),
        n(S_KEPT_OTHER),
        n(S_KEPT_PASS),
        n(S_QUEUE_COPIES),
        n(S_COPIES),
        n(S_ROWS),
        n(S_BYTES) / 1e6,
        n(S_DISPATCHES),
        n(S_BARRIERS),
        n(S_MASKED),
        n(S_TABLE) / 1e3,
        n(S_STAGE_COPIES),
        n(S_STAGE_BYTES) / 1e6,
        c[S_REFUSED],
        c[S_CHANGES],
        c[S_CHECKED],
        c[S_DIFFERING],
        c[S_BESIDE],
    )
}

fn scount(at: usize, n: u64) {
    if n != 0 {
        SCATTER[at].fetch_add(n, Ordering::Relaxed);
    }
}

/// Under the submission lock, once a submission's copies are sent: the copy queue's fence signalled behind what
/// it was sent since its last signal, and the last value signalled (0 while the queue is not made), which the
/// submission's lists go behind ([`behind`]). So one submission's sends take one signal. For a host of another
/// device than the queue's, `device`, 0 and no signal ([`Queue::device`]; a warning the first time, [`turned_away`]).
pub(crate) fn signal(device: &ID3D12Device) -> u64 {
    let Some(Some(q)) = QUEUE.get() else { return 0 };
    if !q.made_on(device) {
        turned_away("a host");
        return 0;
    }
    if q.unsignalled.swap(false, Ordering::AcqRel) {
        // The queue the last send went to, behind every send before it ([`turn`]).
        signal_on(q, q.last_queue());
    }
    observe(q);
    if checking() {
        compare(q);
    }
    q.sent.load(Ordering::Acquire)
}

/// The fence signalled on `queue` at the value after the last, behind everything sent to it.
fn signal_on(q: &Queue, queue: &ID3D12CommandQueue) {
    let value = q.sent.load(Ordering::Acquire) + 1;
    // SAFETY: one of our queues and its fence.
    match unsafe { queue.Signal(&q.fence, value) } {
        Ok(()) => {
            q.sent.store(value, Ordering::Release);
            q.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back((value, Instant::now()));
            count(SIGNALS, 1);
        }
        Err(e) => crate::host::fail(format_args!(
            "the copy queue's fence could not be signalled ({e})"
        )),
    }
}

/// Values signalled that the fence has reached by now: counted, with the time since their signal.
fn observe(q: &Queue) {
    // SAFETY: a plain query.
    let done = unsafe { q.fence.GetCompletedValue() };
    let mut pending = q.pending.lock().unwrap_or_else(|e| e.into_inner());
    while let Some(&(value, at)) = pending.front() {
        if value > done {
            break;
        }
        pending.pop_front();
        let us = at.elapsed().as_micros() as u64;
        count(SEEN, 1);
        count(SEEN_US, us);
        COUNTS[SEEN_MAX_US].fetch_max(us, Ordering::Relaxed);
    }
}

/// Host queue `queue` runs nothing sent to it from here on before the copy queue has run what it was sent up to
/// `value` ([`signal`]): a wait on the queue for that value, unless that queue was told to wait for that much before
/// or the fence has reached it, or the queue is of another device than the copy queue's ([`Queue::device`]; a queue
/// whose device cannot be asked waits, [`Queue::waits_for`]). Called by the thread that sends a submission's lists,
/// before them.
pub(crate) fn behind(queue: &ID3D12CommandQueue, value: u64) {
    if value == 0 {
        return;
    }
    let Some(Some(q)) = QUEUE.get() else { return };
    let mut table = q.waited.lock().unwrap_or_else(|e| e.into_inner());
    let at = match table.iter().position(|(held, ..)| held.as_raw() == queue.as_raw()) {
        Some(at) => at,
        None => {
            let mut device: Option<ID3D12Device> = None;
            // SAFETY: a plain query on a live queue.
            let asked = unsafe { queue.GetDevice(&mut device) }.ok().and(device);
            table.push((queue.clone(), 0, q.waits_for(asked.as_ref())));
            table.len() - 1
        }
    };
    let (_, waited, ours) = &mut table[at];
    if !*ours {
        turned_away("a host queue");
        return;
    }
    if value <= *waited {
        return;
    }
    *waited = value;
    count(BEHIND, 1);
    // SAFETY: a plain query.
    if unsafe { q.fence.GetCompletedValue() } >= value {
        return;
    }
    // SAFETY: the host's queue and the copy queue's fence, at a value whose signal is on the copy queue.
    if let Err(e) = unsafe { queue.Wait(&q.fence, value) } {
        crate::host::fail(format_args!("the host's queue could not be told to wait for the copy queue ({e})"));
    }
    // For the card-time report: the graphics queue's next submission stands behind the copy queue.
    crate::cardzones::behind(crate::queues::GRAPHICS, crate::cardzones::WAIT_COPY);
    count(NOT_REACHED, 1);
}

/// The frame line of the copy queue: at most one a second, at the info level, when the heap's copies went to it
/// ([`wanted`]): per frame, the copies queued by the title's announcements (in diagnostics builds, the fed graphics
/// heap's part, `heap_words`), those sent
/// (after the covered ones are left out and neighbours joined) and their megabytes, the lists and
/// `ExecuteCommandLists` calls and the sends' runs, the fence signals; the submissions put behind the copies and of them those it had not
/// reached when the wait was put (the lists' queue then waits on the card); and how long the fence took, from its
/// signal to being seen reached at the next submission, on average and the longest. (The render's wait itself is not
/// told apart on the PC: the time from the signal is what the copy queue took to run what it was sent.)
pub(crate) fn line(frames: f64) {
    if !crate::event_memory::on() {
        return;
    }
    // The counts are taken only when a line is written: those of a call the throttle skips go in the next line.
    static THROTTLE: Throttle = Throttle::new();
    static START: OnceLock<Instant> = OnceLock::new();
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    let Some(frames) = THROTTLE.due(now, frames) else {
        return;
    };
    let c: [u64; 13] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    let k: [u64; 2 * COPY_CLASSES] =
        std::array::from_fn(|i| CLASS_COUNTS[i].swap(0, Ordering::Relaxed));
    let rows: [u64; 19] = std::array::from_fn(|i| SCATTER[i].swap(0, Ordering::Relaxed));
    #[cfg(feature = "diagnostics")]
    let taken = crate::heapfeed::taken_since();
    if c.iter().all(|&v| v == 0) {
        return;
    }
    let n = |v: u64| v as f64 / frames;
    let seen = c[SEEN].max(1) as f64;
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let class = |at: usize| (n(k[2 * at]), mb(k[2 * at + 1]));
    let [h, o, t, w] = [0, 1, 2, 3].map(class);
    #[cfg(feature = "diagnostics")]
    let heap = heap_words(taken, h.0, frames);
    #[cfg(not(feature = "diagnostics"))]
    let heap = "";
    let rows = scatter_words(&rows, frames);
    tracing::info!(
        "the fed graphics heap's copy queue per frame: copies queued {:.0}{heap}, sent {:.0} ({:.2} MB; {:.0} covered by later \
         copies left out; sent (MB) of the fed graphics heap {:.1} ({:.2}), of buffer objects {:.1} ({:.2}), of taken \
         buffers {:.1} ({:.2}), of pieces {:.1} ({:.2})), {:.1} lists, {:.1} sends ({:.1} runs), {:.1} fence signals; \
         submissions put behind it {:.1}, of them {:.1} with the copies not run yet; fence signal to seen done {:.2} ms on \
         average, {:.2} ms longest ({} seen){rows}",
        n(c[QUEUED]),
        n(c[COPIES]),
        c[BYTES] as f64 / 1e6 / frames,
        n(c[LEFT_OUT]),
        h.0,
        h.1,
        o.0,
        o.1,
        t.0,
        t.1,
        w.0,
        w.1,
        n(c[LISTS]),
        n(c[SENDS]),
        n(c[RUNS]),
        n(c[SIGNALS]),
        n(c[BEHIND]),
        n(c[NOT_REACHED]),
        c[SEEN_US] as f64 / 1000.0 / seen,
        c[SEEN_MAX_US] as f64 / 1000.0,
        c[SEEN],
    );
}


/// Diagnostics builds: the fed graphics heap's part of the frame line ([`line`]), per frame: the pieces its feed queued
/// (one a range of an announcement cut around the card's own ranges, the first fill's included), the copies they made
/// once the feed joined adjacent ones (`crate::heapfeed::Feed::push_queued`), and the copies recorded once the copy
/// queue joined them too ([`joined`]). `taken`: `crate::heapfeed::taken_since`'s (copies, pieces) over `frames`;
/// `recorded`: per frame already.
#[cfg(feature = "diagnostics")]
fn heap_words(taken: [u64; 2], recorded: f64, frames: f64) -> String {
    let [copies, pieces] = taken.map(|v| v as f64 / frames);
    format!(
        " (of the fed graphics heap: {pieces:.0} pieces queued, {copies:.0} copies once adjacent ones were joined, \
         {recorded:.0} recorded)"
    )
}

/// The tile mappings of the pieces' buffers (`crate::sparse`), for the copy queue: the copies into a piece run with its
/// chunks mapped, and the mappings are made on the host's queue, which nothing orders against the copy queue. A fence
/// of its own is signalled on the host's queue behind the mappings sent ([`tiles_sent`]), and the copy queue waits for
/// it before the copies of that send or any later one ([`behind_tiles`]).
struct Tiles {
    fence: ID3D12Fence,
    /// The last value signalled; the last a send asked its queue to wait for ([`behind_tiles`]); and by [`Kind`], the
    /// last each queue was told to wait for (all under the submission lock).
    sent: AtomicU64,
    wanted: AtomicU64,
    waited: [AtomicU64; 2],
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Tiles {}
// SAFETY: as above.
unsafe impl Sync for Tiles {}

static TILES: OnceLock<Option<Tiles>> = OnceLock::new();

fn tiles(device: &ID3D12Device) -> Option<&'static Tiles> {
    TILES
        .get_or_init(|| {
            // SAFETY: plain creation.
            let fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
            let none = || AtomicU64::new(0);
            Some(Tiles {
                fence,
                sent: none(),
                wanted: none(),
                waited: [none(), none()],
            })
        })
        .as_ref()
}

/// A send mapped chunks of the pieces' buffers on `host_queue` (`crate::sparse::send`, under the submission lock): a
/// fence of their own is signalled behind them there, for the copy queue ([`behind_tiles`]).
pub(crate) fn tiles_sent(device: &ID3D12Device, host_queue: &ID3D12CommandQueue) {
    let Some(t) = tiles(device) else { return };
    let value = t.sent.load(Ordering::Relaxed) + 1;
    // SAFETY: our queue and a fence of ours.
    if let Err(e) = unsafe { host_queue.Signal(&t.fence, value) } {
        crate::host::fail(format_args!("the tile mappings' fence could not be signalled on the host's queue ({e})"));
    }
    t.sent.store(value, Ordering::Relaxed);
}

/// The queue the next send goes to (the copy queue, or the compute queue with the fed heap's copies as rows) runs
/// nothing sent to it from then on before the host's queue has mapped every chunk of the pieces' buffers whose
/// mapping was sent so far: the send's queue waits for the mappings' fence ([`tiles_before`]). As before the rows,
/// nothing is asked before the copy queue is made: the send that makes it waits for no mapping. Under the submission
/// lock, as the sends are.
pub(crate) fn behind_tiles(device: &ID3D12Device) {
    // As the base: none before the copy queue is made (the send that makes it waits for no mapping).
    let (Some(t), Some(Some(_))) = (tiles(device), QUEUE.get()) else {
        return;
    };
    t.wanted
        .fetch_max(t.sent.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// Before a send to `queue`, of `kind`: a wait there for the tile mappings a send asked for ([`behind_tiles`]),
/// unless that queue waits for that much already or the fence has reached it.
fn tiles_before(queue: &ID3D12CommandQueue, kind: Kind) {
    let Some(Some(t)) = TILES.get() else { return };
    let value = t.wanted.load(Ordering::Relaxed);
    let waited = &t.waited[kind as usize];
    if value <= waited.load(Ordering::Relaxed) {
        return;
    }
    waited.store(value, Ordering::Relaxed);
    // SAFETY: a plain query.
    if unsafe { t.fence.GetCompletedValue() } >= value {
        return;
    }
    // SAFETY: our queue and a fence of ours, at a value whose signal is on the host's queue.
    if let Err(e) = unsafe { queue.Wait(&t.fence, value) } {
        crate::host::fail(format_args!(
            "the {kind:?} queue could not be told to wait for the tile mappings ({e})"
        ));
    }
    crate::pieces::copies_waited();
}


#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The runs by the straightforward rule: later copies cover earlier ones, a copy that meets its run begins
    /// the next.
    fn reference(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
        let mut later: std::collections::HashMap<usize, Spans> = Default::default();
        let mut kept = vec![false; copies.len()];
        let mut scratch = Vec::new();
        for (i, &(to, at, len)) in copies.iter().enumerate().rev() {
            let later = later.entry(to).or_default();
            if len != 0 && !later.covers(at, at + len) {
                kept[i] = true;
                later.add(at, at + len, &mut scratch);
            }
        }
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut run: std::collections::HashMap<usize, Spans> = Default::default();
        for (i, &(to, at, len)) in copies.iter().enumerate().filter(|&(i, _)| kept[i]) {
            if runs.is_empty() || run.get(&to).is_some_and(|s| s.meets(at, at + len)) {
                runs.push(Vec::new());
                run.clear();
            }
            run.entry(to).or_default().add(at, at + len, &mut scratch);
            runs.last_mut().unwrap().push(i);
        }
        runs
    }

    #[test]
    fn apart_copies_are_one_run_in_their_order() {
        assert_eq!(runs(&[(1, 100, 10), (1, 0, 10), (1, 50, 10)]), vec![vec![0, 1, 2]]);
        assert_eq!(runs(&[(1, 0, 10), (1, 10, 10)]), vec![vec![0, 1]]);
        assert!(runs(&[]).is_empty());
        assert!(runs(&[(1, 5, 0)]).is_empty());
    }

    #[test]
    fn a_copy_that_later_ones_cover_is_left_out_and_one_that_meets_begins_a_run() {
        assert_eq!(runs(&[(1, 0, 20), (1, 0, 10), (1, 10, 10)]), vec![vec![1, 2]]);
        assert_eq!(runs(&[(1, 5, 10), (1, 0, 10), (1, 10, 10)]), vec![vec![1, 2]]);
        assert_eq!(runs(&[(1, 0, 10), (1, 5, 10)]), vec![vec![0], vec![1]]);
        assert_eq!(runs(&[(1, 0, 10), (1, 10, 10), (1, 5, 10)]), vec![vec![0, 1], vec![2]]);
    }

    /// The `ExecuteCommandLists` calls and lists of the copy queue since its last line ([`COUNTS`]).
    pub(crate) fn sends_and_lists() -> (u64, u64) {
        (COUNTS[SENDS].load(Ordering::Relaxed), COUNTS[LISTS].load(Ordering::Relaxed))
    }

    /// The copies handed to [`send`] since the last line, before the covered ones are left out and neighbours joined.
    pub(crate) fn copies_queued() -> u64 {
        COUNTS[QUEUED].load(Ordering::Relaxed)
    }

    /// The runs of the sends since the last line ([`RUNS`]).
    pub(crate) fn runs_counted() -> u64 {
        COUNTS[RUNS].load(Ordering::Relaxed)
    }

    /// The copies [`send`] left out since the last line, all of their bytes written by later copies of their send.
    pub(crate) fn left_out() -> u64 {
        COUNTS[LEFT_OUT].load(Ordering::Relaxed)
    }

    /// The runs [`send`] makes of `copies` (a barrier, or a list of its own, between two).
    pub(crate) fn runs_of(copies: &[CopyRef<'_>]) -> usize {
        runs(&copies.iter().map(|c| (c.to.as_raw() as usize, c.at, c.len)).collect::<Vec<_>>()).len()
    }

    /// The fed heap's part of the frame line says, per frame and in this order, the pieces queued (before the feed's
    /// join), the copies once joined, and those recorded (after the copy queue's join too): 6 copies holding 10 pieces
    /// over 2 frames, 2 recorded a frame.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_lines_heap_part_says_the_pieces_queued_then_the_copies_joined_then_those_recorded() {
        assert_eq!(
            heap_words([6, 10], 2.0, 2.0),
            " (of the fed graphics heap: 5 pieces queued, 3 copies once adjacent ones were joined, 2 recorded)"
        );
    }

    /// The copies and bytes sent by class since the last line ([`CLASS_COUNTS`]).
    pub(crate) fn classes() -> [u64; 2 * COPY_CLASSES] {
        std::array::from_fn(|i| CLASS_COUNTS[i].load(Ordering::Relaxed))
    }

    /// Signals the copy queue and waits until it has run what it was sent.
    pub(crate) fn run_all() {
        let Some(Some(q)) = QUEUE.get() else { panic!("the copy queue was made") };
        let value = signal(&q.device);
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { q.fence.GetCompletedValue() } < value {
            assert!(began.elapsed().as_secs() < 30, "the copy queue ran the copies");
            std::thread::yield_now();
        }
    }

    /// A buffer of `bytes` in heap `heap`, in state `state`, on the software adapter.
    pub(crate) fn warp_buffer(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, bytes: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain descriptions that outlive the call.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: bytes,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    state,
                    None,
                    &mut made,
                )
                .expect("a buffer on the software adapter");
        }
        made.expect("a buffer")
    }

    /// The first `len` bytes of `buffer` (a buffer the card is done with), copied into a read-back buffer on a copy
    /// queue of its own on the software adapter and read there.
    pub(crate) fn read_back(device: &ID3D12Device, buffer: &ID3D12Resource, len: u64) -> Vec<u8> {
        let back = warp_buffer(device, D3D12_HEAP_TYPE_READBACK, len, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: plain creation, a list of one copy between two live buffers, a wait for it, and a read of the
        // read-back buffer's mapping once the copy has run.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })
                .expect("a copy queue");
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).expect("an allocator");
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).expect("a list");
            list.CopyBufferRegion(&back, 0, buffer, 0, len);
            list.Close().expect("the list closes");
            queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("signalled");
            let began = Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(began.elapsed().as_secs() < 30, "the read-back copy ran");
                std::thread::yield_now();
            }
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).expect("a read-back buffer maps");
            std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec()
        }
    }

    /// The model's one send per submission (`small_and_heap_send` into `copy_send_refs`): the copies of the fed heap,
    /// of buffer objects, of taken buffers and of pieces go to the copy queue in one call, one list and one
    /// `ExecuteCommandLists`, counted by class.
    #[test]
    fn copies_of_every_class_go_in_one_send_counted_by_class() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let upload = warp_buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 4096, D3D12_RESOURCE_STATE_GENERIC_READ);
        let cards: Vec<ID3D12Resource> =
            (0..4).map(|_| warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_STATE_COMMON)).collect();
        let copy = |class, to: usize, offset, at, len| CopyRef {
            class,
            to: &cards[to],
            from: &upload,
            arena: false,
            offset,
            at,
            len,
        };
        let copies = [
            copy(CopyClass::Pieces, 0, 0, 0, 256),
            copy(CopyClass::Object, 1, 256, 0, 512),
            copy(CopyClass::Taken, 2, 768, 0, 128),
            copy(CopyClass::Heap, 3, 1024, 1024, 64),
            copy(CopyClass::Heap, 3, 1088, 2048, 32),
        ];
        let sends = COUNTS[SENDS].load(Ordering::Relaxed);
        let lists = COUNTS[LISTS].load(Ordering::Relaxed);
        let classes: [u64; 2 * COPY_CLASSES] = std::array::from_fn(|i| CLASS_COUNTS[i].load(Ordering::Relaxed));
        assert!(send(&device, u64::MAX, &copies));
        assert_eq!(COUNTS[SENDS].load(Ordering::Relaxed) - sends, 1, "one ExecuteCommandLists");
        assert_eq!(COUNTS[LISTS].load(Ordering::Relaxed) - lists, 1, "one list");
        let by_class: [u64; 2 * COPY_CLASSES] = std::array::from_fn(|i| CLASS_COUNTS[i].load(Ordering::Relaxed) - classes[i]);
        // (Copies, bytes) of the heap, objects, taken buffers and pieces.
        assert_eq!(by_class, [2, 96, 1, 512, 1, 128, 1, 256]);
        // The card is done with the buffers before they go.
        let value = signal(&device);
        let Some(Some(q)) = QUEUE.get() else { panic!("the copy queue was made") };
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { q.fence.GetCompletedValue() } < value {
            assert!(began.elapsed().as_secs() < 30, "the copy queue ran the copies");
            std::thread::yield_now();
        }
    }

    /// The model's `copy_send_refs`: copies in two runs (the second writes a byte the first writes) go in one list,
    /// a barrier between the runs, and one `ExecuteCommandLists`, where the list takes the barrier.
    #[test]
    fn two_runs_go_in_one_list() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let upload = warp_buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copies = [
            CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &upload,
                arena: false,
                offset: 0,
                at: 0,
                len: 64,
            },
            CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &upload,
                arena: false,
                offset: 128,
                at: 32,
                len: 64,
            },
        ];
        assert_eq!(runs(&copies.iter().map(|c| (c.to.as_raw() as usize, c.at, c.len)).collect::<Vec<_>>()).len(), 2);
        // Whether a list of the copy queue's type takes a global barrier here.
        // SAFETY: plain creation.
        let probe: ID3D12GraphicsCommandList = unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).expect("an allocator");
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).expect("a list")
        };
        let barrier = probe.cast::<ID3D12GraphicsCommandList7>().is_ok();
        let ((sends, lists), runs_before) = (sends_and_lists(), runs_counted());
        assert!(send(&device, u64::MAX, &copies));
        let (sends_now, lists_now) = sends_and_lists();
        let one = if barrier { 1 } else { 2 };
        assert_eq!((sends_now - sends, lists_now - lists), (one, one), "barrier between runs: {barrier}");
        assert_eq!(runs_counted() - runs_before, 2, "the send's runs counted");
        run_all();
    }

    /// The model's `copy_send_refs`: copies that follow each other in their upload buffer and their destination are
    /// joined only within one class, so that each class's count stays its own.
    #[test]
    fn copies_of_two_classes_are_not_joined() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let upload = warp_buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copies = [
            CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &upload,
                arena: false,
                offset: 0,
                at: 0,
                len: 64,
            },
            CopyRef {
                class: CopyClass::Taken,
                to: &card,
                from: &upload,
                arena: false,
                offset: 64,
                at: 64,
                len: 64,
            },
            CopyRef {
                class: CopyClass::Taken,
                to: &card,
                from: &upload,
                arena: false,
                offset: 128,
                at: 128,
                len: 64,
            },
        ];
        let copied = COUNTS[COPIES].load(Ordering::Relaxed);
        let classes: [u64; 2 * COPY_CLASSES] = std::array::from_fn(|i| CLASS_COUNTS[i].load(Ordering::Relaxed));
        assert!(send(&device, u64::MAX, &copies));
        assert_eq!(COUNTS[COPIES].load(Ordering::Relaxed) - copied, 2, "the taken pair joined, not the heap's");
        let by_class: [u64; 2 * COPY_CLASSES] = std::array::from_fn(|i| CLASS_COUNTS[i].load(Ordering::Relaxed) - classes[i]);
        assert_eq!(by_class, [1, 64, 0, 0, 1, 128, 0, 0]);
        let value = signal(&device);
        let Some(Some(q)) = QUEUE.get() else { panic!("the copy queue was made") };
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { q.fence.GetCompletedValue() } < value {
            assert!(began.elapsed().as_secs() < 30, "the copy queue ran the copies");
            std::thread::yield_now();
        }
    }

    /// Two copies of the fed heap whose lengths are not multiples of 16 (its pieces are cut exactly,
    /// `crate::staging::Staging::exact`): one copy where they follow each other in the card buffer and in their
    /// upload buffer, two where there is a gap in either (where a staging that rounds to 16 puts the second piece,
    /// for one).
    #[test]
    fn heap_copies_of_odd_lengths_that_touch_on_both_sides_are_one() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let upload = warp_buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let pair = |offset, at| {
            [
                CopyRef {
                    class: CopyClass::Heap,
                    to: &card,
                    from: &upload,
                    arena: false,
                    offset: 0,
                    at: 100,
                    len: 20,
                },
                CopyRef {
                    class: CopyClass::Heap,
                    to: &card,
                    from: &upload,
                    arena: false,
                    offset,
                    at,
                    len: 12,
                },
            ]
        };
        assert_eq!(joined(&pair(20, 120), &mut [0, 1]), [(0, 32)], "touching on both sides");
        assert_eq!(joined(&pair(21, 120), &mut [0, 1]), [(0, 20), (1, 12)], "a gap in the upload buffer");
        assert_eq!(joined(&pair(32, 120), &mut [0, 1]), [(0, 20), (1, 12)], "the second piece on 16");
        assert_eq!(joined(&pair(20, 121), &mut [0, 1]), [(0, 20), (1, 12)], "a gap in the card buffer");
    }

    /// The model's `behind_copies`: the value waited for is kept by queue, so a second host queue is put behind the
    /// copies too, and a queue told to wait for a value is not told again.
    #[test]
    fn each_host_queue_is_put_behind_the_copies_once() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let upload = warp_buffer(&device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = warp_buffer(&device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send(&device, u64::MAX, &[copy]));
        let value = signal(&device);
        assert_ne!(value, 0);
        let direct = || -> ID3D12CommandQueue {
            // SAFETY: plain creation.
            unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }) }
                .expect("a queue on the software adapter")
        };
        let (one, two) = (direct(), direct());
        let before = COUNTS[BEHIND].load(Ordering::Relaxed);
        behind(&one, value);
        behind(&two, value);
        behind(&one, value);
        assert_eq!(COUNTS[BEHIND].load(Ordering::Relaxed) - before, 2, "each queue once");
        let Some(Some(q)) = QUEUE.get() else { panic!("the copy queue was made") };
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { q.fence.GetCompletedValue() } < value {
            assert!(began.elapsed().as_secs() < 30, "the copy queue ran the copies");
            std::thread::yield_now();
        }
    }

    #[test]
    fn runs_match_the_straightforward_rule_over_random_cases() {
        let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
        let mut next = || -> u64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..3000 {
            let n = (next() % 40) as usize;
            let max_at = 1 + (next() % 64);
            let bufs = 1 + next() % 3;
            let case: Vec<(usize, u64, u64)> =
                (0..n).map(|_| ((next() % bufs) as usize, next() % max_at, if next() % 20 == 0 { 0 } else { 1 + next() % 16 })).collect();
            assert_eq!(runs(&case), reference(&case), "{case:?}");
        }
    }

    thread_local! {
        /// The ranges this thread added to span maps ([`Spans::add`]).
        pub(super) static SPANS_ADDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The runs of the edge cases worked out by hand: the grouped runs (`LEONIDA_COPY_RUNS_GROUPED`) are those, and
    /// the plain ones too.
    #[test]
    fn grouped_runs_of_the_edge_cases_are_those_worked_out_by_hand() {
        type Case = (&'static str, &'static [(usize, u64, u64)], &'static [&'static [usize]]);
        let cases: &[Case] = &[
            ("no copies", &[], &[]),
            ("one copy", &[(1, 5, 10)], &[&[0]]),
            ("one copy of no length", &[(1, 5, 0)], &[]),
            ("copies of no length only", &[(1, 5, 0), (1, 0, 0)], &[]),
            ("all overlapping", &[(1, 0, 10), (1, 5, 10), (1, 8, 10)], &[&[0], &[1], &[2]]),
            ("none overlapping", &[(1, 100, 10), (1, 0, 10), (1, 50, 10)], &[&[0, 1, 2]]),
            ("touching, not overlapping", &[(1, 0, 10), (1, 10, 10)], &[&[0, 1]]),
            ("touching on both sides", &[(1, 10, 10), (1, 0, 10), (1, 20, 10)], &[&[0, 1, 2]]),
            ("the same bytes three times: the last kept", &[(1, 0, 10), (1, 0, 10), (1, 0, 10)], &[&[2]]),
            ("a later shorter copy at the same start", &[(1, 0, 10), (1, 0, 4)], &[&[0], &[1]]),
            ("a later longer copy at the same start covers", &[(1, 0, 4), (1, 0, 10)], &[&[1]]),
            ("a later copy inside", &[(1, 0, 10), (1, 2, 4)], &[&[0], &[1]]),
            ("a later copy around", &[(1, 2, 4), (1, 0, 10)], &[&[1]]),
            ("covered by two later ones that touch", &[(1, 0, 20), (1, 0, 10), (1, 10, 10)], &[&[1, 2]]),
            ("one copy left of a group of three", &[(1, 0, 4), (1, 2, 4), (1, 0, 10), (2, 0, 4)], &[&[2, 3]]),
            ("the same bytes of other destinations", &[(1, 0, 10), (2, 0, 10), (1, 0, 10), (3, 0, 10)], &[&[1, 2, 3]]),
            ("a copy of no length amid an overlap", &[(1, 0, 10), (1, 5, 0), (1, 5, 10)], &[&[0], &[2]]),
            ("a copy of no length where two touch", &[(1, 0, 5), (1, 5, 0), (1, 5, 10)], &[&[0, 2]]),
            ("copies apart go on in the run begun", &[(1, 0, 10), (1, 5, 10), (2, 0, 10), (1, 20, 10)], &[&[0], &[1, 2, 3]]),
            ("a copy apart first, then an overlap", &[(2, 0, 10), (1, 0, 10), (1, 5, 10)], &[&[0, 1], &[2]]),
            ("a new run forgets the last one's bytes", &[(1, 0, 10), (1, 5, 10), (1, 0, 3)], &[&[0], &[1, 2]]),
            ("a chain of overlaps, its ends apart", &[(1, 18, 12), (1, 0, 10), (1, 8, 12)], &[&[0, 1], &[2]]),
            ("two groups on one destination", &[(1, 0, 10), (1, 5, 10), (1, 100, 10), (1, 105, 10)], &[&[0], &[1, 2], &[3]]),
        ];
        for &(what, case, want) in cases {
            let want: Vec<Vec<usize>> = want.iter().map(|run| run.to_vec()).collect();
            assert_eq!(grouped_runs(case), want, "grouped: {what}");
            assert_eq!(plain_runs(case), want, "plain: {what}");
        }
    }

    /// A send from `next` of `n` copies on one to four destinations, laid one after the other (touching or apart),
    /// but for `odd` in a hundred that take an earlier copy's: its bytes again, its start with another length, a start
    /// inside it, a range around it, or no length.
    fn laid_out_send(next: &mut impl FnMut() -> u64, n: usize, odd: u64) -> Vec<(usize, u64, u64)> {
        let destinations = 1 + next() % 4;
        let mut ends = vec![0u64; destinations as usize];
        let mut send: Vec<(usize, u64, u64)> = Vec::with_capacity(n);
        for _ in 0..n {
            let d = next() % destinations;
            let copy = if next() % 100 < odd && !send.is_empty() {
                let (to, at, len) = send[(next() % send.len() as u64) as usize];
                match next() % 5 {
                    0 => (to, at, len),
                    1 => (to, at, 1 + next() % 128),
                    2 => (to, at + next() % len.max(1), 1 + next() % 128),
                    3 => (to, at.saturating_sub(next() % 64), len + next() % 256),
                    _ => (to, at + next() % (len + 1), 0),
                }
            } else {
                let at = ends[d as usize] + if next().is_multiple_of(3) { 0 } else { 1 + next() % 64 };
                let len = 1 + next() % 256;
                ends[d as usize] = at + len;
                (0x7ff0_0000_0000 + 0x1_0000 * d as usize, at, len)
            };
            send.push(copy);
        }
        send
    }

    /// The grouped runs (`LEONIDA_COPY_RUNS_GROUPED`) are the plain runs over random sends: small ones on few bytes
    /// (overlaps of every kind), laid-out ones of up to 400 copies, and one of more than 65,535 copies.
    #[test]
    fn grouped_runs_are_the_plain_runs_over_random_sends() {
        let mut seed: u64 = 0x0DDC_0FFE_E15B_AD5E;
        let mut next = move || -> u64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..3000 {
            let n = (next() % 40) as usize;
            let max_at = 1 + (next() % 64);
            let bufs = 1 + next() % 3;
            let case: Vec<(usize, u64, u64)> =
                (0..n).map(|_| ((next() % bufs) as usize, next() % max_at, if next() % 20 == 0 { 0 } else { 1 + next() % 16 })).collect();
            assert_eq!(grouped_runs(&case), plain_runs(&case), "{case:?}");
        }
        // (The laid-out sends must hold what the grouping decides: sends of several runs and copies left out.)
        let (mut split, mut left) = (0, 0);
        for round in 0..1500 {
            let n = (next() % 400) as usize;
            let case = laid_out_send(&mut next, n, 30);
            let plain = plain_runs(&case);
            assert_eq!(grouped_runs(&case), plain, "round {round}: {case:?}");
            split += usize::from(plain.len() > 1);
            left += usize::from(plain.iter().map(Vec::len).sum::<usize>() < case.iter().filter(|c| c.2 != 0).count());
        }
        assert!(split > 1000 && left > 1000, "the sends held overlaps: {split} split, {left} with copies left out");
        let big = laid_out_send(&mut next, 70_000, 30);
        let plain = plain_runs(&big);
        assert!(plain.iter().flatten().any(|&i| i > 65_535), "copies past 65,535 kept");
        assert!(grouped_runs(&big) == plain, "the grouped runs of {} copies are the plain ones", big.len());
    }

    /// The grouped runs put no copy that overlaps nothing through a span map: of 1,000 copies apart and a pair that
    /// overlaps, only the pair goes there (its runs' pass, two ranges), where the plain runs add every copy twice.
    #[test]
    fn grouped_runs_put_no_copy_that_overlaps_nothing_through_a_span_map() {
        let case = apart_and_a_pair();
        let added = |f: fn(&[(usize, u64, u64)]) -> Vec<Vec<usize>>| {
            SPANS_ADDED.with(|n| n.set(0));
            let runs = f(&case);
            (runs, SPANS_ADDED.with(|n| n.get()))
        };
        let (grouped, grouped_added) = added(grouped_runs);
        let (plain, plain_added) = added(plain_runs);
        assert_eq!(grouped, vec![(0..=1000).collect::<Vec<usize>>(), vec![1001]]);
        assert_eq!(grouped, plain);
        assert!(plain_added >= 2000, "the plain runs add every copy twice: {plain_added}");
        assert!(grouped_added <= 4, "the grouped runs add the pair only: {grouped_added}");
    }

    /// The model's own cases for its grouping (its `copy_runs_tests`: `repeated_copy_spans_keep_the_last_input_index`
    /// and the fixed cases of `copy_runs_matches_reference_fuzz`), against our plain runs: a range repeated 32 times
    /// in a group keeps its last copy whatever order the unstable sort leaves, and a tail that breaks the group of one
    /// range is decided as the plain runs decide it.
    #[test]
    fn grouped_runs_of_the_models_own_cases_are_the_plain_runs() {
        let mut batch: Vec<(usize, u64, u64)> = Vec::new();
        for _ in 0..32 {
            batch.extend([(1, 12, 7), (2, 12, 7), (1, 19, 7)]);
        }
        assert_eq!(grouped_runs(&batch), vec![vec![93, 94, 95]]);
        assert_eq!(plain_runs(&batch), vec![vec![93, 94, 95]]);
        for tail in [(1, 12, 5), (1, 18, 3), (1, 19, 0)] {
            batch.push(tail);
            assert_eq!(grouped_runs(&batch), plain_runs(&batch), "with {tail:?} last");
            batch.pop();
        }
        let fixed: [&[(usize, u64, u64)]; 8] = [
            &[],
            &[(1, 0, 16)],
            &[(1, 0, 20), (1, 0, 10), (1, 10, 10)],
            &[(1, 5, 10), (1, 0, 10), (1, 10, 10)],
            &[(1, 0, 10), (1, 10, 10), (1, 5, 10)],
            &[(1, 5, 0), (1, 0, 5), (1, 5, 10)],
            &[(1, 0, 5), (1, 5, 0), (1, 5, 10)],
            &[(1, 0, 10), (2, 0, 10), (1, 0, 10), (3, 0, 10)],
        ];
        for case in fixed {
            assert_eq!(grouped_runs(case), plain_runs(case), "{case:?}");
        }
    }

    /// The runs by bytes, with no span map: a copy is left out when later copies write every byte of it, and a copy
    /// that writes a byte its run writes begins the next run. For small places only (a set of every byte written).
    fn runs_by_bytes(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
        use std::collections::HashSet;
        let mut later: HashSet<(usize, u64)> = HashSet::new();
        let mut kept = vec![false; copies.len()];
        for (i, &(to, at, len)) in copies.iter().enumerate().rev() {
            kept[i] = (at..at + len).any(|b| !later.contains(&(to, b)));
            later.extend((at..at + len).map(|b| (to, b)));
        }
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut run: HashSet<(usize, u64)> = HashSet::new();
        for (i, &(to, at, len)) in copies.iter().enumerate().filter(|&(i, _)| kept[i]) {
            if runs.is_empty() || (at..at + len).any(|b| run.contains(&(to, b))) {
                runs.push(Vec::new());
                run.clear();
            }
            run.extend((at..at + len).map(|b| (to, b)));
            if let Some(last) = runs.last_mut() {
                last.push(i);
            }
        }
        runs
    }

    /// A small send from `next` for [`runs_by_bytes`]: up to 23 copies on one to three destinations within 52 bytes,
    /// one in eight of no length, one in four taking an earlier copy's range (the same, its start with another length,
    /// right after it, or around it).
    fn small_send(next: &mut impl FnMut() -> u64) -> Vec<(usize, u64, u64)> {
        let n = (next() % 24) as usize;
        let destinations = 1 + next() % 3;
        let place = 4 + next() % 48;
        let mut send: Vec<(usize, u64, u64)> = Vec::with_capacity(n);
        for _ in 0..n {
            let copy = if !send.is_empty() && next().is_multiple_of(4) {
                let (to, at, len) = send[(next() % send.len() as u64) as usize];
                match next() % 4 {
                    0 => (to, at, len),
                    1 => (to, at, next() % 17),
                    2 => (to, at + len, 1 + next() % 8),
                    _ => (to, at.saturating_sub(1 + next() % 4), len + 1 + next() % 4),
                }
            } else {
                let len = if next().is_multiple_of(8) { 0 } else { 1 + next() % 16 };
                ((next() % destinations) as usize, next() % place, len)
            };
            send.push(copy);
        }
        send
    }

    /// Both paths give the runs worked out byte by byte, with no span map ([`runs_by_bytes`]): what the equality of the
    /// two paths cannot see, a fault of `Spans` they share.
    #[test]
    fn both_paths_give_the_runs_worked_out_byte_by_byte() {
        for seed in [1u64, 0xDEAD_BEEF, 0x1234_5678_9ABC_DEF0] {
            let mut state = seed;
            let mut next = move || -> u64 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for _ in 0..6000 {
                let case = small_send(&mut next);
                let want = runs_by_bytes(&case);
                assert_eq!(plain_runs(&case), want, "plain: {case:?}");
                assert_eq!(grouped_runs(&case), want, "grouped: {case:?}");
            }
        }
    }

    /// The same at the top of the address space: copies within 64 bytes of 2^64, ends at 2^64 - 1 included.
    #[test]
    fn both_paths_give_the_runs_worked_out_byte_by_byte_at_the_top_of_the_address_space() {
        const BASE: u64 = u64::MAX - 64;
        let mut state: u64 = 0xF00D;
        let mut next = move || -> u64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..6000 {
            let low: Vec<(usize, u64, u64)> = small_send(&mut next)
                .into_iter()
                .map(|(to, at, len)| (to, at.min(64), len.min(64 - at.min(64))))
                .collect();
            let high: Vec<(usize, u64, u64)> = low.iter().map(|&(to, at, len)| (to, BASE + at, len)).collect();
            let want = runs_by_bytes(&low);
            assert_eq!(plain_runs(&high), want, "plain: {high:?}");
            assert_eq!(grouped_runs(&high), want, "grouped: {high:?}");
        }
    }

    /// The runs' generation wraps (a `u32`, kept by the thread from send to send) without a stale span map being taken
    /// for the current run's: at the wrap the map is emptied, whether the wrap comes as the runs' pass begins or at a
    /// run it begins. A first send leaves destination 1's map at generation `g` holding `[5, 15)`; the counter is then
    /// set so that a second send reaches generation `g` again just after a wrap, when it meets destination 1 at
    /// `[8, 18)`, which a map kept from before the wrap would wrongly meet.
    #[test]
    fn the_runs_generation_wraps_without_a_stale_span_map_taken_for_the_runs() {
        let set_generation = |g: u32| COPY_RUNS_SCRATCH.with(|cell| cell.borrow_mut().5 = g);
        let first: &[(usize, u64, u64)] = &[(9, 100, 10), (1, 0, 10), (1, 5, 10)];
        let second: &[(usize, u64, u64)] = &[(2, 0, 10), (2, 5, 10), (1, 8, 10), (1, 12, 10)];
        let want = vec![vec![0], vec![1, 2], vec![3]];
        assert_eq!(plain_runs(second), want);
        // (generation before the first send, then before the second): the first send ends at generation +2; the
        // second's pass bumps once as it begins, then at each of its first two runs.
        for (before_first, before_second) in [(0, u32::MAX - 1), (1, u32::MAX)] {
            set_generation(before_first);
            assert_eq!(grouped_runs(first), vec![vec![0, 1], vec![2]]);
            set_generation(before_second);
            assert_eq!(grouped_runs(second), want, "generation {before_first} then {before_second}");
        }
    }

    /// A copy whose end `at + len` is past 2^64 is no copy a buffer can take: debug builds refuse it, whichever path the
    /// switch picks (the two answer differently there, if at all).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "a copy's end past 2^64")]
    fn runs_refuse_a_copy_whose_end_is_past_2_64_in_debug_builds() {
        runs(&[(1, u64::MAX - 5, 10), (1, 0, 10)]);
    }

    /// The grouped runs' second pass ends a copy where their grouping does: at 2^64 - 1 for one whose end is past it
    /// (outside what [`runs`] takes, see the test above), instead of overflowing.
    #[test]
    fn grouped_runs_end_a_copy_past_2_64_where_their_grouping_does() {
        assert_eq!(grouped_runs(&[(1, u64::MAX - 5, 10), (1, u64::MAX - 3, 2)]), vec![vec![0], vec![1]]);
    }

    /// 1,000 copies apart, then a pair that overlaps.
    fn apart_and_a_pair() -> Vec<(usize, u64, u64)> {
        let mut case: Vec<(usize, u64, u64)> = (0..1000).map(|i| (1, i * 32, 16)).collect();
        case.extend([(1, 40_000, 64), (1, 40_032, 64)]);
        case
    }

    /// Whether `LEONIDA_AB` names the switch: the switch then follows the A/B phase, never the variable (in a test
    /// binary no frame is presented, so the phase stays off), and a test that expects what the variable asks for
    /// cannot hold. An A/B session proves the wiring itself.
    fn ab_names_the_switch() -> bool {
        std::env::var("LEONIDA_AB")
            .is_ok_and(|v| v.split(',').skip(1).any(|s| s.trim() == "LEONIDA_COPY_RUNS_GROUPED"))
    }

    /// [`runs`] takes the grouped path where `LEONIDA_COPY_RUNS_GROUPED` is on, which it is unless it is `0`, and the
    /// plain one where it is `0`, told apart by the span maps' additions (the runs are the same).
    #[test]
    fn runs_take_the_grouped_path_where_the_switch_is_on() {
        if ab_names_the_switch() {
            return;
        }
        let on = std::env::var_os("LEONIDA_COPY_RUNS_GROUPED").is_none_or(|v| v != "0");
        SPANS_ADDED.with(|n| n.set(0));
        let runs = runs(&apart_and_a_pair());
        let added = SPANS_ADDED.with(|n| n.get());
        assert_eq!(runs, vec![(0..=1000).collect::<Vec<usize>>(), vec![1001]]);
        assert_eq!(added <= 4, on, "grouped asked: {on}; ranges added to span maps: {added}");
    }

    /// The switch's two sides, each in a child run (a process reads the variable once): the wiring test above passes
    /// with `LEONIDA_COPY_RUNS_GROUPED=1` and with `=0`, beside this run's own side.
    #[test]
    fn runs_take_the_path_the_switch_names_in_child_runs() {
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        for value in ["1", "0"] {
            passes_in_a_child(
                "copy_queue::tests::runs_take_the_grouped_path_where_the_switch_is_on",
                &[("LEONIDA_COPY_RUNS_GROUPED", value)],
            );
        }
    }

    /// A measurement, not a check: the plain and the grouped runs of sends of 10,000 copies laid out, `odd` in a
    /// hundred taking an earlier copy's bytes (see [`laid_out_send`]), microseconds a send. Timed plain, grouped,
    /// grouped, plain, so that neither always goes first.
    #[test]
    #[ignore = "microbenchmark: cargo test --release -p leonida-gpu --lib copy_runs_bench -- --ignored --nocapture"]
    fn copy_runs_bench() {
        const ROUNDS: usize = 200;
        let mut seed: u64 = 0x5EED_0FC0_B1E5;
        let mut next = move || -> u64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for odd in [0, 3, 10, 30] {
            let sends: Vec<Vec<(usize, u64, u64)>> = (0..8).map(|_| laid_out_send(&mut next, 10_000, odd)).collect();
            let mut each = [0f64; 2];
            let paths = [plain_runs as fn(&[(usize, u64, u64)]) -> Vec<Vec<usize>>, grouped_runs];
            for at in [0, 1, 1, 0] {
                let f = paths[at];
                let mut runs = 0;
                for send in &sends {
                    runs += f(send).len();
                }
                let began = Instant::now();
                for _ in 0..ROUNDS {
                    for send in &sends {
                        runs += std::hint::black_box(f(std::hint::black_box(send))).len();
                    }
                }
                each[at] += began.elapsed().as_secs_f64() * 1e6 / (2 * ROUNDS * sends.len()) as f64;
                assert!(runs > 0);
            }
            eprintln!(
                "runs of 10,000 copies, {odd} in 100 odd: plain {:.1} us, grouped {:.1} us a send ({:.2}x)",
                each[0],
                each[1],
                each[0] / each[1]
            );
        }
    }

    /// Set in the child run of a test, which does the work ([`in_a_child`]).
    const CHILD: &str = "LEONIDA_COPY_QUEUE_TEST_CHILD";

    /// Whether this is the child run of `test` (its name in the harness), which does the work. The parent runs the
    /// test in a test process of its own, where the copy queue is made by the test on the software adapter, and a
    /// host failure (which ends the process) fails the parent with the child's output instead of ending the run of
    /// every test. A child that passed has its error output shown by the parent (with `--nocapture`), so that a test
    /// that could not run here is seen to.
    fn in_a_child(test: &str) -> bool {
        if std::env::var_os(CHILD).is_some() {
            return true;
        }
        passes_in_a_child(test, &[]);
        false
    }

    /// Runs `test` alone in a child run of the test binary, with `vars` set there, and fails unless it passed; the
    /// child's error output is the parent's to show.
    fn passes_in_a_child(test: &str, vars: &[(&str, &str)]) {
        let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, "1")
            // Never in an A/B session, whatever the parent's: an empty `LEONIDA_AB` names nothing.
            .env("LEONIDA_AB", "")
            .envs(vars.iter().copied())
            .output()
            .expect("the child test run");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed"),
            "the child run of {test} failed ({}):\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        // What the child said on its way (a test that could not run says so) is the parent's to show.
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }

    /// A device on the card (the default adapter) that is not the software adapter's `warp`, or none: a host of
    /// another device than the copy queue's cannot be made here.
    fn other_device(warp: &ID3D12Device) -> Option<ID3D12Device> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.ok()?;
        let device = device?;
        let object = |d: &ID3D12Device| d.cast::<windows::core::IUnknown>().map(|u| u.as_raw());
        (object(&device).ok()? != object(warp).ok()?).then_some(device)
    }

    /// A direct queue on `device`, as a host's.
    fn direct_queue(device: &ID3D12Device) -> ID3D12CommandQueue {
        // SAFETY: plain creation.
        unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }) }
            .expect("a direct queue")
    }

    /// The copy queue made on the software adapter `device` and held back by a fence of the test's own (the gate)
    /// that nothing has signalled, then sent one copy and signalled. The value returned is one the copy queue's
    /// fence does not reach before the gate is opened (`Signal(1)` on it); the buffers live until the copy has run.
    fn held_back_copies(device: &ID3D12Device) -> (ID3D12Fence, u64, [ID3D12Resource; 2]) {
        held_back_on(device, Kind::Copy)
    }

    /// [`held_back_copies`] on the queue of `kind`: on the compute queue, one copy of the fed heap out of an arena (a
    /// row) into a buffer that takes unordered access.
    fn held_back_on(device: &ID3D12Device, kind: Kind) -> (ID3D12Fence, u64, [ID3D12Resource; 2]) {
        use crate::host::CopyClass;
        let Some(q) = queue(device) else { panic!("the copy queue was made") };
        let Some(target) = q.of(kind) else {
            panic!("the queue of {kind:?} was made")
        };
        // SAFETY: plain creation.
        let gate: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { target.Wait(&gate, 1) }.expect("the queue waits for the gate");
        let upload = warp_buffer(device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let rows = kind == Kind::Compute;
        let card = if rows {
            warp_uav_buffer(device, 256)
        } else {
            warp_buffer(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                256,
                D3D12_RESOURCE_STATE_COMMON,
            )
        };
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: rows,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send_on(device, u64::MAX, &[copy], kind));
        let value = signal(device);
        assert_ne!(value, 0);
        // SAFETY: a plain query.
        assert!(
            unsafe { q.fence.GetCompletedValue() } < value,
            "the queue is held back"
        );
        (gate, value, [upload, card])
    }

    /// A host of another device than the one the copy queue was made on (in the tests, the card's host beside the
    /// copy queue a test made on the software adapter) gets no value to wait for; the copies stay to be signalled
    /// for a host of the queue's own device.
    #[test]
    fn a_host_of_another_device_gets_no_value_to_wait_for() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::a_host_of_another_device_gets_no_value_to_wait_for") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let Some(card) = other_device(&warp) else {
            eprintln!("no device on a card beside the software adapter's: not tested");
            return;
        };
        let upload = warp_buffer(&warp, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let target = warp_buffer(&warp, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &target,
            from: &upload,
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send(&warp, u64::MAX, &[copy]));
        assert_eq!(signal(&card), 0, "a host of another device waits for nothing");
        assert_ne!(signal(&warp), 0, "the copies are signalled for a host of the queue's own device");
        run_all();
    }

    /// A queue of another device than the copy queue's is not put behind its copies, while the copy queue has not
    /// run them: a wait across two devices is refused (`E_INVALIDARG`), and the host failure that followed ended
    /// the process of every test (seen now and then in full runs of the crate's tests).
    #[test]
    fn a_queue_of_another_device_is_not_put_behind_the_copies() {
        if !in_a_child("copy_queue::tests::a_queue_of_another_device_is_not_put_behind_the_copies") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let Some(card) = other_device(&warp) else {
            eprintln!("no device on a card beside the software adapter's: not tested");
            return;
        };
        let (gate, value, _buffers) = held_back_copies(&warp);
        behind(&direct_queue(&card), value);
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        run_all();
    }

    /// A queue of the copy queue's own device is still put behind its copies: what is sent to it after does not
    /// run before the copy queue has run them.
    #[test]
    fn a_queue_of_the_copy_queues_device_waits_for_its_copies() {
        if !in_a_child("copy_queue::tests::a_queue_of_the_copy_queues_device_waits_for_its_copies") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let (gate, value, _buffers) = held_back_copies(&warp);
        let direct = direct_queue(&warp);
        behind(&direct, value);
        // SAFETY: plain creation.
        let probe: ID3D12Fence = unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { direct.Signal(&probe, 1) }.expect("signalled");
        std::thread::sleep(std::time::Duration::from_millis(200));
        // SAFETY: a plain query.
        assert_eq!(unsafe { probe.GetCompletedValue() }, 0, "the queue waits for the copies");
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { probe.GetCompletedValue() } < 1 {
            assert!(began.elapsed().as_secs() < 30, "the queue runs once the copies have");
            std::thread::yield_now();
        }
        run_all();
    }

    /// A host queue whose device cannot be asked (`GetDevice` failed or gave none) is still put behind the copies:
    /// only a queue known to be of another device is not.
    #[test]
    fn a_queue_whose_device_is_not_known_waits_for_the_copies() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let Some(q) = queue(&device) else { panic!("the copy queue was made") };
        assert!(q.waits_for(None), "a queue whose device is not known waits");
        assert!(q.waits_for(Some(&q.device)), "a queue of the copy queue's device waits");
        if let Some(card) = other_device(&q.device) {
            assert!(!q.waits_for(Some(&card)), "a queue of another device does not wait");
        }
    }

    /// Words of the warning written when a host of another device is turned away ([`turned_away`]).
    const TURNED_AWAY: &str = "another device than the copy queue's";

    /// What `work` writes to the log on this thread, warnings and above.
    fn logged(work: impl FnOnce()) -> String {
        let output = tempfile::NamedTempFile::new().expect("a log file");
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(output.reopen().expect("the log file opens again"))
            .finish();
        tracing::subscriber::with_default(subscriber, work);
        std::fs::read_to_string(output.path()).expect("the log reads")
    }

    /// The first host of another device turned away is written to the log as a warning, and only the first: the
    /// game has one device, and a second would see its lists no longer wait for the copies.
    #[test]
    fn turning_another_device_away_is_written_to_the_log_once() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::turning_another_device_away_is_written_to_the_log_once") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let Some(card) = other_device(&warp) else {
            eprintln!("no device on a card beside the software adapter's: not tested");
            return;
        };
        let upload = warp_buffer(&warp, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let target = warp_buffer(&warp, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &target,
            from: &upload,
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send(&warp, u64::MAX, &[copy]));
        let card_queue = direct_queue(&card);
        let first = logged(|| {
            assert_eq!(signal(&card), 0);
            assert_eq!(signal(&card), 0);
        });
        assert_eq!(first.lines().filter(|l| l.contains(TURNED_AWAY)).count(), 1, "one warning:\n{first}");
        assert!(first.lines().any(|l| l.contains(TURNED_AWAY) && l.contains("WARN")), "at the warning level:\n{first}");
        let later = logged(|| {
            let value = signal(&warp);
            assert_ne!(value, 0);
            behind(&card_queue, value);
        });
        assert!(!later.contains(TURNED_AWAY), "no second warning:\n{later}");
        run_all();
    }

    /// A queue of another device turned away by [`behind`] first is written to the log as well.
    #[test]
    fn a_queue_of_another_device_turned_away_is_written_to_the_log() {
        if !in_a_child("copy_queue::tests::a_queue_of_another_device_turned_away_is_written_to_the_log") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let Some(card) = other_device(&warp) else {
            eprintln!("no device on a card beside the software adapter's: not tested");
            return;
        };
        let (gate, value, _buffers) = held_back_copies(&warp);
        let card_queue = direct_queue(&card);
        let log = logged(|| behind(&card_queue, value));
        assert_eq!(log.lines().filter(|l| l.contains(TURNED_AWAY)).count(), 1, "one warning:\n{log}");
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        run_all();
    }

    /// A queue of another device stays turned away for a later value too: the device it was found of is kept with
    /// it, and a wait across two devices is refused.
    #[test]
    fn a_queue_of_another_device_is_not_put_behind_a_later_value_either() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::a_queue_of_another_device_is_not_put_behind_a_later_value_either") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else { return };
        let Some(card) = other_device(&warp) else {
            eprintln!("no device on a card beside the software adapter's: not tested");
            return;
        };
        let (gate, first, buffers) = held_back_copies(&warp);
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &buffers[1],
            from: &buffers[0],
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send(&warp, u64::MAX, &[copy]));
        let second = signal(&warp);
        assert!(second > first, "a later value: {first}, then {second}");
        let card_queue = direct_queue(&card);
        behind(&card_queue, first);
        behind(&card_queue, second);
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        run_all();
    }

    /// A buffer of `bytes` in the software adapter's memory that takes unordered access, in the common state, as the fed
    /// heap's card buffer (`crate::heapfeed`, `uav_buffer_in_heap`).
    pub(crate) fn warp_uav_buffer(device: &ID3D12Device, bytes: u64) -> ID3D12Resource {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain descriptions that outlive the call.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_DEFAULT,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: bytes,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut made,
                )
                .expect("a buffer on the software adapter");
        }
        made.expect("a buffer")
    }

    /// An upload buffer on the software adapter holding `bytes` (whose length is a multiple of 4, as an arena's).
    pub(crate) fn upload_of(device: &ID3D12Device, bytes: &[u8]) -> ID3D12Resource {
        assert!(bytes.len().is_multiple_of(4), "whole words, as an arena");
        let upload = warp_buffer(
            device,
            D3D12_HEAP_TYPE_UPLOAD,
            bytes.len() as u64,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        );
        let mut data = std::ptr::null_mut();
        // SAFETY: an upload buffer of `bytes.len()` bytes, mapped and written once.
        unsafe {
            upload
                .Map(0, None, Some(&mut data))
                .expect("an upload buffer maps");
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
        }
        upload
    }

    /// The scatter's counts ([`SCATTER`]) between two looks, named.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Scattered {
        pub(crate) sends: u64,
        pub(crate) kept_own: u64,
        pub(crate) kept_other: u64,
        pub(crate) kept_pass: u64,
        pub(crate) copies: u64,
        pub(crate) rows: u64,
        pub(crate) bytes: u64,
        pub(crate) dispatches: u64,
        pub(crate) barriers: u64,
        pub(crate) masked: u64,
        pub(crate) refused: u64,
        pub(crate) table: u64,
        pub(crate) changes: u64,
        pub(crate) checked: u64,
        pub(crate) differing: u64,
        pub(crate) beside: u64,
        pub(crate) staged_copies: u64,
        pub(crate) staged_bytes: u64,
        pub(crate) queue_copies: u64,
    }

    /// The scatter's counts as they are now ([`SCATTER`]), for [`scattered_since`].
    pub(crate) fn scattered() -> [u64; 19] {
        std::array::from_fn(|i| SCATTER[i].load(Ordering::Relaxed))
    }

    /// The scatter's counts since `before` ([`scattered`]).
    pub(crate) fn scattered_since(before: [u64; 19]) -> Scattered {
        let d: [u64; 19] = std::array::from_fn(|i| SCATTER[i].load(Ordering::Relaxed) - before[i]);
        Scattered {
            sends: d[S_SENDS],
            kept_own: d[S_KEPT_OWN],
            kept_other: d[S_KEPT_OTHER],
            kept_pass: d[S_KEPT_PASS],
            copies: d[S_COPIES],
            rows: d[S_ROWS],
            bytes: d[S_BYTES],
            dispatches: d[S_DISPATCHES],
            barriers: d[S_BARRIERS],
            masked: d[S_MASKED],
            refused: d[S_REFUSED],
            table: d[S_TABLE],
            changes: d[S_CHANGES],
            checked: d[S_CHECKED],
            differing: d[S_DIFFERING],
            beside: d[S_BESIDE],
            staged_copies: d[S_STAGE_COPIES],
            staged_bytes: d[S_STAGE_BYTES],
            queue_copies: d[S_QUEUE_COPIES],
        }
    }

    /// The fed heap's copies of one send that write the same bytes, as rows: a later copy's bytes win over an earlier
    /// one's (two runs, one barrier between), at places and lengths not on 4, and nothing else is written; no copy of
    /// the fed heap is recorded.
    #[test]
    fn a_later_row_wins_over_an_earlier_one_it_overlaps() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 256);
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        // The second meets the first and begins a run; the third meets the first only, and joins the second's run.
        let copies = [heap(0, 101, 30), heap(150, 110, 7), heap(201, 129, 11)];
        let (before, classes_before) = (scattered(), classes());
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!(
            (
                d.sends,
                d.copies,
                d.rows,
                d.bytes,
                d.dispatches,
                d.barriers,
                d.refused
            ),
            (1, 3, 3, 48, 2, 1, 0)
        );
        assert_eq!(d.table, 3 * 16, "16 bytes a row");
        assert_eq!(
            classes()[0] - classes_before[0],
            0,
            "no copy of the fed heap recorded"
        );
        run_all();
        let back = read_back(&device, &card, 256);
        let mut expected = vec![0u8; 256];
        for c in &copies {
            let (from, at, len) = (c.offset as usize, c.at as usize, c.len as usize);
            expected[at..at + len].copy_from_slice(&bytes[from..from + len]);
        }
        assert_eq!(back, expected);
    }

    /// Rows that share a word of the card but no byte all land, and the bytes of those words no row holds keep what the
    /// card held: four rows of a byte each in one word, rows that meet inside a word, a byte alone in its word, over a
    /// card filled first. One dispatch, no barrier, every row's edge words written in part.
    #[test]
    fn rows_that_share_a_word_all_land_and_its_other_bytes_stay() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..128).map(|i| (i + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let fill = upload_of(&device, &[0xEE; 64]);
        let card = warp_uav_buffer(&device, 64);
        let filled = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &fill,
            arena: false,
            offset: 0,
            at: 0,
            len: 64,
        };
        assert!(send_on(&device, u64::MAX, &[filled], Kind::Copy));
        run_all();
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        let copies = [
            heap(1, 9, 1),
            heap(2, 10, 1),
            heap(3, 11, 1),
            heap(4, 8, 1),
            heap(20, 13, 2),
            heap(41, 15, 3),
            heap(60, 21, 1),
        ];
        let before = scattered();
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.rows, d.dispatches, d.barriers, d.masked),
            (1, 7, 1, 0, 8)
        );
        run_all();
        let back = read_back(&device, &card, 64);
        let mut expected = vec![0xEEu8; 64];
        for c in &copies {
            let (from, at, len) = (c.offset as usize, c.at as usize, c.len as usize);
            expected[at..at + len].copy_from_slice(&bytes[from..from + len]);
        }
        assert_eq!(back, expected);
    }

    /// On the compute queue, a send with a copy of the fed heap out of an upload buffer of its own (the first fill, a
    /// piece over 4 MiB) goes whole as copies, counted as kept for that; so does one whose card buffer takes no
    /// unordered access, counted as kept for another reason. The card holds the copies' bytes either way.
    #[test]
    fn a_send_the_rows_cannot_take_goes_as_copies_counted_by_why() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let rows_card = warp_uav_buffer(&device, 256);
        let plain_card = warp_buffer(
            &device,
            D3D12_HEAP_TYPE_DEFAULT,
            256,
            D3D12_RESOURCE_STATE_COMMON,
        );
        for (card, arena_of_first, own, other) in
            [(&rows_card, false, 1, 0), (&plain_card, true, 0, 1)]
        {
            let heap = |arena, offset, at, len| CopyRef {
                class: CopyClass::Heap,
                to: card,
                from: &upload,
                arena,
                offset,
                at,
                len,
            };
            let copies = [heap(arena_of_first, 3, 5, 40), heap(true, 100, 61, 7)];
            let (before, classes_before) = (scattered(), classes());
            assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
            let d = scattered_since(before);
            assert_eq!(
                (d.kept_own, d.kept_other, d.sends, d.rows),
                (own, other, 0, 0),
                "kept as copies"
            );
            assert_eq!(
                classes()[0] - classes_before[0],
                2,
                "two copies of the fed heap recorded"
            );
            run_all();
            let back = read_back(&device, card, 256);
            let mut expected = vec![0u8; 256];
            for c in &copies {
                let (from, at, len) = (c.offset as usize, c.at as usize, c.len as usize);
                expected[at..at + len].copy_from_slice(&bytes[from..from + len]);
            }
            assert_eq!(back, expected);
        }
    }

    /// A queue of the copy queue's device put behind the compute queue's value waits for its rows: what is sent to it
    /// after does not run before the compute queue has run them (the fence is signalled on the queue the send went to).
    #[test]
    fn a_queue_put_behind_the_compute_queues_value_waits_for_its_rows() {
        if !in_a_child(
            "copy_queue::tests::a_queue_put_behind_the_compute_queues_value_waits_for_its_rows",
        ) {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        let (gate, value, _buffers) = held_back_on(&warp, Kind::Compute);
        assert_eq!(
            scattered_since([0; 19]).changes,
            0,
            "the first send is no change of queue: none went before it"
        );
        let direct = direct_queue(&warp);
        behind(&direct, value);
        // SAFETY: plain creation.
        let probe: ID3D12Fence =
            unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { direct.Signal(&probe, 1) }.expect("signalled");
        std::thread::sleep(std::time::Duration::from_millis(200));
        // SAFETY: a plain query.
        assert_eq!(
            unsafe { probe.GetCompletedValue() },
            0,
            "the queue waits for the rows"
        );
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { probe.GetCompletedValue() } < 1 {
            assert!(
                began.elapsed().as_secs() < 30,
                "the queue runs once the rows have"
            );
            std::thread::yield_now();
        }
        run_all();
    }

    /// Both queues have run what they were sent.
    fn idle(device: &ID3D12Device, q: &Queue) {
        for kind in [Kind::Copy, Kind::Compute] {
            let Some(queue) = q.of(kind) else { continue };
            // SAFETY: plain creation.
            let probe: ID3D12Fence =
                unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
            // SAFETY: the queue and a fence of the same device.
            unsafe { queue.Signal(&probe, 1) }.expect("signalled");
            let began = Instant::now();
            // SAFETY: a plain query.
            while unsafe { probe.GetCompletedValue() } < 1 {
                assert!(
                    began.elapsed().as_secs() < 30,
                    "the {kind:?} queue ran what it was sent"
                );
                std::thread::yield_now();
            }
        }
    }

    /// A send to the compute queue after one to the copy queue runs after it, and the other way round, whether the
    /// first was signalled yet or not: the later bytes win. Each first queue is held back by a gate until the later
    /// send has had time to run.
    #[test]
    fn a_send_to_the_other_queue_runs_after_the_sends_before_it() {
        use crate::host::CopyClass;
        if !in_a_child(
            "copy_queue::tests::a_send_to_the_other_queue_runs_after_the_sends_before_it",
        ) {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        let Some(q) = queue(&warp) else {
            panic!("the copy queue was made")
        };
        let card = warp_uav_buffer(&warp, 256);
        let (early, late) = (
            upload_of(&warp, &[0x11; 256]),
            upload_of(&warp, &[0x22; 256]),
        );
        let heap = |from, kind| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from,
            arena: kind == Kind::Compute,
            offset: 0,
            at: 0,
            len: 256,
        };
        for (first, then, signalled) in [
            (Kind::Copy, Kind::Compute, false),
            (Kind::Compute, Kind::Copy, true),
        ] {
            let Some(held) = q.of(first) else {
                panic!("the queue of {first:?} was made")
            };
            // SAFETY: plain creation.
            let gate: ID3D12Fence =
                unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
            // SAFETY: the queue and a fence of the same device.
            unsafe { held.Wait(&gate, 1) }.expect("the queue waits for the gate");
            assert!(send_on(&warp, u64::MAX, &[heap(&early, first)], first));
            if signalled {
                signal(&warp);
            }
            assert!(send_on(&warp, u64::MAX, &[heap(&late, then)], then));
            signal(&warp);
            std::thread::sleep(std::time::Duration::from_millis(200));
            // SAFETY: the test's own fence.
            unsafe { gate.Signal(1) }.expect("the gate opens");
            idle(&warp, q);
            let back = read_back(&warp, &card, 256);
            assert!(
                back.iter().all(|&b| b == 0x22),
                "{first:?} then {then:?}: the later bytes win"
            );
        }
        assert_eq!(
            scattered_since([0; 19]).changes,
            2,
            "copy then compute, compute then copy: one change each"
        );
    }

    /// A send to the compute queue waits for the tile mappings sent before it, as one to the copy queue does
    /// ([`behind_tiles`]): with the mappings' fence signalled on a host queue held back by a gate, the rows do not run
    /// before the gate opens.
    #[test]
    fn a_send_to_the_compute_queue_waits_for_the_tile_mappings() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::a_send_to_the_compute_queue_waits_for_the_tile_mappings")
        {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        let Some(q) = queue(&warp) else {
            panic!("the copy queue was made")
        };
        let host = direct_queue(&warp);
        // SAFETY: plain creation.
        let gate: ID3D12Fence =
            unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { host.Wait(&gate, 1) }.expect("the host queue waits for the gate");
        tiles_sent(&warp, &host);
        behind_tiles(&warp);
        let (upload, card) = (upload_of(&warp, &[7; 256]), warp_uav_buffer(&warp, 256));
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send_on(&warp, u64::MAX, &[copy], Kind::Compute));
        let value = signal(&warp);
        std::thread::sleep(std::time::Duration::from_millis(200));
        // SAFETY: a plain query.
        assert!(
            unsafe { q.fence.GetCompletedValue() } < value,
            "the rows wait for the mappings"
        );
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        run_all();
    }

    /// `LEONIDA_HEAP_SCATTER=check`: a send of rows reads back the card's words around its copies before the send and
    /// after it, and once the fence has passed the send, a signal compares them with the copies' bytes (a later copy's
    /// over an earlier one's): the 48 bytes of the words around the copies counted, none differing, none changed beside
    /// them.
    #[test]
    fn the_check_compares_the_rows_bytes_once_the_fence_has_passed() {
        use crate::host::CopyClass;
        const NAME: &str =
            "copy_queue::tests::the_check_compares_the_rows_bytes_once_the_fence_has_passed";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_HEAP_SCATTER", "check")]);
        }
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 256);
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        let copies = [heap(0, 101, 30), heap(150, 110, 7), heap(201, 129, 11)];
        let before = scattered();
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        run_all();
        signal(&device);
        let d = scattered_since(before);
        assert_eq!(
            (d.checked, d.differing, d.beside),
            (48, 0, 0),
            "96..144 compared, none differing or changed"
        );
    }

    /// The scatter's part of the frame line says, per frame, the sends of rows and those kept as copies by why, the
    /// copies, rows and megabytes, dispatches, barriers, words written in part and the table's kilobytes; then, since
    /// the last line, the rows refused, the changes of queue and the check's bytes. Nothing with the counts all 0.
    #[test]
    fn the_lines_scatter_part_says_the_rows_per_frame_then_what_must_stay_0() {
        let mut c = [0u64; 19];
        for (at, n) in [
            (S_SENDS, 4),
            (S_KEPT_OWN, 2),
            (S_COPIES, 30),
            (S_ROWS, 32),
            (S_BYTES, 2_000_000),
            (S_DISPATCHES, 6),
            (S_BARRIERS, 2),
            (S_MASKED, 10),
            (S_TABLE, 512),
            (S_CHANGES, 1),
            (S_CHECKED, 1000),
            (S_BESIDE, 3),
            (S_STAGE_COPIES, 8),
            (S_STAGE_BYTES, 3_000_000),
            (S_QUEUE_COPIES, 6),
        ] {
            c[at] = n;
        }
        assert_eq!(
            scatter_words(&c, 2.0),
            "; as rows (LEONIDA_HEAP_SCATTER), per frame: 2.0 sends of rows, 1.0 kept as copies (1.0 for an upload \
             buffer of its own, 0.0 for another reason, 0.0 with no pass), 3.0 sends of copies on the compute queue \
             (=queue), 15 copies as 16 rows (1.00 MB) in 3.0 dispatches, 1.0 barriers between runs, 5 words written in \
             part, 0.26 KB of rows, 4.0 copies of the rows' sources to the card's memory (1.50 MB); since the last line: 0 \
             sends with a copy past its card's or source's last word (as copies), 1 changes of queue, 1000 bytes checked, \
             0 of them differing, 3 beside the copies changed"
        );
        assert_eq!(scatter_words(&[0; 19], 2.0), "");
    }

    /// A send of the fed heap's copy as one row on the compute queue whose row is first changed by `wrong`, with the
    /// check on: the check's counts once the fence has passed it.
    fn check_of_a_wrong_row(wrong: impl FnOnce(&mut Row)) -> Scattered {
        use crate::host::CopyClass;
        let Some(device) = crate::inplace::tests::warp() else {
            panic!("the software adapter")
        };
        let Some(q) = queue(&device) else {
            panic!("the copy queue was made")
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 256);
        let copies = [CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: 0,
            at: 101,
            len: 30,
        }];
        let all = runs(&[(card.as_raw() as usize, 101, 30)]);
        let (kind, steps, scatter) = choose(q, &copies, all, Way::Rows);
        let Some(mut scatter) = scatter else {
            panic!("rows")
        };
        wrong(&mut scatter.rows[0]);
        let before = scattered();
        assert!(send_chosen(
            &device,
            q,
            u64::MAX,
            &copies,
            kind,
            steps,
            Some(&scatter)
        ));
        run_all();
        signal(&device);
        scattered_since(before)
    }

    /// `LEONIDA_HEAP_SCATTER=check` sees a row that reads the wrong bytes: a row cut one byte further in its source than
    /// its copy says writes 30 wrong bytes, and the check counts all 30 (it builds what the card must hold from the
    /// copies, not from the rows).
    #[test]
    fn the_check_counts_a_row_that_reads_the_wrong_bytes() {
        const NAME: &str = "copy_queue::tests::the_check_counts_a_row_that_reads_the_wrong_bytes";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_HEAP_SCATTER", "check")]);
        }
        let d = check_of_a_wrong_row(|row| row.src += 1);
        assert_eq!(
            (d.checked, d.differing, d.beside),
            (40, 30, 0),
            "96..136 read back"
        );
    }

    /// `LEONIDA_HEAP_SCATTER=check` sees a row that writes the wrong place: a row one byte before its copy's place writes
    /// a byte no copy writes (changed beside the copies) and leaves the copy's last byte as it was; the check reads the
    /// words around the copies before the send and after it.
    #[test]
    fn the_check_counts_a_row_that_writes_beside_its_copy() {
        const NAME: &str = "copy_queue::tests::the_check_counts_a_row_that_writes_beside_its_copy";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_HEAP_SCATTER", "check")]);
        }
        let d = check_of_a_wrong_row(|row| row.dst -= 1);
        assert_eq!(
            (d.checked, d.differing, d.beside),
            (40, 30, 1),
            "byte 100 changed beside, 101..131 wrong"
        );
    }

    /// As the base: the tile mappings a send asks for before the copy queue is made are not waited for by the send that
    /// makes it (no copy queue to tell yet). The switch off keeps the base's waits exactly; whether the base races
    /// there is a finding of its own (`scatter-impl.md`), not changed here.
    #[test]
    fn as_the_base_the_send_that_makes_the_copy_queue_waits_for_no_tile_mapping() {
        use crate::host::CopyClass;
        if !in_a_child(
            "copy_queue::tests::as_the_base_the_send_that_makes_the_copy_queue_waits_for_no_tile_mapping",
        ) {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        assert!(QUEUE.get().is_none(), "no copy queue in this process yet");
        let host = direct_queue(&warp);
        // SAFETY: plain creation.
        let gate: ID3D12Fence =
            unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { host.Wait(&gate, 1) }.expect("the host queue waits for the gate");
        tiles_sent(&warp, &host);
        behind_tiles(&warp);
        let upload = upload_of(&warp, &[7; 256]);
        let card = warp_buffer(
            &warp,
            D3D12_HEAP_TYPE_DEFAULT,
            256,
            D3D12_RESOURCE_STATE_COMMON,
        );
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send(&warp, u64::MAX, &[copy]));
        let value = signal(&warp);
        let Some(Some(q)) = QUEUE.get() else {
            panic!("the copy queue was made")
        };
        let began = Instant::now();
        // SAFETY: a plain query.
        while unsafe { q.fence.GetCompletedValue() } < value {
            assert!(
                began.elapsed().as_secs() < 10,
                "the send ran without waiting for the mappings, as the base's"
            );
            std::thread::yield_now();
        }
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
    }

    /// A send to the copy queue (the switch off) waits for the tile mappings sent before it once the copy queue is made
    /// ([`behind_tiles`], [`tiles_before`]): with the mappings' fence signalled on a host queue held back by a gate, the
    /// copies do not run before the gate opens.
    #[test]
    fn a_send_to_the_copy_queue_waits_for_the_tile_mappings() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::a_send_to_the_copy_queue_waits_for_the_tile_mappings") {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        let Some(q) = queue(&warp) else {
            panic!("the copy queue was made")
        };
        let host = direct_queue(&warp);
        // SAFETY: plain creation.
        let gate: ID3D12Fence =
            unsafe { warp.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the queue and a fence of the same device.
        unsafe { host.Wait(&gate, 1) }.expect("the host queue waits for the gate");
        tiles_sent(&warp, &host);
        behind_tiles(&warp);
        let upload = upload_of(&warp, &[7; 256]);
        let card = warp_buffer(
            &warp,
            D3D12_HEAP_TYPE_DEFAULT,
            256,
            D3D12_RESOURCE_STATE_COMMON,
        );
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: false,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send_on(&warp, u64::MAX, &[copy], Kind::Copy));
        let value = signal(&warp);
        std::thread::sleep(std::time::Duration::from_millis(200));
        // SAFETY: a plain query.
        assert!(
            unsafe { q.fence.GetCompletedValue() } < value,
            "the copies wait for the mappings"
        );
        // SAFETY: the test's own fence.
        unsafe { gate.Signal(1) }.expect("the gate opens");
        run_all();
    }

    /// Six arenas in one send: the rows of the first four sources are one dispatch, those of the last two another
    /// (whose two empty slots are bound to its first source, with no bytes), and each row reads its own arena: the card
    /// holds each copy's bytes and nothing else.
    #[test]
    fn rows_out_of_six_arenas_each_read_their_own() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let pattern =
            |k: usize| -> Vec<u8> { (0..256).map(|i| ((k * 41 + i) % 251 + 1) as u8).collect() };
        let uploads: Vec<ID3D12Resource> =
            (0..6).map(|k| upload_of(&device, &pattern(k))).collect();
        let card = warp_uav_buffer(&device, 512);
        let copies: Vec<CopyRef<'_>> = (0..6)
            .map(|k| CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &uploads[k],
                arena: true,
                offset: 3 + k as u64,
                at: 80 * k as u64 + 1,
                len: 61,
            })
            .collect();
        let before = scattered();
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.rows, d.dispatches, d.barriers),
            (1, 6, 2, 0),
            "two dispatches of one run"
        );
        run_all();
        let back = read_back(&device, &card, 512);
        let mut expected = vec![0u8; 512];
        for (k, c) in copies.iter().enumerate() {
            let (from, at, len) = (c.offset as usize, c.at as usize, c.len as usize);
            expected[at..at + len].copy_from_slice(&pattern(k)[from..from + len]);
        }
        assert_eq!(back, expected);
    }

    /// More rows than the table first made holds (64 KiB, 4,096 rows): 5,000 rows sent with the recorder of an earlier
    /// send used again, whose table is made larger; every row lands.
    #[test]
    fn a_recorders_table_grows_past_64_kib_and_every_row_lands() {
        use crate::host::CopyClass;
        if !in_a_child("copy_queue::tests::a_recorders_table_grows_past_64_kib_and_every_row_lands")
        {
            return;
        }
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..4096).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 5000 * 8);
        let heap = |i: u64| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: (i * 5) % 4000,
            at: i * 8 + 1,
            len: 3,
        };
        let compute_recorders = || {
            RECORDERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|r| r.kind == Kind::Compute)
                .count()
        };
        // Submission 0, which the host counts finished: its recorder is used again once the queue has run it.
        let first: Vec<CopyRef<'_>> = (0..10).map(heap).collect();
        assert!(send_on(&device, 0, &first, Kind::Compute));
        run_all();
        let made = compute_recorders();
        let copies: Vec<CopyRef<'_>> = (0..5000).map(heap).collect();
        let before = scattered();
        assert!(send_on(&device, 0, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!((d.rows, d.table), (5000, 5000 * 16));
        assert_eq!(
            compute_recorders(),
            made,
            "the first send's recorder, used again"
        );
        run_all();
        let back = read_back(&device, &card, 5000 * 8);
        let mut expected = vec![0u8; 5000 * 8];
        for c in &copies {
            let (from, at, len) = (c.offset as usize, c.at as usize, c.len as usize);
            expected[at..at + len].copy_from_slice(&bytes[from..from + len]);
        }
        assert_eq!(back, expected);
    }

    /// The tests' send to the copy queue, or as rows that are not staged ([`send_as`]).
    fn send_on(device: &ID3D12Device, number: u64, copies: &[CopyRef<'_>], asked: Kind) -> bool {
        send_as(
            device,
            number,
            copies,
            if asked == Kind::Copy {
                Way::Copies
            } else {
                Way::Rows
            },
        )
    }

    /// Copies of the fed heap out of six arenas, `len` bytes each at odd places, and the card's bytes once they have run.
    fn six_arenas(
        device: &ID3D12Device,
        len: u64,
    ) -> (Vec<ID3D12Resource>, Vec<(usize, u64, u64)>, Vec<u8>) {
        let pattern =
            |k: usize| -> Vec<u8> { (0..256).map(|i| ((k * 41 + i) % 251 + 1) as u8).collect() };
        let uploads: Vec<ID3D12Resource> = (0..6).map(|k| upload_of(device, &pattern(k))).collect();
        let places: Vec<(usize, u64, u64)> = (0..6)
            .map(|k| (k, 3 + k as u64, 80 * k as u64 + 1))
            .collect();
        let mut expected = vec![0u8; 512];
        for &(k, from, at) in &places {
            expected[at as usize..(at + len) as usize]
                .copy_from_slice(&pattern(k)[from as usize..(from + len) as usize]);
        }
        (uploads, places, expected)
    }

    /// Staged, the rows of six arenas read the staging buffer in the card's memory: six staging copies (one an arena),
    /// one dispatch (one source), and the card holds each copy's bytes and nothing else.
    #[test]
    fn staged_rows_of_six_arenas_read_their_bytes_from_the_cards_copy() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let (uploads, places, expected) = six_arenas(&device, 61);
        let card = warp_uav_buffer(&device, 512);
        let copies: Vec<CopyRef<'_>> = places
            .iter()
            .map(|&(k, from, at)| CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &uploads[k],
                arena: true,
                offset: from,
                at,
                len: 61,
            })
            .collect();
        let before = scattered();
        assert!(send_as(&device, u64::MAX, &copies, Way::Staged));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.rows, d.dispatches, d.staged_copies),
            (1, 6, 1, 6),
            "one dispatch of one source"
        );
        run_all();
        assert_eq!(read_back(&device, &card, 512), expected);
    }

    /// Staged, a copy of the fed heap out of an upload buffer of its own goes as rows too (staged like an arena), and the
    /// send is not kept as copies: the card holds the copies' bytes.
    #[test]
    fn staged_a_heap_copy_of_its_own_upload_buffer_goes_as_rows_too() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let (arena, own) = (
            upload_of(&device, &bytes),
            upload_of(&device, &bytes.iter().rev().copied().collect::<Vec<u8>>()),
        );
        let card = warp_uav_buffer(&device, 512);
        let copies = [
            CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &arena,
                arena: true,
                offset: 5,
                at: 7,
                len: 90,
            },
            CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &own,
                arena: false,
                offset: 0,
                at: 200,
                len: 256,
            },
        ];
        let before = scattered();
        assert!(send_as(&device, u64::MAX, &copies, Way::Staged));
        let d = scattered_since(before);
        assert_eq!(
            (d.kept_own, d.sends, d.copies, d.staged_copies),
            (0, 1, 2, 2),
            "rows, not copies"
        );
        run_all();
        let back = read_back(&device, &card, 512);
        assert_eq!(&back[7..97], &bytes[5..95]);
        assert_eq!(
            back[200..456].iter().rev().copied().collect::<Vec<u8>>(),
            bytes
        );
    }

    /// Rows whose source and card agree on 16 (16-byte blocks for their bodies), of many lengths, beside rows that do
    /// not, land every byte and nothing else, staged and not.
    #[test]
    fn rows_that_agree_on_16_land_every_byte_staged_and_not() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..4096).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        for staged in [false, true] {
            let card = warp_uav_buffer(&device, 8192);
            // (source, card, length): agreeing on 16 from 16, 3, 15; and two that do not.
            let places = [
                (32, 64, 300),
                (3 + 160, 3 + 400, 290),
                (15 + 960, 15 + 800, 33),
                (17 + 1600, 1200, 200),
                (2048, 1500, 1),
            ];
            let copies: Vec<CopyRef<'_>> = places
                .iter()
                .map(|&(from, at, len)| CopyRef {
                    class: CopyClass::Heap,
                    to: &card,
                    from: &upload,
                    arena: true,
                    offset: from,
                    at,
                    len,
                })
                .collect();
            assert!(send_as(
                &device,
                u64::MAX,
                &copies,
                if staged { Way::Staged } else { Way::Rows }
            ));
            run_all();
            let back = read_back(&device, &card, 8192);
            let mut expected = vec![0u8; 8192];
            for &(from, at, len) in &places {
                expected[at as usize..(at + len) as usize]
                    .copy_from_slice(&bytes[from as usize..(from + len) as usize]);
            }
            assert_eq!(back, expected, "staged {staged}");
        }
    }

    /// `LEONIDA_HEAP_SCATTER=staged-check` stages the rows and checks them: a send through the switch, the staging
    /// counted, the check's words compared, none differing or changed beside.
    #[test]
    fn staged_check_stages_and_checks() {
        use crate::host::CopyClass;
        const NAME: &str = "copy_queue::tests::staged_check_stages_and_checks";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_HEAP_SCATTER", "staged-check")]);
        }
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 256);
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        let copies = [heap(0, 101, 30), heap(150, 110, 7), heap(201, 129, 11)];
        let before = scattered();
        assert!(send(&device, u64::MAX, &copies));
        run_all();
        signal(&device);
        let d = scattered_since(before);
        assert_eq!(
            (d.staged_copies, d.checked, d.differing, d.beside),
            (1, 48, 0, 0)
        );
    }

    /// The line's throttle: a line at the first call, none for a call within a second of it (its frames held), the
    /// next a second on with the frames of both calls.
    #[test]
    fn the_lines_throttle_holds_the_frames_of_the_calls_it_skips() {
        let t = Throttle::new();
        assert_eq!(t.due(1, 1.0), Some(1.0));
        assert_eq!(t.due(600, 2.0), None, "within a second");
        assert_eq!(t.due(900, 0.5), None);
        assert_eq!(
            t.due(1001, 3.0),
            Some(5.5),
            "the frames of the three calls since the line"
        );
        assert_eq!(t.due(2002, 1.0), Some(1.0));
    }

    /// As [`in_a_child`], with the variables `unset` taken out of the child's environment.
    fn in_a_child_without(test: &str, unset: &[&str]) -> bool {
        if std::env::var_os(CHILD).is_some() {
            return true;
        }
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("the test binary"));
        command
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, "1");
        for name in unset {
            command.env_remove(name);
        }
        let output = command.output().expect("the child test run");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed"),
            "the child run of {test} failed ({}):\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        false
    }

    /// With `LEONIDA_HEAP_SCATTER` and `LEONIDA_HEAP_SCATTER_STAGED` unset, the fed heap's copies go to the copy queue as
    /// copies: no rows, and no compute queue made.
    #[test]
    fn the_rows_are_off_by_default() {
        use crate::host::CopyClass;
        let vars = [
            "LEONIDA_HEAP_SCATTER",
            "LEONIDA_HEAP_SCATTER_STAGED",
            "LEONIDA_AB",
        ];
        if !in_a_child_without("copy_queue::tests::the_rows_are_off_by_default", &vars) {
            return;
        }
        let Some(warp) = crate::inplace::tests::warp() else {
            return;
        };
        assert!(!scatter_asked() && !staged(), "off by default");
        let (upload, card) = (upload_of(&warp, &[7; 256]), warp_uav_buffer(&warp, 256));
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: 0,
            at: 0,
            len: 256,
        };
        let (before, classes_before) = (scattered(), classes());
        assert!(send(&warp, u64::MAX, &[copy]));
        let d = scattered_since(before);
        assert_eq!((d.sends, d.rows), (0, 0), "no rows");
        assert_eq!(
            classes()[0] - classes_before[0],
            1,
            "one copy of the fed heap"
        );
        let Some(Some(q)) = QUEUE.get() else {
            panic!("the copy queue was made")
        };
        assert!(q.compute.get().is_none(), "no compute queue");
        run_all();
    }

    /// Five thousand rows of one to four bytes (the table larger than 64 KiB) out of six arenas (two dispatches, slots 1
    /// to 3 bound) and one copy of 10,000 bytes from an odd source place to an odd card place (rows of a whole chunk,
    /// the shader's loop past a row's first 256 bytes), over a card filled first: every byte lands, staged and not
    /// (judge j2's test).
    #[test]
    fn many_rows_long_rows_and_six_sources_land_staged_and_not() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        const SRC: usize = 16384;
        let patterns: Vec<Vec<u8>> = (0..6)
            .map(|s| {
                (0..SRC)
                    .map(|j| ((j * 7 + s * 31) % 251 + 1) as u8)
                    .collect()
            })
            .collect();
        let sources: Vec<ID3D12Resource> = patterns.iter().map(|p| upload_of(&device, p)).collect();
        let fill = upload_of(&device, &vec![0xEE; 65536]);
        let mut places: Vec<(usize, u64, u64, u64)> = (0..5000usize)
            .map(|i| {
                (
                    i % 6,
                    ((i * 13) % (SRC - 8)) as u64,
                    (i * 8 + i % 3) as u64,
                    1 + (i % 4) as u64,
                )
            })
            .collect();
        places.push((5, 3, 50_001, 10_000));
        for (way, dispatches, staged_copies) in [(Way::Rows, 2, 0), (Way::Staged, 1, 6)] {
            let card = warp_uav_buffer(&device, 65536);
            let filled = CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &fill,
                arena: false,
                offset: 0,
                at: 0,
                len: 65536,
            };
            assert!(send_on(&device, u64::MAX, &[filled], Kind::Copy));
            run_all();
            let copies: Vec<CopyRef<'_>> = places
                .iter()
                .map(|&(s, offset, at, len)| CopyRef {
                    class: CopyClass::Heap,
                    to: &card,
                    from: &sources[s],
                    arena: true,
                    offset,
                    at,
                    len,
                })
                .collect();
            let before = scattered();
            assert!(send_as(&device, u64::MAX, &copies, way));
            let d = scattered_since(before);
            assert_eq!(
                (d.sends, d.rows, d.dispatches, d.barriers, d.staged_copies),
                (1, 5003, dispatches, 0, staged_copies),
                "{way:?}"
            );
            run_all();
            let back = read_back(&device, &card, 65536);
            let mut expected = vec![0xEEu8; 65536];
            for &(s, offset, at, len) in &places {
                let (o, a, l) = (offset as usize, at as usize, len as usize);
                expected[a..a + l].copy_from_slice(&patterns[s][o..o + l]);
            }
            let first = back.iter().zip(&expected).position(|(a, b)| a != b);
            assert!(
                first.is_none(),
                "{way:?}: the card differs first at {first:?}"
            );
        }
    }

    /// Four thousand rows of one byte each, the four bytes of each of a thousand words in four rows next to one another
    /// in the table (groups that run at once on the same word): every byte lands (the edge words' AND and OR are
    /// atomic), and every row is a word written in part. The game's rows are all whole words so far, so this path is
    /// tested here only.
    #[test]
    fn rows_of_one_byte_sharing_words_all_land() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..4096).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 4096);
        let places: Vec<(u64, u64)> = (0..1000u64)
            .flat_map(|w| (0..4u64).map(move |b| ((w * 7 + b * 1001) % 4000, 4 * w + b)))
            .collect();
        let copies: Vec<CopyRef<'_>> = places
            .iter()
            .map(|&(from, at)| CopyRef {
                class: CopyClass::Heap,
                to: &card,
                from: &upload,
                arena: true,
                offset: from,
                at,
                len: 1,
            })
            .collect();
        let before = scattered();
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!((d.rows, d.masked, d.barriers), (4000, 4000, 0));
        run_all();
        let back = read_back(&device, &card, 4096);
        let mut expected = vec![0u8; 4096];
        for &(from, at) in &places {
            expected[at as usize] = bytes[from as usize];
        }
        let wrong = back.iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(wrong, 0, "bytes lost where rows share a word");
    }

    /// A send with a copy of the fed heap that ends in its card's last, partial word (a card of 66 bytes) goes as
    /// copies, counted, and no copy is dropped: the card holds both copies' bytes.
    #[test]
    fn a_send_with_a_copy_past_its_cards_last_word_goes_as_copies() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 66);
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        let copies = [heap(3, 0, 10), heap(40, 60, 5)];
        let (before, classes_before) = (scattered(), classes());
        assert!(send_on(&device, u64::MAX, &copies, Kind::Compute));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.kept_other, d.refused),
            (0, 1, 1),
            "kept as copies, counted"
        );
        assert_eq!(classes()[0] - classes_before[0], 2, "both copied");
        run_all();
        let back = read_back(&device, &card, 66);
        assert_eq!(
            (&back[0..10], &back[60..65]),
            (&bytes[3..13], &bytes[40..45])
        );
    }

    /// A recorder whose submission the host has not counted finished is not used again, even when the queue has run
    /// it: two sends of submission 5 (the host counts none finished here) take two recorders, so that the rows' table
    /// of the first is not written while its list may still be read.
    #[test]
    fn a_recorder_of_a_submission_not_finished_is_not_used_again() {
        use crate::host::CopyClass;
        if !in_a_child(
            "copy_queue::tests::a_recorder_of_a_submission_not_finished_is_not_used_again",
        ) {
            return;
        }
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        assert_eq!(
            crate::host::finished_submission(),
            0,
            "none counted finished"
        );
        let (upload, card) = (upload_of(&device, &[7; 256]), warp_uav_buffer(&device, 256));
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: 0,
            at: 0,
            len: 256,
        };
        let compute_recorders = || {
            RECORDERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|r| r.kind == Kind::Compute)
                .count()
        };
        let made = compute_recorders();
        assert!(send_on(&device, 5, &[copy], Kind::Compute));
        run_all();
        let copy = CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset: 0,
            at: 0,
            len: 256,
        };
        assert!(send_on(&device, 5, &[copy], Kind::Compute));
        assert_eq!(compute_recorders(), made + 2, "a recorder each");
        run_all();
    }

    /// `LEONIDA_HEAP_SCATTER=queue`: the send goes to the compute queue as copies, no rows (counted apart), and the card
    /// holds the bytes.
    #[test]
    fn queue_copies_go_to_the_compute_queue_as_copies() {
        use crate::host::CopyClass;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        let bytes: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let upload = upload_of(&device, &bytes);
        let card = warp_uav_buffer(&device, 256);
        let heap = |offset, at, len| CopyRef {
            class: CopyClass::Heap,
            to: &card,
            from: &upload,
            arena: true,
            offset,
            at,
            len,
        };
        let copies = [heap(0, 10, 20), heap(100, 50, 30)];
        let (before, classes_before) = (scattered(), classes());
        assert!(send_as(&device, u64::MAX, &copies, Way::QueueCopies));
        let d = scattered_since(before);
        assert_eq!(
            (d.sends, d.rows, d.queue_copies),
            (0, 0, 1),
            "copies on the compute queue"
        );
        assert_eq!(
            classes()[0] - classes_before[0],
            2,
            "two copies of the fed heap"
        );
        let Some(q) = queue(&device) else {
            panic!("the copy queue was made")
        };
        assert_eq!(
            q.last.load(Ordering::Acquire),
            Kind::Compute as u8,
            "on the compute queue"
        );
        run_all();
        let back = read_back(&device, &card, 256);
        assert_eq!(
            (&back[10..30], &back[50..80]),
            (&bytes[0..20], &bytes[100..130])
        );
    }
}
