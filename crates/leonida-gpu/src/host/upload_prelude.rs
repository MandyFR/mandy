//! Uploads ahead of a submission's lists in its own `ExecuteCommandLists` call, on the graphics queue, in place of lists on
//! the copy queue (`LEONIDA_PRELUDE_UPLOADS`; off unless asked for).
//!
//! On NVIDIA the copy queue and the graphics queue share one hardware queue. A copy list then runs behind the graphics work
//! already queued, not beside it, and the submission behind the copies stands at its wait for them: 0.25 ms after the list
//! ahead of it had ended against 0.09 ms with no wait, eight or nine times a frame in the city (measured by the port this
//! comes from, on an RTX 4080 SUPER). Recorded here, the same copies run first in the call the submission makes anyway, and
//! nothing waits.
//!
//! Why it is off: where the card limits the frame rate, the copies take its time on the graphics queue. On an RTX 5070 Ti
//! whose memory is not written in place a frame took 1.24 ms longer (22.30 against 21.06, give or take 0.13, over a drive at
//! 220 km/h in 4K), on an RTX 5090 that waited for the processor nothing changed, and with memory written in place no card
//! gained anything.
//!
//! What holds as on the copy queue:
//! - The copies are the runs of [`copy_runs`], in their order: no copy of a run writes a byte another one of it writes, and a
//!   later run begins only once the one before is over.
//! - The list goes ahead of every list of the submission, among the texture uploads held for the same call ([`Ahead`]), which
//!   read and write none of these buffers.
//! - What the layer sends to the graphics queue between the recording and the call must not read them: tile mappings, sends
//!   of copies in the card's own memory and the relay's fetch do not; copies between host copies may, so the uploads go to the
//!   queue ahead of those ([`Host::flush_uploads`]).
//! - The buffers are kept until the submission has finished, as for the copy queue. A piece's chunk may be unmapped between
//!   the recording and the call where the piece was let go since: the copy is dropped then, as it may be on the copy queue
//!   (`crate::sparse`), and the chunk's memory goes to nobody else before this submission has finished.
//!
//! What is new: in one call a buffer stays as its first use promoted it, and no call's end lies between the copies and what
//! reads them. So each run ends by moving its destinations from the copy state back to the common one, and the lists behind
//! promote them again for what they read. A copy of memory the GPU owns has no such state (`Host::owned_title_buffer`): the
//! layer's wait behind a copy is recorded for those. The sources are upload memory, which has one state for good, and never a
//! destination.
//!
//! And a buffer written here may be written next by the copy queue (a send too large for this, a submission to the compute
//! queue). The copy queue goes behind what was sent here first ([`UploadMark`]). The other way nothing is needed: every
//! graphics call goes behind the copy queue's work ([`Host::behind_copies`]). The compute queue goes behind the signal after
//! the call, as behind every other send of the layer's (`Host::sends_at`).
//!
//! Adapted from a GPL-3.0-or-later port.

use super::*;
use crate::turns::{Said, Switch};
use std::sync::atomic::AtomicU64;

/// A send of this much or more keeps the copy queue: a loading screen's or a teleport's, not a frame of play's, and too long
/// a stretch of copies for the front of a submission's own call.
const BULK_BYTES: u64 = 32 << 20;

/// Whether they lead: only when asked for (see above).
static LEAD: Switch = Switch::off_by_default("LEONIDA_PRELUDE_UPLOADS");

/// Whether the uploads of the submission that begins go ahead of its lists. Asked once per submission, so that
/// `LEONIDA_TURNS` can turn it between two.
fn asked() -> bool {
    static KNOWN: std::sync::Once = std::sync::Once::new();
    KNOWN.call_once(|| {
        let how = match LEAD.said() {
            Said::ByTurns => "on and off by turns",
            Said::Asked(true) => "on, as asked",
            Said::Asked(false) => "off, as asked",
            Said::Usual(_) => "off, as it is unless asked for",
        };
        tracing::info!("host: uploads ahead of the lists in the submissions' own calls: {how} (LEONIDA_PRELUDE_UPLOADS)");
    });
    LEAD.on()
}

/// Whether a send of `bytes` goes ahead of the lists. A bulk one keeps the copy queue, but not once uploads that have not been
/// sent are recorded (`holds`): it may write bytes one of them wrote, and the copy queue would run it first.
fn leads(holds: bool, bytes: u64) -> bool {
    holds || bytes < BULK_BYTES
}

/// Whether a graphics list can write a buffer in a heap of type `heap` (`None`: a reserved buffer) and hand it on in the
/// common state. Upload and readback memory keep one state for good. A reserved buffer's mappings go to the graphics queue
/// when they are made and the list runs there later, so the queue itself orders the two; not where the mappings have to
/// follow the copies ([`tiles_after_copies`]).
fn takes(heap: Option<D3D12_HEAP_TYPE>, tiles_after_copies: bool) -> bool {
    match heap {
        Some(D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_READBACK) => false,
        Some(_) => true,
        None => !tiles_after_copies,
    }
}

/// The type of the heap `buffer` lies in; `None` for a reserved buffer, for which the query fails.
fn heap_type(buffer: &ID3D12Resource) -> Option<D3D12_HEAP_TYPE> {
    let mut heap = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: a plain query of a live resource.
    unsafe { buffer.GetHeapProperties(Some(&mut heap), None) }.ok().map(|()| heap.Type)
}

/// `copies` cut in those a list ahead of the lists can make and the others, each in its order. `takes` is asked of a
/// destination, whose answer is the same for good: so its uploads keep their order whichever way the others go.
pub(super) fn cut<'a>(
    copies: Vec<CopyRef<'a>>,
    takes: impl Fn(&ID3D12Resource) -> bool,
) -> (Vec<CopyRef<'a>>, Vec<CopyRef<'a>>) {
    // (The copies come in runs of one destination: the fed heap's all have the same.)
    let mut last: Option<(usize, bool)> = None;
    copies.into_iter().partition(|copy| {
        let to = copy.to.as_raw() as usize;
        match last {
            Some((at, taken)) if at == to => taken,
            _ => last.insert((to, takes(copy.to))).1,
        }
    })
}

/// Records `runs`: `copy` makes a copy (its place, its bytes); `over` ends a run and gets one copy per destination the run
/// wrote. Per [`CopyClass`]: the copies made, their bytes.
fn record(
    runs: &mut copy_stream::Runs,
    info: impl Fn(usize) -> copy_stream::Info,
    batch: bool,
    mut copy: impl FnMut(usize, u64),
    mut over: impl FnMut(&[usize]),
) -> [u64; 2 * COPY_CLASSES] {
    let mut counts = [0; 2 * COPY_CLASSES];
    // (destination, copy): a run names few destinations, one behind the other.
    let mut written: Vec<(usize, usize)> = Vec::new();
    for k in 0..runs.len() {
        written.clear();
        runs.emit(k, &info, batch, |i, len| {
            copy(i, len);
            let (to, _, _, _, _, class) = info(i);
            counts[2 * class] += 1;
            counts[2 * class + 1] += len;
            if written.last().is_none_or(|&(last, _)| last != to) {
                written.push((to, i));
            }
        });
        written.sort_unstable();
        written.dedup_by_key(|w| w.0);
        over(&written.iter().map(|w| w.1).collect::<Vec<_>>());
    }
    counts
}

/// Later lists of the call may read the fed heap through a buffer placed over it on another element grid
/// (`crate::shadow::Shadow::on_element`).
fn grids_barrier(heap: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it.
                pResourceBefore: unsafe { std::mem::transmute_copy(heap) },
                pResourceAfter: std::mem::ManuallyDrop::new(None),
            }),
        },
    }
}

/// Ends a run's writes on `list`, `written` one copy per destination: what the lists behind read is there, and each buffer in
/// the state it had ahead of the copies (module comment).
fn written_over(list: &ID3D12GraphicsCommandList, copies: &[CopyRef<'_>], written: &[usize]) -> windows::core::Result<()> {
    let mut barriers: Vec<D3D12_RESOURCE_BARRIER> = Vec::with_capacity(written.len() + 1);
    let mut owned = false;
    for copy in written.iter().map(|&i| &copies[i]) {
        if matches!(copy.class, CopyClass::Taken) {
            owned = true;
            continue;
        }
        barriers.push(transition(copy.to, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON));
        if matches!(copy.class, CopyClass::Heap) {
            barriers.push(grids_barrier(copy.to));
        }
    }
    if !barriers.is_empty() {
        // SAFETY: an open list; live buffers, each promoted to the copy state by the copies above and no further.
        unsafe { list.ResourceBarrier(&barriers) };
    }
    if owned { crate::barriers::copy_after_on(list) } else { Ok(()) }
}

/// The graphics fence value behind the uploads sent last, and the value the copy queue was told to wait for (module comment).
struct UploadMark {
    sent: AtomicU64,
    waited: AtomicU64,
}

impl UploadMark {
    const fn new() -> Self {
        Self { sent: AtomicU64::new(0), waited: AtomicU64::new(0) }
    }

    fn sent(&self, graphics_mark: u64) {
        self.sent.fetch_max(graphics_mark, Ordering::Release);
    }

    /// Under the submission lock: `wait` for the mark sent last, unless the copy queue waits for it already or `completed` has
    /// reached it.
    fn wait(&self, completed: impl FnOnce() -> u64, wait: impl FnOnce(u64)) {
        let value = self.sent.load(Ordering::Acquire);
        if value > self.waited.load(Ordering::Relaxed) {
            if completed() < value {
                wait(value);
            }
            self.waited.store(value, Ordering::Relaxed);
        }
    }
}

static MARK: UploadMark = UploadMark::new();

/// A call holding uploads went to the graphics queue, `graphics_mark` signalled behind it.
pub(super) fn sent(graphics_mark: u64) {
    MARK.sent(graphics_mark);
}

/// Since the last report: per [`CopyClass`], the copies recorded and their bytes; then the lists that held them, and the times
/// the copy queue had to wait for one.
static COUNTS: [AtomicU64; 2 * COPY_CLASSES + 2] = [const { AtomicU64::new(0) }; 2 * COPY_CLASSES + 2];
const LISTS: usize = 2 * COPY_CLASSES;
const COPY_QUEUE_WAITS: usize = LISTS + 1;

/// The uploads sent this way a frame, with the logged report. Nothing where there were none.
pub(super) fn line(frames: f64) {
    if frames <= 0.0 {
        return;
    }
    if let Some(line) = said(COUNTS.each_ref().map(|c| c.swap(0, Ordering::Relaxed)), frames) {
        tracing::info!("{line}");
    }
}

fn said(c: [u64; 2 * COPY_CLASSES + 2], frames: f64) -> Option<String> {
    if c.iter().all(|&v| v == 0) {
        return None;
    }
    let n = |v: u64| v as f64 / frames;
    let class = |k: CopyClass| format!("{:.1} ({:.2})", n(c[2 * k as usize]), n(c[2 * k as usize + 1]) / 1e6);
    Some(format!(
        "uploads in the submissions' own calls (LEONIDA_PRELUDE_UPLOADS), per frame over {frames:.0} frames: copies (MB) of the \
         fed graphics heap {}, of buffer objects {}, of taken buffers {}, of pieces {}; {:.1} lists; the copy queue waited for \
         one {:.1} times",
        class(CopyClass::Heap),
        class(CopyClass::Object),
        class(CopyClass::Taken),
        class(CopyClass::Pieces),
        n(c[LISTS]),
        n(c[COPY_QUEUE_WAITS]),
    ))
}

impl Host {
    /// Whether the uploads of a submission sent ahead to the graphics queue go ahead of its lists. `held`: the layer's own
    /// lists wait for its call ([`Ahead::held`]), which these go in; they are gathered by the copies' batching. The read-back
    /// of `LEONIDA_FED_SAME`, a diagnostic, is on the copy queue ahead of the copies it compares with, so they stay there too.
    pub(super) fn uploads_lead(&self, held: bool) -> bool {
        held && crate::perf_flags::opt_copy_batch() && !crate::fedsame::on() && asked()
    }

    /// Whether a list ahead of the lists can write `buffer` ([`takes`]).
    pub(super) fn upload_list_takes(&self, buffer: &ID3D12Resource) -> bool {
        takes(heap_type(buffer), tiles_after_copies())
    }

    /// Records `copies`, to buffers [`Host::upload_list_takes`], for the front of submission `number`'s own call. False, and
    /// nothing recorded, where they keep the copy queue. The caller keeps the buffers until the submission has finished, as
    /// for the copy queue.
    pub(super) fn uploads_ahead(&self, number: u64, copies: &[CopyRef<'_>], ahead: &mut Ahead) -> bool {
        if !ahead.leads || !leads(ahead.uploads, copies.iter().map(|copy| copy.len).sum()) {
            return false;
        }
        let _zone = leonida_tracy::zone!("uploads ahead of the lists");
        let info = |i: usize| {
            let c = &copies[i];
            (c.to.as_raw() as usize, c.from.as_raw() as usize, c.at, c.offset, c.len, c.class as usize)
        };
        let mut runs = copy_stream::prepare(copies.len(), info, || copy_runs(copies));
        if runs.len() == 0 {
            return true;
        }
        let Some((lease, list)) = self.small_list() else {
            fail(format_args!("no host list for the uploads ahead of a submission's lists"));
        };
        crate::cardzones::layer(&list, true, "layer: uploads ahead of the lists");
        let mut ended = Ok(());
        let counts = crate::submitzones::host(|| {
            record(
                &mut runs,
                info,
                true,
                |i, len| {
                    let c = &copies[i];
                    // SAFETY: an open list; the caller keeps both buffers until this submission has finished.
                    unsafe { list.CopyBufferRegion(c.to, c.at, c.from, c.offset, len) };
                },
                |written| {
                    if ended.is_ok() {
                        ended = written_over(&list, copies, written);
                    }
                },
            )
        });
        crate::cardzones::layer_close(&list);
        if let Err(e) = ended.and_then(|()| self.send_ahead(&list, ahead)) {
            fail(format_args!("the uploads ahead of a submission's lists could not be recorded ({e})"));
        }
        ahead.uploads = true;
        keep_small(number, (lease, list), Vec::new());
        for (sum, count) in COUNTS.iter().zip(counts) {
            if count != 0 {
                sum.fetch_add(count, Ordering::Relaxed);
            }
        }
        COUNTS[LISTS].fetch_add(1, Ordering::Relaxed);
        true
    }

    /// The uploads recorded for the submission's own call go to the graphics queue now, with the lists held beside them: other
    /// work of the layer's that may read them goes there ahead of that call. Behind the copy queue's older writes of the same
    /// buffers, with a signal of their own for the copy queue's next ones; marked as a send, for the compute queue.
    pub(super) fn flush_uploads(&self, submitted: &mut [u64; 2], ahead: &mut Ahead) {
        if !ahead.uploads {
            return;
        }
        self.behind_copies(crate::queues::GRAPHICS);
        self.sends_made.store(true, Ordering::Relaxed);
        self.flush_ahead(ahead);
        match self.signal(submitted, crate::queues::GRAPHICS) {
            Ok(mark) => sent(mark),
            Err(e) => fail(format_args!("the uploads ahead of a submission's lists could not be followed by a signal ({e})")),
        }
    }

    /// The copy queue runs nothing sent to it from here on before the graphics queue has run the uploads sent so far
    /// ([`UploadMark`]). Under the submission lock.
    pub(super) fn copies_behind_uploads(&self) {
        let fence = &self.fences[crate::queues::GRAPHICS];
        MARK.wait(
            // SAFETY: a plain query of a live fence of ours.
            || unsafe { fence.GetCompletedValue() },
            |value| {
                COUNTS[COPY_QUEUE_WAITS].fetch_add(1, Ordering::Relaxed);
                // SAFETY: our queue and fence; the mark's signal is on the graphics queue already.
                if let Err(e) = unsafe { self.copy_queue.Wait(fence, value) } {
                    fail(format_args!("the copy queue could not be told to wait for a submission's uploads ({e})"));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A recorded list: a copy is (destination, copy, offset, length), the end of a run's writes to a destination
    /// (destination, `DONE`, 0, 0).
    type List = Vec<(usize, usize, u64, u64)>;
    const DONE: usize = usize::MAX;

    /// The copies `(destination, offset, length)`, of the buffer objects, recorded.
    fn recorded(copies: &[(usize, u64, u64)]) -> (List, [u64; 2 * COPY_CLASSES]) {
        let info = |i: usize| (copies[i].0, 100 + i, copies[i].1, 0, copies[i].2, CopyClass::Object as usize);
        let mut runs = copy_stream::prepare(copies.len(), info, || copy_runs_core(copies.len(), |i| copies[i]));
        let list = RefCell::new(List::new());
        let counts = record(
            &mut runs,
            info,
            true,
            |i, len| list.borrow_mut().push((copies[i].0, i, copies[i].1, len)),
            |written| list.borrow_mut().extend(written.iter().map(|&i| (copies[i].0, DONE, 0, 0))),
        );
        (list.into_inner(), counts)
    }

    #[test]
    fn a_bulk_send_keeps_the_copy_queue_unless_older_uploads_are_unsent() {
        for bytes in [0, 1, 4096, BULK_BYTES - 1] {
            assert!(leads(false, bytes) && leads(true, bytes), "{bytes}");
        }
        for bytes in [BULK_BYTES, u64::MAX] {
            assert!(!leads(false, bytes), "{bytes}");
            // The copy queue would run it ahead of older bytes it may write.
            assert!(leads(true, bytes), "{bytes}");
        }
    }

    #[test]
    fn memory_of_one_state_and_tiles_mapped_after_copies_are_not_taken() {
        for after in [false, true] {
            for heap in [D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_HEAP_TYPE_CUSTOM] {
                assert!(takes(Some(heap), after), "{heap:?}");
            }
            for heap in [D3D12_HEAP_TYPE_UPLOAD, D3D12_HEAP_TYPE_READBACK] {
                assert!(!takes(Some(heap), after), "{heap:?}");
            }
            assert_eq!(takes(None, after), !after);
        }
    }

    #[test]
    fn a_run_ends_once_for_each_destination_behind_its_copies() {
        // Out of order, one destination twice over the same bytes (the last copy wins).
        let (list, counts) = recorded(&[(5, 0, 4), (6, 0, 4), (5, 8, 4), (5, 0, 4)]);
        let (mut copies, ends): (List, List) = list.iter().partition(|entry| entry.1 != DONE);
        copies.sort_unstable();
        assert_eq!(copies, [(5, 2, 8, 4), (5, 3, 0, 4), (6, 1, 0, 4)]);
        assert_eq!(ends, [(5, DONE, 0, 0), (6, DONE, 0, 0)]);
        assert!(list[..3].iter().all(|entry| entry.1 != DONE));
        assert_eq!(counts, [0, 0, 3, 12, 0, 0, 0, 0]);
        assert_eq!(recorded(&[]), (Vec::new(), [0; 2 * COPY_CLASSES]));
    }

    #[test]
    fn a_copy_over_bytes_written_begins_once_those_writes_are_over() {
        // The third writes a part of what the first wrote, which has to stay for the rest of it.
        let (list, counts) = recorded(&[(1, 0, 16), (2, 0, 8), (1, 8, 4)]);
        let at = |copy: usize| list.iter().position(|e| e.1 == copy).expect("made");
        let over = list.iter().position(|e| (e.0, e.1) == (1, DONE)).expect("the first run's end");
        assert!(at(0) < over && over < at(2), "{list:?}");
        assert_eq!(list.last(), Some(&(1, DONE, 0, 0)));
        assert_eq!(counts, [0, 0, 3, 28, 0, 0, 0, 0]);
    }

    #[test]
    fn the_copy_queue_waits_once_for_an_unfinished_upload_mark() {
        let mark = UploadMark::new();
        let mut waits = Vec::new();
        mark.wait(|| panic!("no uploads were sent"), |v| waits.push(v));
        mark.sent(7);
        mark.wait(|| 6, |v| waits.push(v));
        mark.wait(|| panic!("already behind it"), |v| waits.push(v));
        // An older mark does not move it back.
        mark.sent(5);
        mark.wait(|| panic!("already behind it"), |v| waits.push(v));
        // One the graphics queue has reached needs no wait.
        mark.sent(9);
        mark.wait(|| 9, |v| waits.push(v));
        mark.wait(|| panic!("already behind it"), |v| waits.push(v));
        assert_eq!(waits, [7]);
    }

    #[test]
    fn the_report_says_each_class_and_nothing_for_nothing() {
        assert_eq!(said([0; 2 * COPY_CLASSES + 2], 10.0), None);
        let line = said([20, 5_000_000, 10, 1_000_000, 0, 0, 40, 30_000_000, 60, 5], 10.0).unwrap();
        assert!(
            line.ends_with(
                "over 10 frames: copies (MB) of the fed graphics heap 2.0 (0.50), of buffer objects 1.0 (0.10), of taken \
                 buffers 0.0 (0.00), of pieces 4.0 (3.00); 6.0 lists; the copy queue waited for one 0.5 times"
            ),
            "{line}"
        );
    }

    /// The text of `fn name` of host.rs, up to the function's end.
    fn body(name: &str) -> String {
        let host = include_str!("../host.rs").replace("\r\n", "\n");
        let from = host.find(&format!("\n    {name}")).unwrap_or_else(|| panic!("{name}"));
        host[from..from + host[from..].find("\n    }\n").expect("its end")].to_string()
    }

    fn once(body: &str, what: &str) -> usize {
        assert_eq!(body.matches(what).count(), 1, "`{what}` once");
        body.find(what).unwrap()
    }

    /// The order the uploads rest on, where a submission is made: they are recorded with the late sends; they go to the queue
    /// ahead of copies between host copies; else with the lists, behind the copy queue's work, and the copy queue's mark is the
    /// first signal behind them.
    #[test]
    fn the_uploads_are_ahead_of_all_that_may_read_them_and_behind_the_copy_queue() {
        let submit = body("fn submit<'a>(");
        let lead = once(&submit, "ahead.leads = late && queue == crate::queues::GRAPHICS && self.uploads_lead(ahead.held);");
        let recorded = once(&submit, "self.small_and_heap_send(this_submission, &mut ahead);");
        let between = once(&submit, "if CARD_COPIES.with(|c| !c.borrow().is_empty()) {\n            self.flush_uploads(&mut submitted, &mut ahead);");
        let card = once(&submit, "let card = self.card_before(runs, &back, flown, writer);");
        let signal = once(&submit, "self.sends_signal(&mut submitted, late);");
        let taken = once(&submit, "let held = ahead.take_into(&mut lists, &mut ends);");
        let copies = once(&submit, "\n                self.behind_copies(queue);\n");
        let sent = once(&submit, "let sent = self.send_groups(&mut submitted, queue, &lists, &ends);");
        let marked = once(&submit, "upload_prelude::sent(*marks.first().unwrap_or(last));");
        let told = once(&submit, "ahead.on_the_queue(held as u64);");
        assert!(lead < recorded && recorded < between && between < card && card < signal && signal < taken);
        assert!(taken < copies && copies < sent && sent < marked && marked < told);
    }

    /// Every copy the copy queue is sent goes behind the uploads sent on the graphics queue.
    #[test]
    fn the_copy_queue_goes_behind_the_uploads_before_its_copies() {
        let send = body("pub(crate) fn copy_send_refs(");
        let behind = once(&send, "self.copies_behind_uploads();");
        assert!(behind < send.find("self.copy_queue.").expect("a send"));
    }

    /// On the card, for each memory an upload may go to: an upload ahead of the lists, one over some of its bytes, and bytes
    /// the CPU writes in place beside them are read by the next list of the same call, the fed heap's through a buffer placed
    /// over it too, and by the copy queue's next copy behind them; with nothing said by the debug layer, where the PC has it.
    #[test]
    #[ignore = "run alone on a hardware adapter, with LEONIDA_D3D12_DEBUG=1 where the PC has the debug layer"]
    fn uploads_reach_the_next_list_of_the_same_call() {
        const LINE: u64 = 1 << 16;
        const LEN: u64 = 4096;
        let host = host().expect("a D3D12 device");
        let messages = host.messages.as_ref();
        println!("the debug layer listens: {}", messages.is_some());
        let mut submitted = host.submitted.lock().unwrap();
        assert_eq!(started(), finished(), "run this test alone");
        if let Some(messages) = messages {
            // SAFETY: the queue lives as long as the host.
            unsafe { messages.ClearStoredMessages() };
        }
        let (default, heap) = host.uav_buffer_in_heap(Pool::FedHeap, 3 * LINE, 0).unwrap();
        assert_eq!(heap_type(&default), Some(D3D12_HEAP_TYPE_DEFAULT));
        let owned = host.owned_title_buffer(3 * LINE, None).unwrap();
        let mut memories =
            vec![(CopyClass::Heap, default, Some(heap), None), (CopyClass::Taken, owned, None, None)];
        let tally = crate::cardwrite::Tally::new();
        if let Some((mapped, heap, card)) = host.uav_buffer_in_mapped_heap(Pool::FedHeap, 3 * LINE, 0, u64::MAX, &tally) {
            assert_eq!(heap_type(&mapped), Some(D3D12_HEAP_TYPE_GPU_UPLOAD));
            memories.push((CopyClass::Heap, mapped, Some(heap), Some(card)));
        }
        println!("memories tested: {}", memories.len());
        let (src, data) = host.upload_buffer(Pool::Upload, LINE).unwrap();
        let readback = host.read_back_buffer(Pool::ReadBack, 4 * LEN).unwrap();
        for round in 0..3 * memories.len() {
            let (class, dst, heap, mapped) = &memories[round % memories.len()];
            assert!(host.upload_list_takes(dst));
            let grid = heap.as_ref().map(|heap| host.uav_buffer_from(heap, LINE, 2 * LINE).unwrap());
            let number = STARTED.fetch_add(1, Ordering::AcqRel) + 1;
            let bytes = |salt: usize| (0..LEN as usize).map(|i| (i * 7 + salt + round * 31) as u8).collect::<Vec<u8>>();
            let (first, second, third, in_place) = (bytes(1), bytes(50), bytes(77), bytes(100));
            for (i, from) in [&first, &second, &third].into_iter().enumerate() {
                // SAFETY: the mapping holds the ranges, and nothing is on the card.
                unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), data.add(i * LEN as usize), from.len()) };
            }
            if let Some(card) = mapped {
                assert!(card.write(2 * LINE as usize, &in_place));
                crate::cardwrite::fence();
            }
            let copy = |offset, len| CopyRef { class: *class, to: dst, from: &src, at: LINE, offset, len };
            let mut ahead = Ahead { held: true, leads: true, ..Ahead::default() };
            assert!(host.uploads_ahead(number, &[copy(0, LEN), copy(LEN, LEN / 2)], &mut ahead));
            assert_eq!((ahead.lists.len(), ahead.uploads), (1, true));
            let expected = [&second[..LEN as usize / 2], &first[LEN as usize / 2..]].concat();
            let (lease, list) = host.small_list().unwrap();
            // SAFETY: an open list of ours; live buffers that hold the ranges, waited for below.
            unsafe {
                if let Some(grid) = &grid {
                    list.CopyBufferRegion(&readback, 0, grid, 0, LEN);
                    list.ResourceBarrier(&[grids_barrier(grid)]);
                }
                list.CopyBufferRegion(&readback, LEN, dst, LINE, LEN);
                list.CopyBufferRegion(&readback, 2 * LEN, dst, 2 * LINE, LEN);
            }
            host.send_ahead(&list, &mut ahead).unwrap();
            keep_small(number, (lease, list), Vec::new());
            host.flush_uploads(&mut submitted, &mut ahead);
            assert!(ahead.lists.is_empty() && !ahead.uploads);
            // The copy queue's newer bytes over the same place, behind the call above, and read by the next graphics call.
            host.copy_send_refs(number, &[copy(2 * LEN, LEN)]);
            host.behind_copies(crate::queues::GRAPHICS);
            let (lease, list) = host.small_list().unwrap();
            // SAFETY: as above.
            unsafe { list.CopyBufferRegion(&readback, 3 * LEN, dst, LINE, LEN) };
            host.send_ahead(&list, &mut Ahead::default()).unwrap();
            keep_small(number, (lease, list), Vec::new());
            let mark = host.signal(&mut submitted, crate::queues::GRAPHICS).unwrap();
            // SAFETY: our fence, with no event the call returns once it is reached; the readback buffer holds the ranges.
            let read = unsafe {
                host.fences[crate::queues::GRAPHICS].SetEventOnCompletion(mark, HANDLE::default()).unwrap();
                host.device.GetDeviceRemovedReason().unwrap();
                let mut at = std::ptr::null_mut();
                readback.Map(0, None, Some(&mut at)).unwrap();
                let read = std::slice::from_raw_parts(at.cast::<u8>(), 4 * LEN as usize).to_vec();
                readback.Unmap(0, Some(&D3D12_RANGE::default()));
                read
            };
            let [by_grid, by_buffer, beside, by_copy_queue] =
                std::array::from_fn(|i| &read[i * LEN as usize..][..LEN as usize]);
            assert!(by_buffer == expected, "round {round}: the uploads");
            assert!(grid.is_none() || by_grid == expected, "round {round}: the uploads, by the other buffer");
            assert!(mapped.is_none() || beside == in_place, "round {round}: the write in place");
            assert!(by_copy_queue == third, "round {round}: the copy queue behind them");
            FINISHED.store(number, Ordering::Release);
            bury(number);
        }
        let Some(messages) = messages else { return };
        // SAFETY: each message's buffer is as large as the layer says.
        unsafe {
            for i in 0..messages.GetNumStoredMessages() {
                let mut size = 0;
                messages.GetMessage(i, None, &mut size).unwrap();
                let mut buffer = vec![0u64; size.div_ceil(8)];
                let message = buffer.as_mut_ptr().cast::<D3D12_MESSAGE>();
                messages.GetMessage(i, Some(message), &mut size).unwrap();
                let said = std::slice::from_raw_parts((*message).pDescription, (*message).DescriptionByteLength);
                assert!((*message).Severity.0 > D3D12_MESSAGE_SEVERITY_WARNING.0, "{}", String::from_utf8_lossy(said));
            }
        }
    }
}
