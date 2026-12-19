//! Which copies the host queues' waits for the copy queue stood behind, and
//! the copy queue's line once a minute.
//!
//! A host submission's queue goes behind the copy queue's latest fence
//! signal (`crate::host`, `Host::behind_copies`), whatever classes of copies
//! were sent before that signal. [`Share`] keeps, per signal, the classes
//! sent since the signal before it, so that a wait can be counted by what it
//! stood behind: the fed graphics heap's copies alone, those and others',
//! or others' alone. [`Minute`] sums the per-second counts of
//! `crate::host`'s `copy_line` and of `crate::heapfeed`'s `line` and says
//! them at INFO once a minute, in every build and with no switch.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The bit of copy class `class` (`crate::host::CopyClass as usize`).
pub(crate) const fn bit(class: usize) -> u8 {
    1 << class
}

/// The fed graphics heap's bit (`CopyClass::Heap`; `crate::host` refuses
/// to build if that class is no longer the first).
pub(crate) const HEAP: u8 = bit(0);

/// How many copy classes the counts hold (`crate::host`'s `COPY_CLASSES`).
pub(crate) const CLASSES: usize = 4;

/// Where the lists and the fence signals are in the counts handed to
/// [`second`] (`crate::host`'s `COPY_LIST_COUNT` and `COPY_SIGNAL_COUNT`,
/// held equal there at build time).
pub(crate) const LISTS: usize = 2 * CLASSES;
pub(crate) const SIGNALS: usize = 2 * CLASSES + 1;

/// Signals kept: about a second of them at the eight or so a frame the
/// first runs showed, so that a queue that goes behind the copy queue once
/// in many frames is still told apart.
const RING: usize = 512;

/// Per fence signal of the copy queue, the classes of the copies sent since
/// the signal before it.
pub(crate) struct Share {
    pending: u8,
    ring: [(u64, u8); RING],
}

/// What a wait stood behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Behind {
    /// The fed graphics heap's copies and no others.
    HeapAlone = 0,
    /// The fed heap's copies and others'.
    HeapAndOthers = 1,
    /// Others' alone.
    OthersAlone = 2,
    /// A signal in between is no longer kept.
    NotKept = 3,
}

impl Share {
    pub(crate) const fn new() -> Share {
        Share {
            pending: 0,
            ring: [(0, 0); RING],
        }
    }

    /// Copies of `classes` were sent to the copy queue.
    pub(crate) fn sent(&mut self, classes: u8) {
        self.pending |= classes;
    }

    /// The copy queue's fence was signalled with `value`, behind everything
    /// sent so far.
    pub(crate) fn signalled(&mut self, value: u64) {
        self.ring[(value % RING as u64) as usize] = (value, std::mem::take(&mut self.pending));
    }

    /// A queue that was behind `waited` goes behind `value`: the classes of
    /// the copies it newly stands behind; `None` if a signal in
    /// `(waited, value]` is no longer kept.
    pub(crate) fn behind(&self, waited: u64, value: u64) -> Option<u8> {
        if value <= waited {
            return Some(0);
        }
        if value - waited > RING as u64 {
            return None;
        }
        let mut classes = 0;
        for v in waited + 1..=value {
            let (kept, of) = self.ring[(v % RING as u64) as usize];
            if kept != v {
                return None;
            }
            classes |= of;
        }
        Some(classes)
    }
}

/// [`Behind`] of what [`Share::behind`] answered.
pub(crate) fn kind(classes: Option<u8>) -> Behind {
    match classes {
        None => Behind::NotKept,
        Some(c) if c == HEAP => Behind::HeapAlone,
        Some(c) if c & HEAP != 0 => Behind::HeapAndOthers,
        Some(_) => Behind::OthersAlone,
    }
}

/// How often the line is said, in seconds.
pub(crate) const EVERY: f64 = 60.0;

/// How many counts of the feed a frame line hands over ([`fed_second`],
/// `crate::heapfeed::line`): the six first as `Minute::fed` says, then
/// those at the places below.
pub(crate) const FED: usize = 25;
/// Sends to the copy queue and host submissions that asked for the fed
/// heap's writes in flight, those that found one, nanoseconds they waited.
pub(crate) const FED_MET: usize = 6;
/// Lock sections of announcements that waited for the feed's lock and
/// their nanoseconds; those of the layer's own writes among them and
/// theirs.
pub(crate) const FED_WAITED: usize = 9;
/// In-place writes that were timed: their bytes and nanoseconds.
pub(crate) const FED_TIMED: usize = 13;
/// The enqueues' announcements on the enqueueing thread: nanoseconds, and
/// the bytes announced.
pub(crate) const FED_ENQUEUE: usize = 15;
/// Writes into upload memory outside the feed's lock that were timed:
/// their bytes and nanoseconds.
pub(crate) const FED_STAGED: usize = 17;
/// Writes that overlapped another in flight, and the bytes they shared.
pub(crate) const FED_OVERLAP: usize = 19;
/// An enqueue's batches (`LEONIDA_FED_INPLACE_HELPERS`): those shared with
/// the helper threads and their bytes, those written by their own thread
/// and theirs.
pub(crate) const FED_BATCHES: usize = 21;

/// The sums since the last line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Minute {
    /// The seconds the sums cover (each frame line's own).
    seconds: f64,
    frames: f64,
    /// As `crate::host`'s `COPY_COUNTS`: per class the copies and their
    /// bytes, then the lists ([`LISTS`]) and the fence signals
    /// ([`SIGNALS`]).
    counts: [u64; 2 * CLASSES + 2],
    /// Of the fence signals, those at a submission's head
    /// (`LEONIDA_COPY_EARLY`): with any, a submission signals twice and a
    /// wait "behind the fed heap's copies alone" may be the early send's.
    early: u64,
    /// Submissions put behind the copy queue, and those it had not reached.
    waits: [u64; 2],
    /// Per [`Behind`]: the same two.
    by: [[u64; 2]; 4],
    /// The feed: ranges taken at announcements, their bytes, nanoseconds
    /// its lock was held; ranges written in place, their bytes, ranges
    /// outside the mapping; then what the `FED_` places below name.
    fed: [u64; FED],
    /// Uploads written in place (`crate::shadow::in_place_taken`): of
    /// buffer objects and their bytes, of taken buffers and their bytes,
    /// and those outside their mapping.
    owned: [u64; 5],
    /// What the threads that submit spent (`crate::submitpath`), at its
    /// places.
    submit: [u64; crate::submitpath::COUNTS],
    /// What the host copies' bus writer did (`crate::buswrite::Counts`,
    /// in its order).
    bus: [u64; 9],
    /// The host queues' GPU waits for it (`LEONIDA_BUSWRITE_GPU_WAIT`, the
    /// rest of `crate::buswrite::Counts`, in its order).
    bus_gpu: [u64; 9],
    /// The takes of the copies' lock that found it held
    /// (`crate::shadow::sends_waits_taken`, in its order).
    sends_waits: [u64; 5],
}

impl Minute {
    pub(crate) const fn new() -> Minute {
        Minute {
            seconds: 0.0,
            frames: 0.0,
            counts: [0; 2 * CLASSES + 2],
            early: 0,
            waits: [0; 2],
            by: [[0; 2]; 4],
            fed: [0; FED],
            owned: [0; 5],
            submit: [0; crate::submitpath::COUNTS],
            bus: [0; 9],
            bus_gpu: [0; 9],
            sends_waits: [0; 5],
        }
    }

    /// The counts of one frame line, which covered `seconds` and `frames`
    /// frames.
    pub(crate) fn add(
        &mut self,
        seconds: f64,
        frames: f64,
        counts: &[u64; 2 * CLASSES + 2],
        early: u64,
        waits: [u64; 2],
        by: [[u64; 2]; 4],
    ) {
        self.seconds += seconds;
        self.frames += frames;
        for (sum, n) in self.counts.iter_mut().zip(counts) {
            *sum += n;
        }
        self.early += early;
        for (sum, n) in self.waits.iter_mut().zip(waits) {
            *sum += n;
        }
        for (sums, ns) in self.by.iter_mut().zip(by) {
            for (sum, n) in sums.iter_mut().zip(ns) {
                *sum += n;
            }
        }
    }

    /// One frame line's counts of the feed.
    pub(crate) fn add_fed(&mut self, fed: [u64; FED]) {
        for (sum, n) in self.fed.iter_mut().zip(fed) {
            *sum += n;
        }
    }

    /// What the threads that submit spent since the last call
    /// (`crate::submitpath::taken`).
    pub(crate) fn add_submit(&mut self, submit: [u64; crate::submitpath::COUNTS]) {
        for (sum, n) in self.submit.iter_mut().zip(submit) {
            *sum += n;
        }
    }

    /// What the host copies' bus writer did since its counts were last
    /// taken (`crate::buswrite::HOST_COPIES`).
    pub(crate) fn add_bus(&mut self, bus: crate::buswrite::Counts) {
        let crate::buswrite::Counts {
            jobs,
            bytes,
            refused,
            failed,
            busy,
            asked,
            behind,
            waited,
            longest,
            placed_graphics,
            placed_compute,
            met,
            signals,
            signal_ns,
            lag_ns,
            lag_longest,
            taken_over,
            failed_signals,
        } = bus;
        for (sum, n) in self.bus.iter_mut().zip([jobs, bytes, refused, failed, busy, asked, behind, waited]) {
            *sum += n;
        }
        self.bus[8] = self.bus[8].max(longest);
        let gpu = [placed_graphics, placed_compute, met, signals, signal_ns, lag_ns, lag_longest, taken_over, failed_signals];
        for (i, (sum, n)) in self.bus_gpu.iter_mut().zip(gpu).enumerate() {
            *sum = if i == 6 { (*sum).max(n) } else { *sum + n };
        }
    }

    /// One second's takes of the copies' lock that found it held
    /// (`crate::shadow::sends_waits_taken`): the longest kept, the rest
    /// summed.
    pub(crate) fn add_sends_waits(&mut self, waits: [u64; 5]) {
        for (i, (sum, n)) in self.sends_waits.iter_mut().zip(waits).enumerate() {
            *sum = if i == 2 { (*sum).max(n) } else { *sum + n };
        }
    }

    /// One second's uploads written in place (`crate::shadow::in_place_taken`).
    pub(crate) fn add_owned(&mut self, owned: [u64; 5]) {
        for (sum, n) in self.owned.iter_mut().zip(owned) {
            *sum += n;
        }
    }

    /// The report over what was summed; `None` when there is nothing to
    /// say. `state`: what was made in card memory the CPU maps since the
    /// start and what was not ([`in_place_state`]), each of its lines a
    /// line here, said last; left out when empty.
    pub(crate) fn line(&self, state: &str) -> Option<String> {
        let nothing = self.counts.iter().all(|&v| v == 0)
            && self.waits == [0, 0]
            && self.fed == [0; FED]
            && self.owned == [0; 5]
            && self.bus == [0; 9]
            && self.bus_gpu == [0; 9]
            && self.sends_waits == [0; 5]
            // (The sends' time alone, read at every submission, is not
            // something to say.)
            && self
                .submit
                .iter()
                .enumerate()
                .all(|(i, &v)| v == 0 || i == crate::submitpath::SENDS_NS);
        if self.frames <= 0.0 || nothing {
            return None;
        }
        let n = |v: u64| v as f64 / self.frames;
        let mb = |v: u64| v as f64 / 1e6 / self.frames;
        let class = |k: usize| (n(self.counts[2 * k]), mb(self.counts[2 * k + 1]));
        let [h, o, t, p] = [0, 1, 2, 3].map(class);
        let by = |k: Behind| (n(self.by[k as usize][0]), n(self.by[k as usize][1]));
        let [alone, with, others, lost] = [
            Behind::HeapAlone,
            Behind::HeapAndOthers,
            Behind::OthersAlone,
            Behind::NotKept,
        ]
        .map(by);
        let ms = |ns: u64| ns as f64 / 1e6 / self.frames;
        // Megabytes a second over what was timed; 0 with nothing timed.
        let rate = |bytes: u64, ns: u64| {
            if ns == 0 {
                0.0
            } else {
                bytes as f64 / 1e6 / (ns as f64 / 1e9)
            }
        };
        let (met, waited) = (&self.fed[FED_MET..FED_MET + 3], &self.fed[FED_WAITED..FED_WAITED + 4]);
        let (timed, staged) = (&self.fed[FED_TIMED..FED_TIMED + 2], &self.fed[FED_STAGED..FED_STAGED + 2]);
        let (enqueue, overlap) = (&self.fed[FED_ENQUEUE..FED_ENQUEUE + 2], &self.fed[FED_OVERLAP..FED_OVERLAP + 2]);
        let batches = &self.fed[FED_BATCHES..FED_BATCHES + 4];
        let timed_share = if self.fed[4] == 0 {
            0.0
        } else {
            100.0 * timed[0] as f64 / self.fed[4] as f64
        };
        let mut line = format!(
            "copy queue: over the last {:.0} s, per frame over {:.0} frames\n  \
             the fed graphics heap: {:.0} ranges taken at announcements ({:.2} MB), the feed's lock held {:.1} \
             microseconds; sent as {:.1} copies ({:.2} MB)\n  \
             written in place: {:.0} of the ranges taken ({:.2} MB), {:.2} outside the mapping\n  \
             the feed's lock: announcements that waited for it {:.1} ({:.3} ms), writes of ours among them {:.1} \
             ({:.3} ms); the enqueue's announcements {:.3} ms for {:.2} MB\n  \
             writes in flight: sends to the copy queue and submissions that found one {:.2} of {:.1} (waited {:.3} \
             ms); overlapping another in flight {:.2} ({:.3} MB, LEONIDA_CARD_TIMES)\n  \
             writes of 4096 bytes or more, timed: into upload memory outside the lock {:.2} MB at {:.0} MB/s; in \
             place {:.2} MB at {:.0} MB/s ({:.0} % of the bytes written in place)\n  \
             the enqueue's batches (LEONIDA_FED_INPLACE_HELPERS): shared with helper threads {:.2} ({:.2} MB), \
             written by their own thread {:.2} ({:.2} MB)\n  \
             others sent: buffer objects {:.1} copies ({:.2} MB), taken buffers {:.1} ({:.2} MB), pieces {:.1} \
             ({:.2} MB)\n  \
             {:.1} lists, {:.1} fence signals ({:.1} at a submission's head, LEONIDA_COPY_EARLY)\n  \
             host submissions put behind it {:.1}, of them {:.1} it had not reached\n  \
             by what they went behind (all, not reached): the fed heap's copies alone {:.1}, {:.1}; the fed \
             heap's and others' {:.1}, {:.1}; others' alone {:.1}, {:.1}; not told apart {:.1}, {:.1}",
            self.seconds,
            self.frames,
            n(self.fed[0]),
            mb(self.fed[1]),
            n(self.fed[2]) / 1e3,
            h.0,
            h.1,
            n(self.fed[3]),
            mb(self.fed[4]),
            n(self.fed[5]),
            n(waited[0]),
            ms(waited[1]),
            n(waited[2]),
            ms(waited[3]),
            ms(enqueue[0]),
            mb(enqueue[1]),
            n(met[1]),
            n(met[0]),
            ms(met[2]),
            n(overlap[0]),
            mb(overlap[1]),
            mb(staged[0]),
            rate(staged[0], staged[1]),
            mb(timed[0]),
            rate(timed[0], timed[1]),
            timed_share,
            n(batches[0]),
            mb(batches[1]),
            n(batches[2]),
            mb(batches[3]),
            o.0,
            o.1,
            t.0,
            t.1,
            p.0,
            p.1,
            n(self.counts[LISTS]),
            n(self.counts[SIGNALS]),
            n(self.early),
            n(self.waits[0]),
            n(self.waits[1]),
            alone.0,
            alone.1,
            with.0,
            with.1,
            others.0,
            others.1,
            lost.0,
            lost.1,
        );
        line.push_str(&format!(
            "\n  written in place at the title's events: buffer objects {:.1} ({:.2} MB), taken buffers {:.1} ({:.2} \
             MB), {:.2} outside their mapping",
            n(self.owned[0]),
            mb(self.owned[1]),
            n(self.owned[2]),
            mb(self.owned[3]),
            n(self.owned[4]),
        ));
        if self.sends_waits != [0; 5] {
            let [takes, waited, longest, first, first_waited] = self.sends_waits;
            line.push_str(&format!(
                "\n  takes of the copies' lock (buffer objects', taken buffers') that found it held: {:.2} a frame, \
                 waited {:.3} ms, the longest {:.3} ms\n  \
                 of them at a copy's first use, the buffer table's write lock held meanwhile: {:.2}, waited {:.3} ms",
                n(takes),
                ms(waited),
                longest as f64 / 1e6,
                n(first),
                ms(first_waited),
            ));
        }
        if self.bus != [0; 9] {
            let [jobs, bytes, refused, failed, busy, asked, behind, waited, longest] = self.bus;
            line.push_str(&format!(
                "\n  the bus writer's jobs (LEONIDA_HOSTCOPY_INPLACE_ASYNC): {:.1} ({:.2} MB), {:.2} refused and written at \
                 the event, {:.2} not landed whole\n  \
                 the bus writer busy {:.3} ms\n  \
                 waits for the bus writer (submissions, and uploads written after it): {:.2} of {:.1} found it behind, \
                 waited {:.3} ms, the longest {:.3} ms",
                n(jobs),
                mb(bytes),
                n(refused),
                n(failed),
                ms(busy),
                n(behind),
                n(asked),
                ms(waited),
                longest as f64 / 1e6,
            ));
        }
        if self.bus_gpu != [0; 9] {
            let [graphics, compute, met, signals, signal_ns, lag, lag_longest, taken_over, failed] = self.bus_gpu;
            line.push_str(&format!(
                "\n  GPU waits for the bus writer (LEONIDA_BUSWRITE_GPU_WAIT): {:.2} a frame put on host queues (graphics {:.2}, \
                 compute {:.2}), {:.2} found it there\n  \
                 it reached them {:.3} ms a frame after they were put, the longest {:.3} ms; {:.1} signals ({:.3} ms), \
                 {taken_over} taken over, {failed} signals failed",
                n(graphics + compute),
                n(graphics),
                n(compute),
                n(met),
                ms(lag),
                lag_longest as f64 / 1e6,
                n(signals),
                ms(signal_ns),
            ));
        }
        {
            use crate::submitpath as s;
            let at = |i: usize| self.submit[i];
            // The time from an enqueue to its lists, each: over the lists
            // that took one.
            let each = if at(s::REACHES) == 0 {
                0.0
            } else {
                at(s::ENQUEUE_TO_LISTS_NS) as f64 / 1e6 / at(s::REACHES) as f64
            };
            line.push_str(&format!(
                "\n  the threads that submit: buffer objects used under an open write lock, up at submissions {:.2} \
                 ({:.3} ms); copies recorded and sent at submissions {:.3} ms\n  \
                 write-lock closes that went up {:.1} ({:.3} ms), {:.1} of them on a thread that handed the title's \
                 lists over this frame or the last ({:.3} ms)\n  \
                 from an enqueue's end to its thread's next lists: {:.3} ms a frame, {:.3} ms each over {:.1} lists; \
                 {:.1} of {:.1} enqueues reached them, {:.2} lists after more than 100 ms left out",
                n(at(s::OPEN_USES)),
                ms(at(s::OPEN_USES_NS)),
                ms(at(s::SENDS_NS)),
                n(at(s::CLOSES)),
                ms(at(s::CLOSES_NS)),
                n(at(s::CLOSES_SUBMITTER)),
                ms(at(s::CLOSES_SUBMITTER_NS)),
                ms(at(s::ENQUEUE_TO_LISTS_NS)),
                each,
                n(at(s::REACHES)),
                n(at(s::ENQUEUES_REACHED)),
                n(at(s::ENQUEUES)),
                n(at(s::STALE_REACHES)),
            ));
        }
        for said in state.lines() {
            line.push_str("\n  ");
            line.push_str(said);
        }
        Some(line)
    }

    /// Once [`EVERY`] seconds are summed: the report over them
    /// ([`Minute::line`]), and the sums begin anew.
    fn said(&mut self, state: &str) -> Option<String> {
        if self.seconds < EVERY {
            return None;
        }
        std::mem::replace(self, Minute::new()).line(state)
    }
}

static SHARE: Mutex<Share> = Mutex::new(Share::new());

/// Since the last frame line, per [`Behind`]: waits counted, and of them
/// those put on a queue.
static WAITS: [[AtomicU64; 2]; 4] = [const { [const { AtomicU64::new(0) }; 2] }; 4];

static MINUTE: Mutex<Minute> = Mutex::new(Minute::new());

/// Copies of `classes` went to the copy queue (`Host::copy_send_refs`).
pub(crate) fn sent(classes: u8) {
    SHARE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .sent(classes);
}

/// The copy queue's fence is signalled with `value`
/// (`Host::signal_copies`, before it lets `value` be seen).
pub(crate) fn signalled(value: u64) {
    SHARE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .signalled(value);
}

/// A host queue that was behind `waited` goes behind `value`
/// (`Host::behind_copies`); `put`: a wait went on the queue (the copy queue
/// had not reached `value`).
pub(crate) fn behind(waited: u64, value: u64, put: bool) {
    let k = kind(
        SHARE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .behind(waited, value),
    ) as usize;
    WAITS[k][0].fetch_add(1, Relaxed);
    if put {
        WAITS[k][1].fetch_add(1, Relaxed);
    }
}

/// [`WAITS`], taken: they count from 0 again.
fn drained() -> [[u64; 2]; 4] {
    std::array::from_fn(|k| std::array::from_fn(|i| WAITS[k][i].swap(0, Relaxed)))
}

/// One frame line's counts of the feed (`crate::heapfeed::line`, called
/// before [`second`]).
pub(crate) fn fed_second(fed: [u64; FED]) {
    MINUTE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .add_fed(fed);
}

/// [`second`] into `minute`: the report, when it is due.
fn second_into(
    minute: &mut Minute,
    state: &str,
    seconds: f64,
    frames: f64,
    counts: &[u64; 2 * CLASSES + 2],
    early: u64,
    waits: [u64; 2],
    submit: [u64; crate::submitpath::COUNTS],
) -> Option<String> {
    minute.add(seconds, frames, counts, early, waits, drained());
    minute.add_owned(crate::shadow::in_place_taken());
    minute.add_sends_waits(crate::shadow::sends_waits_taken());
    minute.add_bus(crate::buswrite::HOST_COPIES.taken());
    minute.add_submit(submit);
    minute.said(state)
}

/// What was made in card memory the CPU maps since the start and what was
/// not, for the switches that were asked, two lines each ([`state_lines`]);
/// empty with none.
fn in_place_state() -> String {
    let mut state = in_place_state_of(
        crate::perf_flags::fed_inplace(),
        crate::perf_flags::hostcopy_inplace(),
    );
    if let Some(line) = force_line(&crate::heapfeed::in_force()) {
        if !state.is_empty() {
            state.push('\n');
        }
        state.push_str(&line);
    }
    if let Some(line) = crate::heapfeed::light_line() {
        if !state.is_empty() {
            state.push('\n');
        }
        state.push_str(&line);
    }
    state
}

/// The line that names the switches of the fed heap's writes that are in
/// force (`crate::heapfeed::in_force`: what the first fill decided, not
/// what was asked); none with none.
fn force_line(switches: &[&str]) -> Option<String> {
    (!switches.is_empty()).then(|| format!("the fed heap's writes, in force: {}", switches.join(", ")))
}

/// [`in_place_state`] with `fed` and `hostcopy`: whether the fed heap's
/// switch and the host copies' were asked.
fn in_place_state_of(fed: bool, hostcopy: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    if fed {
        lines.extend(state_lines("the fed heap", "", &crate::heapfeed::INPLACE));
    }
    if hostcopy {
        let [placed, kept] = crate::ownedslab::mapped_counts();
        let alive = host_copies_alive(crate::shadow::HOSTCOPY_LIVE.bytes(), placed, kept);
        lines.extend(state_lines(
            "host copies",
            &alive,
            &crate::shadow::HOSTCOPY_INPLACE,
        ));
    }
    lines.join("\n")
}

/// The state of one switch, of `what` it makes in card memory the CPU maps:
/// what was made since the start, after `alive` (what is alive now, where
/// that is counted: [`host_copies_alive`]; else empty), then on a line of
/// its own what was not made, by reason. Two lines, so that neither passes
/// the 200 characters of a log line, whatever the counts.
fn state_lines(what: &str, alive: &str, tally: &crate::cardwrite::Tally) -> [String; 2] {
    [
        format!(
            "in place since the start: {what} {alive}{}",
            tally.made_words()
        ),
        format!("{what} not made in place: {}", tally.refused_words()),
    ]
}

/// For [`state_lines`]: the host copies alive in card memory the CPU maps,
/// `alive` bytes of them (each on 64 KiB: the figure the cap of 1 GiB is
/// held against), and what the heaps they share take: `kept` bytes of
/// heaps for `placed` bytes of ranges placed in them (copies of 1 MiB or
/// less, and ranges let go that wait for the card). A copy over 1 MiB is a
/// buffer of its own, of its size. So the card memory the copies take is
/// about `alive - placed + kept`: the heaps may hold up to twice what is
/// placed in them and 64 MiB more (`crate::ownedslab`). Card memory in all
/// is on the card memory lines.
fn host_copies_alive(alive: u64, placed: u64, kept: u64) -> String {
    format!(
        "{} MiB alive (shared heaps of {} MiB hold {} MiB of ranges placed), ",
        alive >> 20,
        kept >> 20,
        placed >> 20
    )
}

/// One frame line's counts of the copy queue, which covered `seconds` and
/// `frames` frames (`crate::host`'s `copy_line`): summed, and said at INFO
/// every [`EVERY`] seconds.
pub(crate) fn second(
    seconds: f64,
    frames: f64,
    counts: &[u64; 2 * CLASSES + 2],
    early: u64,
    waits: [u64; 2],
) {
    // (Made before the lock is taken.)
    let state = in_place_state();
    let line = second_into(
        &mut MINUTE.lock().unwrap_or_else(|e| e.into_inner()),
        &state,
        seconds,
        frames,
        counts,
        early,
        waits,
        crate::submitpath::taken(),
    );
    if let Some(line) = line {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_stands_behind_the_classes_sent_since_the_value_it_had() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(1));
        share.sent(bit(2));
        share.signalled(2);
        share.sent(HEAP);
        share.signalled(3);
        assert_eq!(share.behind(0, 1), Some(HEAP));
        assert_eq!(share.behind(1, 2), Some(bit(1) | bit(2)));
        assert_eq!(share.behind(0, 3), Some(HEAP | bit(1) | bit(2)));
        assert_eq!(share.behind(2, 3), Some(HEAP));
        assert_eq!(share.behind(3, 3), Some(0), "nothing new to stand behind");
    }

    #[test]
    fn classes_sent_after_a_signal_wait_for_the_next_one() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(3));
        assert_eq!(
            share.behind(0, 1),
            Some(HEAP),
            "the pieces' copies are behind no signal yet"
        );
        share.signalled(2);
        assert_eq!(share.behind(1, 2), Some(bit(3)));
    }

    #[test]
    fn a_signal_no_longer_kept_is_said_so() {
        let mut share = Share::new();
        for value in 1..=(RING as u64 + 5) {
            share.sent(HEAP);
            share.signalled(value);
        }
        assert_eq!(share.behind(0, 3), None, "signals 1 to 3 were overwritten");
        assert_eq!(
            share.behind(0, RING as u64 + 5),
            None,
            "more signals than are kept"
        );
        assert_eq!(share.behind(RING as u64, RING as u64 + 5), Some(HEAP));
        assert_eq!(
            share.behind(RING as u64 + 5, RING as u64 + 7),
            None,
            "a signal never made here (another signaller) is not kept"
        );
    }

    #[test]
    fn a_wait_is_named_by_the_fed_heaps_part_in_it() {
        assert_eq!(kind(Some(HEAP)), Behind::HeapAlone);
        assert_eq!(kind(Some(HEAP | bit(2))), Behind::HeapAndOthers);
        assert_eq!(kind(Some(bit(1) | bit(3))), Behind::OthersAlone);
        assert_eq!(kind(Some(0)), Behind::OthersAlone);
        assert_eq!(kind(None), Behind::NotKept);
    }

    #[test]
    fn a_wait_as_many_signals_late_as_are_kept_is_still_told_apart() {
        let mut share = Share::new();
        let last = RING as u64 + 5;
        for value in 1..=last {
            share.sent(if value == 6 { bit(2) } else { HEAP });
            share.signalled(value);
        }
        assert_eq!(
            share.behind(5, last),
            Some(HEAP | bit(2)),
            "exactly as many as are kept"
        );
        assert_eq!(share.behind(4, last), None, "one more");
    }

    #[test]
    fn a_queue_a_hundred_signals_late_is_told_apart() {
        let mut share = Share::new();
        for value in 1..=100 {
            share.sent(bit(1));
            share.signalled(value);
        }
        assert_eq!(share.behind(0, 100), Some(bit(1)));
    }

    /// The only test that touches the statics.
    #[test]
    fn the_entry_points_count_each_wait_once_by_what_it_stood_behind() {
        let base = 1_000_000;
        drained();
        sent(HEAP);
        signalled(base + 1);
        behind(base, base + 1, true);
        assert_eq!(drained(), [[1, 1], [0, 0], [0, 0], [0, 0]]);
        assert_eq!(drained(), [[0; 2]; 4], "taken: they count from 0 again");
        sent(HEAP);
        sent(bit(2));
        signalled(base + 2);
        behind(base + 1, base + 2, false);
        sent(bit(1));
        signalled(base + 3);
        behind(base + 2, base + 3, true);
        behind(base + 2, base + 3, true);
        behind(base + 3, base + 3, false);
        assert_eq!(drained(), [[0, 0], [1, 0], [3, 2], [0, 0]]);
        behind(0, base + 3, true);
        assert_eq!(drained(), [[0, 0], [0, 0], [0, 0], [1, 1]]);

        // The frame line's entry takes the waits into the sums it is given.
        behind(base, base + 1, true);
        behind(base + 1, base + 2, false);
        let mut minute = Minute::new();
        let mut counts = [0; 2 * CLASSES + 2];
        counts[SIGNALS] = 3;
        assert_eq!(
            second_into(&mut minute, "", 1.0, 50.0, &counts, 0, [2, 1], [0; crate::submitpath::COUNTS]),
            None
        );
        let mut expected = Minute::new();
        expected.add(
            1.0,
            50.0,
            &counts,
            0,
            [2, 1],
            [[1, 1], [1, 0], [0, 0], [0, 0]],
        );
        assert_eq!(minute, expected);
        assert_eq!(drained(), [[0; 2]; 4]);
        let line = second_into(&mut minute, "", EVERY, 50.0, &counts, 0, [0, 0], [0; crate::submitpath::COUNTS]).expect("due");
        assert!(
            line.contains(
                "the fed heap's copies alone 0.0, 0.0; the fed heap's and others' 0.0, 0.0"
            ),
            "{line}"
        );
        assert!(
            line.contains("host submissions put behind it 0.0, of them 0.0"),
            "{line}"
        );
        assert_eq!(minute, Minute::new());
    }

    /// A frame line's counts of the feed, each group at its place.
    fn fed_of(
        first: [u64; 6],
        met: [u64; 3],
        waited: [u64; 4],
        timed: [u64; 2],
        enqueue: [u64; 2],
        staged: [u64; 2],
        overlap: [u64; 2],
        batches: [u64; 4],
    ) -> [u64; FED] {
        let mut fed = [0; FED];
        fed[..6].copy_from_slice(&first);
        fed[FED_MET..FED_MET + 3].copy_from_slice(&met);
        fed[FED_WAITED..FED_WAITED + 4].copy_from_slice(&waited);
        fed[FED_TIMED..FED_TIMED + 2].copy_from_slice(&timed);
        fed[FED_ENQUEUE..FED_ENQUEUE + 2].copy_from_slice(&enqueue);
        fed[FED_STAGED..FED_STAGED + 2].copy_from_slice(&staged);
        fed[FED_OVERLAP..FED_OVERLAP + 2].copy_from_slice(&overlap);
        fed[FED_BATCHES..FED_BATCHES + 4].copy_from_slice(&batches);
        fed
    }

    /// The six first counts alone.
    fn fed6(first: [u64; 6]) -> [u64; FED] {
        fed_of(first, [0; 3], [0; 4], [0; 2], [0; 2], [0; 2], [0; 2], [0; 4])
    }

    /// Every figure differs from every other, so that two of them changing
    /// places shows.
    fn a_minute() -> Minute {
        let mut minute = Minute::new();
        // Two frame lines of 31 s and 50 frames each.
        for _ in 0..2 {
            minute.add(
                31.0,
                50.0,
                // heap 350,000 copies of 1,500 MB; objects 3,000 of 700 MB; taken 500 of 412.5 MB;
                // pieces 125 of 6 MB; 475 lists, 425 signals.
                &[
                    350_000,
                    1_500_000_000,
                    3_000,
                    700_000_000,
                    500,
                    412_500_000,
                    125,
                    6_000_000,
                    475,
                    425,
                ],
                25,
                [395, 370],
                [[100, 90], [250, 245], [35, 30], [10, 5]],
            );
            minute.add_fed(fed_of(
                [
                    450_000,
                    1_550_000_000,
                    60_000_000,
                    440_000,
                    1_525_000_000,
                    50,
                ],
                // 460 sends and submissions asked, 115 found a write and waited 21 ms in all.
                [23_000, 5_750, 1_050_000_000],
                // 2,000 lock sections waited 44 ms, 150 of them writes of ours, 2.5 ms.
                [100_000, 2_200_000_000, 7_500, 125_000_000],
                // 610 MB timed in place in 0.254 s: 2,400 MB/s; 20 % of the 3,050 MB written.
                [305_000_000, 127_083_333],
                // The enqueues: 1.9 ms a frame for 12.6 MB.
                [95_000_000, 630_000_000],
                // 800 MB timed into upload memory in 0.1 s: 8,000 MB/s.
                [400_000_000, 50_000_000],
                // 12 writes overlapped another in flight, over 3 KB.
                [6, 1_500],
                // 130 batches shared (910 MB), 44 written by their own thread (11 MB).
                [65, 455_000_000, 22, 5_500_000],
            ));
        }
        // Uploads written in place: buffer objects 6,100 of 1,410 MB, taken buffers 1,050 of 810 MB, 300 outside.
        minute.add_owned([6_100, 1_410_000_000, 1_050, 810_000_000, 300]);
        minute
    }

    #[test]
    fn the_minute_line_says_each_figure_per_frame() {
        assert_eq!(
            a_minute()
                .line("in place since the start: the fed heap 1 made (174 MiB)")
                .as_deref(),
            Some(
                "copy queue: over the last 62 s, per frame over 100 frames\n  \
                 the fed graphics heap: 9000 ranges taken at announcements (31.00 MB), the feed's lock held 1200.0 \
                 microseconds; sent as 7000.0 copies (30.00 MB)\n  \
                 written in place: 8800 of the ranges taken (30.50 MB), 1.00 outside the mapping\n  \
                 the feed's lock: announcements that waited for it 2000.0 (44.000 ms), writes of ours among them \
                 150.0 (2.500 ms); the enqueue's announcements 1.900 ms for 12.60 MB\n  \
                 writes in flight: sends to the copy queue and submissions that found one 115.00 of 460.0 (waited \
                 21.000 ms); overlapping another in flight 0.12 (0.000 MB, LEONIDA_CARD_TIMES)\n  \
                 writes of 4096 bytes or more, timed: into upload memory outside the lock 8.00 MB at 8000 MB/s; in \
                 place 6.10 MB at 2400 MB/s (20 % of the bytes written in place)\n  \
                 the enqueue's batches (LEONIDA_FED_INPLACE_HELPERS): shared with helper threads 1.30 (9.10 MB), \
                 written by their own thread 0.44 (0.11 MB)\n  \
                 others sent: buffer objects 60.0 copies (14.00 MB), taken buffers 10.0 (8.25 MB), pieces 2.5 \
                 (0.12 MB)\n  \
                 9.5 lists, 8.5 fence signals (0.5 at a submission's head, LEONIDA_COPY_EARLY)\n  \
                 host submissions put behind it 7.9, of them 7.4 it had not reached\n  \
                 by what they went behind (all, not reached): the fed heap's copies alone 2.0, 1.8; the fed \
                 heap's and others' 5.0, 4.9; others' alone 0.7, 0.6; not told apart 0.2, 0.1\n  \
                 written in place at the title's events: buffer objects 61.0 (14.10 MB), taken buffers 10.5 (8.10 MB), \
                 3.00 outside their mapping\n  \
                 the threads that submit: buffer objects used under an open write lock, up at submissions 0.00 \
                 (0.000 ms); copies recorded and sent at submissions 0.000 ms\n  \
                 write-lock closes that went up 0.0 (0.000 ms), 0.0 of them on a thread that handed the title's \
                 lists over this frame or the last (0.000 ms)\n  \
                 from an enqueue's end to its thread's next lists: 0.000 ms a frame, 0.000 ms each over 0.0 lists; \
                 0.0 of 0.0 enqueues reached them, 0.00 lists after more than 100 ms left out\n  \
                 in place since the start: the fed heap 1 made (174 MiB)"
            )
        );
    }

    /// Each line of the state is a line of the report, indented as the
    /// others.
    #[test]
    fn the_minute_line_says_each_line_of_the_state_on_a_line_of_its_own() {
        let line = a_minute()
            .line("in place since the start: the fed heap 1 made (174 MiB)\nthe fed heap not made in place: none")
            .expect("a line");
        assert!(
            line.ends_with(
                "\n  in place since the start: the fed heap 1 made (174 MiB)\n  the fed heap not made in place: none"
            ),
            "{line}"
        );
    }

    /// A switch's state: what was made on one line, with what is alive
    /// said first where there is such a count, and the refusals by reason
    /// on a line of their own.
    #[test]
    fn a_switchs_state_says_what_was_made_and_what_was_not_on_a_line_each() {
        use crate::cardwrite::Tally;
        let tally = Tally::of(8, 4 << 20, [0, 0, 0, 2, 1, 0]);
        assert_eq!(
            state_lines("the fed heap", "", &tally),
            [
                "in place since the start: the fed heap 8 made (4 MiB)",
                "the fed heap not made in place: 0 no card memory the CPU maps, 0 the NVAPI route only, 0 under Wine, 2 \
                 past the cap, 1 no room on the card, 0 refused by the host"
            ]
        );
        // 3 MiB of copies alive; 2 MiB of ranges placed in shared heaps of 16 MiB (the rest are committed).
        let alive = host_copies_alive(3 << 20, 2 << 20, 16 << 20);
        assert_eq!(
            alive,
            "3 MiB alive (shared heaps of 16 MiB hold 2 MiB of ranges placed), "
        );
        assert_eq!(
            state_lines("host copies", &alive, &tally)[0],
            "in place since the start: host copies 3 MiB alive (shared heaps of 16 MiB hold 2 MiB of ranges placed), 8 \
             made (4 MiB)"
        );
    }

    /// The switches in force are named on one line, and nothing is said
    /// with none.
    #[test]
    fn the_switches_of_the_feeds_writes_in_force_are_named() {
        assert_eq!(force_line(&[]), None);
        assert_eq!(
            force_line(&["LEONIDA_FED_STAGE_UNLOCKED"]).as_deref(),
            Some("the fed heap's writes, in force: LEONIDA_FED_STAGE_UNLOCKED")
        );
        assert_eq!(
            force_line(&["A", "B"]).as_deref(),
            Some("the fed heap's writes, in force: A, B")
        );
    }

    /// The light counters' state (`crate::heapfeed::light_line`: nothing
    /// without `LEONIDA_FED_LIGHT_COUNTERS` in force) goes on the line after
    /// the switches in force.
    #[test]
    fn the_light_counters_state_follows_the_switches_in_force() {
        let source = include_str!("copyshare.rs").replace("\r\n", "\n");
        let from = source.find("\nfn in_place_state() -> String {\n").expect("the state");
        let state = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        let force = state.find("force_line(&crate::heapfeed::in_force())").expect("the switches in force");
        let light = state.find("crate::heapfeed::light_line()").expect("the light counters' state");
        assert!(force < light, "{state}");
    }

    /// What the threads that submit spent (`crate::submitpath`), per frame,
    /// on three lines of their own; alone they are something to say, and
    /// two seconds' counts are summed.
    #[test]
    fn the_threads_that_submit_are_said_per_frame() {
        use crate::submitpath as s;
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        assert_eq!(minute.line(""), None);
        let mut c = [0u64; s::COUNTS];
        c[s::OPEN_USES] = 125;
        c[s::OPEN_USES_NS] = 15_000_000;
        c[s::SENDS_NS] = 40_000_000;
        c[s::CLOSES] = 3_500;
        c[s::CLOSES_NS] = 75_000_000;
        c[s::CLOSES_SUBMITTER] = 1_500;
        c[s::CLOSES_SUBMITTER_NS] = 30_000_000;
        c[s::ENQUEUES] = 2_750;
        c[s::ENQUEUES_REACHED] = 2_700;
        c[s::REACHES] = 450;
        c[s::ENQUEUE_TO_LISTS_NS] = 22_500_000;
        c[s::STALE_REACHES] = 3;
        minute.add_submit(c);
        c[s::STALE_REACHES] = 4;
        minute.add_submit(c);
        let line = minute.line("").expect("the threads that submit alone are something to say");
        assert!(
            line.contains(
                "\n  the threads that submit: buffer objects used under an open write lock, up at submissions 2.50 \
                 (0.300 ms); copies recorded and sent at submissions 0.800 ms\n  \
                 write-lock closes that went up 70.0 (1.500 ms), 30.0 of them on a thread that handed the title's \
                 lists over this frame or the last (0.600 ms)\n  \
                 from an enqueue's end to its thread's next lists: 0.450 ms a frame, 0.050 ms each over 9.0 lists; \
                 54.0 of 55.0 enqueues reached them, 0.07 lists after more than 100 ms left out"
            ),
            "{line}"
        );
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
    }

    /// The sends' time alone, read at every submission, is nothing to say.
    #[test]
    fn the_sends_time_alone_is_nothing_to_say() {
        use crate::submitpath as s;
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        let mut c = [0u64; s::COUNTS];
        c[s::SENDS_NS] = 5_000_000;
        minute.add_submit(c);
        assert_eq!(minute.line(""), None);
    }

    /// With wide figures (five-digit counts and three-digit milliseconds a
    /// frame) no line of the three passes the log's 200 characters.
    #[test]
    fn the_threads_that_submit_stay_within_a_lines_length_with_wide_figures() {
        use crate::submitpath as s;
        let mut minute = Minute::new();
        minute.add(1.0, 1.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        let mut c = [12_345u64; s::COUNTS];
        for ns in [s::OPEN_USES_NS, s::SENDS_NS, s::CLOSES_NS, s::CLOSES_SUBMITTER_NS, s::ENQUEUE_TO_LISTS_NS] {
            c[ns] = 123_456_789;
        }
        c[s::REACHES] = 1;
        minute.add_submit(c);
        let line = minute.line("").expect("a line");
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
    }

    /// The bus writer's figures, per frame, on two lines of their own after
    /// the uploads written at the title's events, within a line's length
    /// with wide figures; something to say on their own; absent while the
    /// writer did nothing.
    #[test]
    fn the_bus_writers_figures_are_said_per_frame_on_lines_of_their_own() {
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        assert!(minute.line("").is_none(), "nothing to say");
        minute.add_bus(crate::buswrite::Counts {
            jobs: 7_000,
            bytes: 2_310_000_000,
            refused: 30,
            failed: 2,
            busy: 250_000_000,
            asked: 900,
            behind: 45,
            waited: 6_000_000,
            longest: 1_250_000,
            ..Default::default()
        });
        let line = minute.line("").expect("the writer's figures are something to say");
        assert!(
            line.contains(
                "\n  written in place at the title's events: buffer objects 0.0 (0.00 MB), taken buffers 0.0 (0.00 MB), \
                 0.00 outside their mapping\n  \
                 the bus writer's jobs (LEONIDA_HOSTCOPY_INPLACE_ASYNC): 70.0 (23.10 MB), 0.30 refused and written at \
                 the event, 0.02 not landed whole\n  \
                 the bus writer busy 2.500 ms\n  \
                 waits for the bus writer (submissions, and uploads written after it): 0.45 of 9.0 found it behind, \
                 waited 0.060 ms, the longest 1.250 ms\n"
            ),
            "{line}"
        );
        let mut wide = Minute::new();
        wide.add(1.0, 1.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        wide.add_bus(crate::buswrite::Counts {
            jobs: 12_345,
            bytes: 123_456_789_000,
            refused: 12_345,
            failed: 12_345,
            busy: 123_456_789,
            asked: 12_345,
            behind: 12_345,
            waited: 123_456_789,
            longest: 123_456_789,
            ..Default::default()
        });
        let line = wide.line("").expect("a line");
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
        assert!(!a_minute().line("").expect("a line").contains("bus writer"), "absent while the writer did nothing");
    }

    /// The takes of the copies' lock that found it held have a row of their
    /// own, per frame, with those at a copy's first use apart; over two
    /// seconds the longest is the longer one; no row while none waited.
    #[test]
    fn the_copies_lock_waits_have_a_row() {
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        minute.add_owned([1, 64, 0, 0, 0]);
        assert!(!minute.line("").expect("a line").contains("the copies' lock"), "no row while none waited");
        minute.add_sends_waits([30, 9_000_000, 2_500_000, 5, 4_000_000]);
        minute.add_sends_waits([20, 6_000_000, 1_000_000, 0, 0]);
        let line = minute.line("").expect("a line");
        assert!(
            line.contains(
                "\n  takes of the copies' lock (buffer objects', taken buffers') that found it held: 0.50 a frame, \
                 waited 0.150 ms, the longest 2.500 ms\n  \
                 of them at a copy's first use, the buffer table's write lock held meanwhile: 0.05, waited 0.040 ms"
            ),
            "{line}"
        );
        let mut wide = Minute::new();
        wide.add(1.0, 1.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        wide.add_sends_waits([123_456, 123_456_789_000, 123_456_789_000, 123_456, 123_456_789_000]);
        let line = wide.line("").expect("a line");
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
        // Each second's takes are fed in.
        let code = include_str!("copyshare.rs").replace("\r\n", "\n");
        let from = code.find("\nfn second_into(").expect("second_into");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert_eq!(body.matches("minute.add_sends_waits(crate::shadow::sends_waits_taken());").count(), 1, "{body}");
    }

    /// The GPU waits for the bus writer (`LEONIDA_BUSWRITE_GPU_WAIT`) have
    /// two rows of their own after the writer's: the waits put per frame on
    /// each host queue and those that found it there, how long after their
    /// waits it reached them and the longest (kept across seconds, not
    /// summed), its signals, takeovers and failed signals; absent while
    /// zero; within a line's length with wide figures.
    #[test]
    fn the_gpu_waits_for_the_bus_writer_have_rows_of_their_own() {
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        minute.add_bus(crate::buswrite::Counts { jobs: 100, ..Default::default() });
        assert!(!minute.line("").expect("a line").contains("GPU waits"), "absent while zero");
        minute.add_bus(crate::buswrite::Counts {
            placed_graphics: 40,
            placed_compute: 5,
            met: 300,
            signals: 30,
            signal_ns: 900_000,
            lag_ns: 2_000_000,
            lag_longest: 400_000,
            ..Default::default()
        });
        minute.add_bus(crate::buswrite::Counts { placed_graphics: 10, signals: 20, lag_ns: 1_000_000, lag_longest: 250_000, taken_over: 1, ..Default::default() });
        let line = minute.line("").expect("a line");
        assert!(
            line.contains(
                "\n  GPU waits for the bus writer (LEONIDA_BUSWRITE_GPU_WAIT): 0.55 a frame put on host queues (graphics 0.50, \
                 compute 0.05), 3.00 found it there\n  \
                 it reached them 0.030 ms a frame after they were put, the longest 0.400 ms; 0.5 signals (0.009 ms), \
                 1 taken over, 0 signals failed"
            ),
            "{line}"
        );
        let mut wide = Minute::new();
        wide.add(1.0, 1.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        wide.add_bus(crate::buswrite::Counts {
            placed_graphics: 123_456,
            placed_compute: 123_456,
            met: 123_456,
            signals: 123_456,
            signal_ns: 123_456_789_000,
            lag_ns: 123_456_789_000,
            lag_longest: 123_456_789_000,
            taken_over: 123_456,
            failed_signals: 123_456,
            ..Default::default()
        });
        let line = wide.line("").expect("a line");
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
    }

    /// Of two seconds' writer counts, the minute keeps the longer wait as
    /// the longest, not their sum.
    #[test]
    fn the_minute_keeps_the_longest_of_the_writers_waits() {
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        for longest in [1_250_000, 500_000] {
            minute.add_bus(crate::buswrite::Counts { asked: 9, behind: 1, waited: longest, longest, ..Default::default() });
        }
        let line = minute.line("").expect("the writer's figures are something to say");
        assert!(line.contains("the longest 1.250 ms"), "{line}");
    }

    #[test]
    fn uploads_written_in_place_alone_are_something_to_say() {
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        assert_eq!(minute.line(""), None);
        minute.add_owned([0, 0, 1, 64, 0]);
        minute.add_owned([0, 0, 1, 64, 0]);
        let line = minute
            .line("")
            .expect("an upload written in place is something to say");
        assert!(
            line.contains("buffer objects 0.0 (0.00 MB), taken buffers 0.0 (0.00 MB), 0.00 outside their mapping"),
            "two uploads of 64 bytes over 100 frames: {line}"
        );
        minute.add_owned([0, 0, 198, 1_999_872, 0]);
        let line = minute.line("").expect("a line");
        assert!(
            line.contains("taken buffers 2.0 (0.02 MB)"),
            "summed: {line}"
        );
    }

    /// The form of `leonida_core::logging`: a subject and a colon, then
    /// lines indented two spaces, none much past 200 characters.
    #[test]
    fn the_minute_line_has_the_logs_form() {
        // The state as the game says it, both switches asked: the real
        // words, then the same words with the figures of a long session (2.5
        // million copies made, six digits of each refusal, the cap reached
        // and its heaps at their limit).
        let now = in_place_state_of(true, true);
        assert_eq!(now.lines().count(), 4, "two lines a switch: {now}");
        let long = crate::cardwrite::Tally::of(
            2_500_000,
            99_999 << 20,
            [123_456; crate::cardwrite::REFUSALS],
        );
        let alive = host_copies_alive(1 << 30, 1 << 30, (2 << 30) + (64 << 20));
        let mut state: Vec<String> = now.lines().map(str::to_owned).collect();
        state.extend(state_lines("the fed heap", "", &long));
        state.extend(state_lines("host copies", &alive, &long));
        let line = a_minute().line(&state.join("\n")).expect("a line");
        assert!(
            line.contains("2500000 made (99999 MiB)")
                && line.contains("123456 refused by the host"),
            "{line}"
        );
        let mut lines = line.split('\n');
        assert!(
            lines
                .next()
                .is_some_and(|first| first.starts_with("copy queue: ")),
            "{line}"
        );
        for (at, part) in line.split('\n').enumerate() {
            assert!(
                part.len() <= 200,
                "line {at} is {} characters: {part}",
                part.len()
            );
            assert_eq!(
                part.starts_with("  ") && !part.starts_with("   "),
                at > 0,
                "line {at}: {part}"
            );
        }
        assert!(lines.count() >= 4, "{line}");
    }

    #[test]
    fn the_line_is_said_once_sixty_seconds_are_summed_and_the_sums_begin_anew() {
        let mut minute = Minute::new();
        let mut counts = [0; 2 * CLASSES + 2];
        counts[LISTS] = 50;
        for second in 1..=59 {
            minute.add(1.0, 100.0, &counts, 0, [0, 0], [[0; 2]; 4]);
            assert_eq!(minute.said(""), None, "after {second} s");
        }
        minute.add(1.0, 100.0, &counts, 0, [0, 0], [[0; 2]; 4]);
        let line = minute.said("").expect("the sixtieth second");
        assert!(
            line.starts_with("copy queue: over the last 60 s, per frame over 6000 frames\n"),
            "{line}"
        );
        assert!(line.contains("0.5 lists"), "{line}");
        assert_eq!(minute, Minute::new(), "the sums begin anew");
        // A minute with nothing to say is not kept either.
        minute.add(EVERY, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        assert_eq!(minute.said(""), None);
        assert_eq!(minute, Minute::new());
    }

    #[test]
    fn a_minute_with_no_frame_or_nothing_sent_says_nothing() {
        assert_eq!(Minute::new().line(""), None);
        let mut minute = Minute::new();
        minute.add(1.0, 100.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        assert_eq!(
            minute.line(""),
            None,
            "frames and no copy, no wait, no range"
        );
        minute.add_fed(fed6([1, 64, 2, 0, 0, 0]));
        assert!(
            minute.line("").is_some(),
            "a range taken is something to say"
        );
    }

    #[test]
    fn the_feeds_lock_time_keeps_what_is_under_a_microsecond() {
        let mut minute = Minute::new();
        minute.add(1.0, 1.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        // Two lock sections of 600 nanoseconds each, in one frame.
        minute.add_fed(fed6([1, 64, 600, 0, 0, 0]));
        minute.add_fed(fed6([1, 64, 600, 0, 0, 0]));
        let line = minute.line("").expect("a line");
        assert!(
            line.contains("the feed's lock held 1.2 microseconds"),
            "{line}"
        );
    }

    #[test]
    fn the_minute_line_leaves_the_in_place_state_out_when_there_is_none() {
        let mut minute = Minute::new();
        minute.add_fed(fed6([10, 640, 2, 0, 0, 0]));
        minute.add(1.0, 10.0, &[0; 2 * CLASSES + 2], 0, [0, 0], [[0; 2]; 4]);
        let line = minute.line("").expect("a line");
        assert!(!line.contains("in place since the start"), "{line}");
        // With nothing counted, the feed's new rows are said with zeros
        // (no division by no time, no share of no byte).
        assert!(
            line.contains(
                "\n  the feed's lock: announcements that waited for it 0.0 (0.000 ms), writes of ours among them 0.0 \
                 (0.000 ms); the enqueue's announcements 0.000 ms for 0.00 MB\n  \
                 writes in flight: sends to the copy queue and submissions that found one 0.00 of 0.0 (waited 0.000 \
                 ms); overlapping another in flight 0.00 (0.000 MB, LEONIDA_CARD_TIMES)\n  \
                 writes of 4096 bytes or more, timed: into upload memory outside the lock 0.00 MB at 0 MB/s; in place \
                 0.00 MB at 0 MB/s (0 % of the bytes written in place)\n  \
                 the enqueue's batches (LEONIDA_FED_INPLACE_HELPERS): shared with helper threads 0.00 (0.00 MB), \
                 written by their own thread 0.00 (0.00 MB)\n"
            ),
            "{line}"
        );
        assert!(
            line.contains("written in place: 0 of the ranges taken"),
            "{line}"
        );
        assert!(
            line.contains("buffer objects 0.0 (0.00 MB), taken buffers 0.0 (0.00 MB), 0.00 outside their mapping"),
            "{line}"
        );
    }

    #[test]
    fn the_in_place_state_is_said_only_for_a_switch_that_was_asked() {
        assert_eq!(in_place_state_of(false, false), "");
        let hostcopy = in_place_state_of(false, true);
        let lines: Vec<&str> = hostcopy.lines().collect();
        assert_eq!(lines.len(), 2, "{hostcopy}");
        assert!(
            lines[0].starts_with("in place since the start: host copies ")
                && lines[0].contains(" MiB alive (shared heaps of ")
                && lines[0].contains(" made (")
                && lines[0].ends_with(" MiB)"),
            "{hostcopy}"
        );
        assert!(
            lines[1].starts_with("host copies not made in place: 0 no card memory the CPU maps, ")
                || lines[1].starts_with("host copies not made in place: "),
            "{hostcopy}"
        );
        assert!(
            lines[1].ends_with(" refused by the host") && !hostcopy.contains("the fed heap"),
            "{hostcopy}"
        );
        let both = in_place_state_of(true, true);
        let lines: Vec<&str> = both.lines().collect();
        assert_eq!(lines.len(), 4, "{both}");
        assert!(
            lines[0].starts_with("in place since the start: the fed heap ")
                && lines[1].starts_with("the fed heap not made in place: ")
                && lines[2].starts_with("in place since the start: host copies ")
                && lines[3].starts_with("host copies not made in place: "),
            "{both}"
        );
        let state = in_place_state_of(true, false);
        assert!(!state.contains("host copies"), "{state}");
        assert!(
            state.starts_with("in place since the start: the fed heap ")
                && state.contains(" made ("),
            "{state}"
        );
        assert!(
            !state.contains(" alive"),
            "the fed heap has no count of bytes alive: {state}"
        );
    }
}
