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

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::host::{COPY_CLASSES, CopyRef};

/// The queue, its fence and what was said to it.
struct Queue {
    /// The device the queue was made on. A host of another device gets no value to wait for ([`signal`]) and its
    /// queue is not put behind the copies ([`behind`]): a wait across two devices is refused. The game has one
    /// device; the tests have the card's host beside a copy queue a test made on the software adapter.
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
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

/// A list that records copies, and the submission that last carried it.
struct Recorder {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent_in: u64,
}

// SAFETY: D3D12 objects are free-threaded; the recorders are used under their lock only.
unsafe impl Send for Recorder {}

static RECORDERS: Mutex<Vec<Recorder>> = Mutex::new(Vec::new());

/// Since the last line: copies queued by the callers, copies and bytes sent (after the ones covered are left out
/// and neighbours are joined), lists, `ExecuteCommandLists` calls (sends), fence signals; then submissions put
/// behind the copies, and of them those the copy queue had not reached; then values seen reached, the
/// microseconds from their signal to being seen so, and the longest.
static COUNTS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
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

fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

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

/// The list to record the copies in: a recorder whose submission has finished, or a new one.
fn recorder(device: &ID3D12Device, recorders: &mut Vec<Recorder>, finished: u64) -> windows::core::Result<usize> {
    if let Some(at) = recorders.iter().position(|r| r.sent_in <= finished) {
        let r = &recorders[at];
        // SAFETY: the card is done with what the allocator held (the submission behind the copies has finished).
        unsafe {
            r.allocator.Reset()?;
            r.list.Reset(&r.allocator, None)?;
        }
        return Ok(at);
    }
    // SAFETY: plain creation; the list is open.
    let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)? };
    // SAFETY: as above.
    let list: ID3D12GraphicsCommandList = unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)? };
    crate::host::name(&list, || "the fed graphics heap's copies (copy queue)".to_string());
    recorders.push(Recorder { allocator, list, sent_in: 0 });
    Ok(recorders.len() - 1)
}

/// Ahead of host submission `number`'s lists, under the submission lock: `copies`, on the copy queue,
/// in the order given (the model's `copy_send_refs`: one call a submission, `Host::small_and_heap_send`, for the
/// copies of every class). Not signalled: the fence is signalled behind everything sent since its last signal where
/// the submission's lists are prepared ([`signal`]). The upload buffers and the destinations are the caller's to keep until
/// `number` has finished (its queue goes behind the copies). False if nothing went to the queue.
pub(crate) fn send(device: &ID3D12Device, number: u64, copies: &[CopyRef<'_>]) -> bool {
    let Some(q) = queue(device) else { return false };
    count(QUEUED, copies.len() as u64);
    let mut all = runs(&copies.iter().map(|c| (c.to.as_raw() as usize, c.at, c.len)).collect::<Vec<_>>());
    count(LEFT_OUT, (copies.len() - all.iter().map(Vec::len).sum::<usize>()) as u64);
    if all.is_empty() {
        return false;
    }
    let finished = crate::host::finished_submission();
    let mut recorders = RECORDERS.lock().unwrap_or_else(|e| e.into_inner());
    let sent = (|| -> windows::core::Result<()> {
        // One list when the list takes a barrier between runs (a group barrier of the copies' own sync and
        // access), else one list for each run.
        let mut at = recorder(device, &mut recorders, finished)?;
        let mut barrier = recorders[at].list.cast::<ID3D12GraphicsCommandList7>().ok();
        let (mut lists, mut sends, mut bytes, mut copied) = (0u64, 0u64, 0u64, 0u64);
        let mut local = [0u64; 2 * COPY_CLASSES];
        let group = D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_COPY,
            SyncAfter: D3D12_BARRIER_SYNC_COPY,
            AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
            AccessAfter: D3D12_BARRIER_ACCESS_COPY_DEST,
        };
        let groups = [D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &group },
        }];
        let runs_n = all.len();
        let mut open = true;
        for (r, run) in all.iter_mut().enumerate() {
            if !open {
                at = recorder(device, &mut recorders, finished)?;
                barrier = recorders[at].list.cast::<ID3D12GraphicsCommandList7>().ok();
                open = true;
            }
            let list = recorders[at].list.clone();
            if r > 0
                && let Some(b) = &barrier
            {
                // SAFETY: a global barrier on the open list, which the group borrows only for the call.
                unsafe { b.Barrier(&groups) };
            }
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
            // The list goes where the next run cannot follow in it (no barrier on this list), or at the end.
            if r + 1 == runs_n || barrier.is_none() {
                // SAFETY: the list is open and recorded.
                unsafe { list.Close()? };
                recorders[at].sent_in = number;
                // SAFETY: a closed list of copies, on a queue of their type.
                unsafe { q.queue.ExecuteCommandLists(&[Some(list.cast()?)]) };
                lists += 1;
                sends += 1;
                open = false;
            }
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
        Ok(())
    })();
    drop(recorders);
    match sent {
        Ok(()) => {
            q.unsignalled.store(true, Ordering::Release);
            true
        }
        Err(e) => crate::host::fail(format_args!("copies could not be sent on the copy queue ({e})")),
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
        let value = q.sent.load(Ordering::Acquire) + 1;
        // SAFETY: our queue and its fence.
        match unsafe { q.queue.Signal(&q.fence, value) } {
            Ok(()) => {
                q.sent.store(value, Ordering::Release);
                q.pending.lock().unwrap_or_else(|e| e.into_inner()).push_back((value, Instant::now()));
                count(SIGNALS, 1);
            }
            Err(e) => crate::host::fail(format_args!("the copy queue's fence could not be signalled ({e})")),
        }
    }
    observe(q);
    q.sent.load(Ordering::Acquire)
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
/// `ExecuteCommandLists` calls, the fence signals; the submissions put behind the copies and of them those it had not
/// reached when the wait was put (the lists' queue then waits on the card); and how long the fence took, from its
/// signal to being seen reached at the next submission, on average and the longest. (The render's wait itself is not
/// told apart on the PC: the time from the signal is what the copy queue took to run what it was sent.)
pub(crate) fn line(frames: f64) {
    let c: [u64; 12] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    let k: [u64; 2 * COPY_CLASSES] = std::array::from_fn(|i| CLASS_COUNTS[i].swap(0, Ordering::Relaxed));
    #[cfg(feature = "diagnostics")]
    let taken = crate::heapfeed::taken_since();
    if c.iter().all(|&v| v == 0) || !crate::event_memory::on() {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    static START: OnceLock<Instant> = OnceLock::new();
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    let before = LAST.load(Ordering::Relaxed);
    if before != 0 && now.saturating_sub(before) < 1000 {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    let n = |v: u64| v as f64 / frames;
    let seen = c[SEEN].max(1) as f64;
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let class = |at: usize| (n(k[2 * at]), mb(k[2 * at + 1]));
    let [h, o, t, w] = [0, 1, 2, 3].map(class);
    #[cfg(feature = "diagnostics")]
    let heap = heap_words(taken, h.0, frames);
    #[cfg(not(feature = "diagnostics"))]
    let heap = "";
    tracing::info!(
        "the fed graphics heap's copy queue per frame: copies queued {:.0}{heap}, sent {:.0} ({:.2} MB; {:.0} covered by later \
         copies left out; sent (MB) of the fed graphics heap {:.1} ({:.2}), of buffer objects {:.1} ({:.2}), of taken \
         buffers {:.1} ({:.2}), of pieces {:.1} ({:.2})), {:.1} lists, {:.1} sends, {:.1} fence signals; submissions put \
         behind it {:.1}, of them {:.1} with the copies not run yet; fence signal to seen done {:.2} ms on average, \
         {:.2} ms longest ({} seen)",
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
    /// The last value signalled and the last the copy queue was told to wait for (under the submission lock).
    sent: AtomicU64,
    waited: AtomicU64,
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
            Some(Tiles { fence, sent: AtomicU64::new(0), waited: AtomicU64::new(0) })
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

/// The copy queue runs nothing sent to it from here on before the host's queue has mapped every chunk of the pieces'
/// buffers whose mapping was sent so far: a wait on the copy queue for the mappings' fence, unless it waits for that
/// much already or the fence has reached it. Under the submission lock, as the sends are.
pub(crate) fn behind_tiles(device: &ID3D12Device) {
    let (Some(t), Some(Some(q))) = (tiles(device), QUEUE.get()) else { return };
    let value = t.sent.load(Ordering::Relaxed);
    if value <= t.waited.load(Ordering::Relaxed) {
        return;
    }
    t.waited.store(value, Ordering::Relaxed);
    // SAFETY: a plain query.
    if unsafe { t.fence.GetCompletedValue() } >= value {
        return;
    }
    // SAFETY: the copy queue and a fence of ours, at a value whose signal is on the host's queue.
    if let Err(e) = unsafe { q.queue.Wait(&t.fence, value) } {
        crate::host::fail(format_args!("the copy queue could not be told to wait for the tile mappings ({e})"));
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
        let copy = |class, to: usize, offset, at, len| CopyRef { class, to: &cards[to], from: &upload, offset, at, len };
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
            CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 0, at: 0, len: 64 },
            CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 128, at: 32, len: 64 },
        ];
        assert_eq!(runs(&copies.iter().map(|c| (c.to.as_raw() as usize, c.at, c.len)).collect::<Vec<_>>()).len(), 2);
        // Whether a list of the copy queue's type takes a global barrier here.
        // SAFETY: plain creation.
        let probe: ID3D12GraphicsCommandList = unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).expect("an allocator");
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).expect("a list")
        };
        let barrier = probe.cast::<ID3D12GraphicsCommandList7>().is_ok();
        let (sends, lists) = sends_and_lists();
        assert!(send(&device, u64::MAX, &copies));
        let (sends_now, lists_now) = sends_and_lists();
        let one = if barrier { 1 } else { 2 };
        assert_eq!((sends_now - sends, lists_now - lists), (one, one), "barrier between runs: {barrier}");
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
            CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 0, at: 0, len: 64 },
            CopyRef { class: CopyClass::Taken, to: &card, from: &upload, offset: 64, at: 64, len: 64 },
            CopyRef { class: CopyClass::Taken, to: &card, from: &upload, offset: 128, at: 128, len: 64 },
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
                CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 0, at: 100, len: 20 },
                CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset, at, len: 12 },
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
        let copy = CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 0, at: 0, len: 256 };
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
        use crate::host::CopyClass;
        let Some(q) = queue(device) else { panic!("the copy queue was made") };
        // SAFETY: plain creation.
        let gate: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: the copy queue and a fence of the same device.
        unsafe { q.queue.Wait(&gate, 1) }.expect("the copy queue waits for the gate");
        let upload = warp_buffer(device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ);
        let card = warp_buffer(device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
        let copy = CopyRef { class: CopyClass::Heap, to: &card, from: &upload, offset: 0, at: 0, len: 256 };
        assert!(send(device, u64::MAX, &[copy]));
        let value = signal(device);
        assert_ne!(value, 0);
        // SAFETY: a plain query.
        assert!(unsafe { q.fence.GetCompletedValue() } < value, "the copy queue is held back");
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
        let copy = CopyRef { class: CopyClass::Heap, to: &target, from: &upload, offset: 0, at: 0, len: 256 };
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
        let copy = CopyRef { class: CopyClass::Heap, to: &target, from: &upload, offset: 0, at: 0, len: 256 };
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
        let copy = CopyRef { class: CopyClass::Heap, to: &buffers[1], from: &buffers[0], offset: 0, at: 0, len: 256 };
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
}
