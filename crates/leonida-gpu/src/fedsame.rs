//! How much of what the fed graphics heap takes at the title's
//! announcements the card buffer already held (`LEONIDA_FED_SAME=1`, a
//! measurement: it reads each announced range twice more, under the feed's
//! lock, and keeps a copy of the heap in the PC's memory).
//!
//! The copy holds each range as it was at its last announcement. A range is
//! held against it by blocks of 64 bytes: those that differ, those alike,
//! and of these the ones ahead of the first and behind the last that
//! differs, which a shorter copy alone would leave out. Blocks of a page
//! never announced before are counted apart. Alike says what the CPU
//! wrote: where the card writes a range too, its buffer may hold other bytes.
//! Of the alike ones, those whose announcement before had not been sent yet
//! are told as well: these go up twice in one send whatever the card does.
//! And what copies cut at alike stretches would come to is counted, for
//! stretches of at least each of [`CUTS`] bytes: their number and bytes.

use std::collections::BTreeMap;
use std::sync::Mutex;

pub(crate) const BLOCK: usize = 64;
const PAGE: usize = 4096;
/// A send of at least this many bytes is counted as a heavy one.
const HEAVY: u64 = 8 << 20;
/// The alike stretches inside a range that a cut would leave out.
const CUTS: [u64; 3] = [256, 1024, 4096];

/// Bytes: all, alike, of these at the ends, of pages not known, alike to
/// what was not sent yet; per [`CUTS`], copies and their bytes; ranges; of
/// the alike ones at the ends, those from the lower one (a range alike
/// throughout is counted there); and of the alike ones, those of pages the
/// card declared it writes since the page's last announcement.
type Tally = [u64; 14];
/// Ranges of at least so many bytes are told by their length.
const WIDE: usize = 8192;

struct Same {
    /// Where the heap begins in title memory.
    start: usize,
    bytes: Vec<u8>,
    known: Vec<bool>,
    /// Per block, the send its last announcement was to go with.
    with: Vec<u32>,
    send: u32,
    /// Per block, the send to go with the last announcement of any of it.
    touched: Vec<u32>,
    /// The long ranges by length, for one in so many ([`read_every`]).
    long: BTreeMap<usize, u64>,
    /// Per page: shaders of a list recorded since its last announcement may
    /// write it.
    card: Vec<bool>,
    /// By length, the ranges of [`WIDE`] bytes and more: how many, alike,
    /// left out by cuts at the last of [`CUTS`], copies these leave, ranges
    /// left out whole, alike where the card may write, and where the last
    /// one began.
    wide: BTreeMap<usize, [u64; 7]>,
    /// What the card declared it writes, by the line that did, offset and
    /// length: how often.
    writes: BTreeMap<(u32, usize, usize), u64>,
    now: Vec<u8>,
    by_event: Vec<Tally>,
    unread: u64,
    /// Sends, their bytes, heavy sends, their bytes, the longest send.
    sends: [u64; 5],
}

static SAME: Mutex<Option<Same>> = Mutex::new(None);

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_FED_SAME").is_ok_and(|v| v == "1"))
}

/// `now` held against `was`, both from offset `at` of the heap, whose pages
/// are `known` and whose blocks were announced for the sends `with`, the
/// next one being `send`; the card may write the pages `card`. Blocks are cut
/// at multiples of [`BLOCK`] of the heap.
fn held(at: usize, was: &[u8], now: &[u8], (known, card): (&[bool], &[bool]), (with, send): (&[u32], u32)) -> Tally {
    let mut tally = [0; 14];
    (tally[0], tally[11]) = (now.len() as u64, 1);
    // Alike since the last block that differs, or since the range began.
    let (mut run, mut differed) = (0, false);
    let mut i = 0;
    while i < now.len() {
        let end = (i + BLOCK - (at + i) % BLOCK).min(now.len());
        let len = (end - i) as u64;
        let (known, card) = (known[(at + i) / PAGE], card[(at + i) / PAGE]);
        if known && was[i..end] == now[i..end] {
            tally[1] += len;
            run += len;
            tally[13] += u64::from(card) * len;
            if with[(at + i) / BLOCK] == send {
                tally[4] += len;
            }
        } else {
            if !known {
                tally[3] += len;
            }
            if !differed {
                tally[2] += run;
                tally[12] = run;
            }
            for (k, cut) in CUTS.into_iter().enumerate() {
                // A copy begins here, or the one before reaches over the
                // alike stretch.
                if !differed || run >= cut {
                    tally[5 + 2 * k] += 1;
                } else {
                    tally[6 + 2 * k] += run;
                }
                tally[6 + 2 * k] += len;
            }
            (run, differed) = (0, true);
        }
        i = end;
    }
    tally[2] += run;
    if !differed {
        tally[12] = run;
    }
    tally
}

impl Same {
    fn new(start: usize, stop: usize) -> Same {
        let len = stop - start;
        Same {
            start,
            bytes: vec![0; len],
            known: vec![false; len.div_ceil(PAGE)],
            with: vec![0; len.div_ceil(BLOCK)],
            send: 1,
            touched: vec![0; len.div_ceil(BLOCK)],
            long: BTreeMap::new(),
            card: vec![false; len.div_ceil(PAGE)],
            wide: BTreeMap::new(),
            writes: BTreeMap::new(),
            now: Vec::new(),
            by_event: Vec::new(),
            unread: 0,
            sends: [0; 5],
        }
    }

    /// The bytes `now` of the heap from offset `at` were announced as `event`.
    fn note(&mut self, at: usize, now: &[u8], event: usize) {
        let end = at + now.len();
        let tally = held(at, &self.bytes[at..end], now, (&self.known, &self.card), (&self.with, self.send));
        if now.len() >= WIDE {
            let [.., copies, bytes, _, _, card] = tally;
            let sum = self.wide.entry(now.len()).or_default();
            let left_out = tally[0] - bytes;
            for (sum, n) in sum.iter_mut().zip([1, tally[1], left_out, copies, u64::from(copies == 0), card]) {
                *sum += n;
            }
            sum[6] = at as u64;
        }
        if self.by_event.len() <= event {
            self.by_event.resize(event + 1, [0; 14]);
        }
        self.by_event[event].iter_mut().zip(tally).for_each(|(sum, n)| *sum += n);
        if let Some(every) = read_every(now.len()) {
            let nth = self.long.entry(now.len()).or_default();
            *nth += 1;
            if nth.is_multiple_of(every) {
                let sent = (at..end).step_by(BLOCK).map(|b| self.sent(b, (b + BLOCK).min(end))).collect();
                crate::fedback::ask(crate::fedback::Ask { at, was: self.bytes[at..end].to_vec(), now: now.to_vec(), sent });
            }
        }
        self.bytes[at..end].copy_from_slice(now);
        self.touched[at / BLOCK..end.div_ceil(BLOCK)].fill(self.send);
        // (A block announced in part is not the send's: some of its bytes went
        // with one before.)
        let whole = at.div_ceil(BLOCK)..(end / BLOCK).max(at.div_ceil(BLOCK));
        self.with[whole].fill(self.send);
        // (Known where the whole page was announced at once, or was before.)
        for page in at.div_ceil(PAGE)..end / PAGE {
            self.known[page] = true;
            self.card[page] = false;
        }
    }
}

/// One range in how many of a length is read back from the card
/// (`crate::fedback`): of a mebibyte or more, and of a whole page of the
/// title's transient pool.
fn read_every(len: usize) -> Option<u64> {
    match len {
        0x10_0000.. => Some(1),
        0x2_0000 => Some(97),
        _ => None,
    }
}

impl Same {
    /// Whether the bytes `[from, to)` of the heap are known and none waits
    /// for the send to come.
    fn sent(&self, from: usize, to: usize) -> bool {
        self.known[from / PAGE..to.div_ceil(PAGE)].iter().all(|k| *k)
            && self.touched[from / BLOCK..to.div_ceil(BLOCK)].iter().all(|t| *t != self.send)
    }

    fn taken(&mut self) {
        self.send = self.send.wrapping_add(1).max(1);
    }

    /// Shaders may write title bytes `[from, to)`, as line `line` declared.
    fn declared(&mut self, from: usize, to: usize, line: u32) {
        let (from, to) = (from.max(self.start), to.min(self.start + self.bytes.len()));
        if from < to {
            let (at, end) = (from - self.start, to - self.start);
            self.card[at / PAGE..end.div_ceil(PAGE)].fill(true);
            *self.writes.entry((line, at, end - at)).or_default() += 1;
        }
    }

    /// Bytes `[at, end)` of the heap went up and could not be read here:
    /// what the pages they lie in hold is not known any more.
    fn lost(&mut self, at: usize, end: usize) {
        self.unread += (end - at) as u64;
        self.known[at / PAGE..end.div_ceil(PAGE)].fill(false);
    }
}

/// Title bytes `[from, to)` of the fed heap `[start, stop)` are about to go
/// up, announced as `event`. Under the feed's lock.
pub(crate) fn announced(start: usize, stop: usize, from: usize, to: usize, event: usize) {
    if !on() {
        return;
    }
    let mut same = SAME.lock().unwrap_or_else(|e| e.into_inner());
    let same = same.get_or_insert_with(|| Same::new(start, stop));
    if same.start != start || to - start > same.bytes.len() {
        same.unread += (to - from) as u64;
        return;
    }
    let mut now = std::mem::take(&mut same.now);
    now.resize(to - from, 0);
    if crate::safecopy::copy_known(from as *const u8, now.as_mut_ptr(), to - from) {
        same.note(from - start, &now, event);
    } else {
        same.lost(from - start, to - start);
    }
    same.now = now;
}

/// The heap's whole range went up as it is now ([`crate::heapfeed::fill`]).
pub(crate) fn filled(start: usize, stop: usize) {
    if !on() {
        return;
    }
    let mut made = Same::new(start, stop);
    if crate::safecopy::copy_known(start as *const u8, made.bytes.as_mut_ptr(), stop - start) {
        made.known.fill(true);
    }
    *SAME.lock().unwrap_or_else(|e| e.into_inner()) = Some(made);
}

/// A list declares that its shaders may write title bytes
/// `[address, address + len)`.
#[track_caller]
pub(crate) fn declared(address: u64, len: u64) {
    if let Some(same) = on().then(|| SAME.lock().unwrap_or_else(|e| e.into_inner())).as_mut().and_then(|s| s.as_mut()) {
        same.declared(address as usize, address.saturating_add(len) as usize, std::panic::Location::caller().line());
    }
}

/// The copies queued so far were taken for a send, under the lock their
/// ranges are announced under: what is announced from here on goes with the
/// next one.
pub(crate) fn taken() {
    if let Some(same) = on().then(|| SAME.lock().unwrap_or_else(|e| e.into_inner())).as_mut().and_then(|s| s.as_mut()) {
        same.taken();
        crate::fedback::taken();
    }
}

/// A send of `bytes` of the feed's copies went to the copy queue.
pub(crate) fn sent(bytes: u64) {
    if let Some(same) = on().then(|| SAME.lock().unwrap_or_else(|e| e.into_inner())).as_mut().and_then(|s| s.as_mut()) {
        let s = &mut same.sends;
        (s[0], s[1], s[4]) = (s[0] + 1, s[1] + bytes, s[4].max(bytes));
        if bytes >= HEAVY {
            (s[2], s[3]) = (s[2] + 1, s[3] + bytes);
        }
    }
}

/// The report over `frames` frames, the events named by `names`, and the
/// sums begin anew.
pub(crate) fn line(frames: f64, names: &[&str]) {
    if !on() {
        return;
    }
    if let Some(same) = SAME.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        tracing::info!("{}", said(same, frames, names));
        tracing::info!("{}", wide_said(same, frames));
        crate::fedback::line();
    }
}

/// The longest sums of [`Same::wide`] and the most frequent of
/// [`Same::writes`], which begin anew.
fn wide_said(same: &mut Same, frames: f64) -> String {
    let mb = |n: u64| n as f64 / 1e6 / frames;
    let all = std::mem::take(&mut same.wide);
    let sum = |k: usize| all.values().map(|v| v[k]).sum::<u64>();
    let bytes: u64 = all.iter().map(|(len, v)| *len as u64 * v[0]).sum();
    let mut wide: Vec<_> = all.iter().collect();
    wide.sort_by_key(|(len, v)| std::cmp::Reverse(**len as u64 * v[0]));
    let wide: Vec<String> = wide
        .iter()
        .take(8)
        .map(|(len, v)| {
            format!(
                "{len} bytes at {:#x}: {:.2} ({:.3}, {:.3}, {:.1}, {:.2}, {:.3})",
                v[6],
                v[0] as f64 / frames,
                mb(v[1]),
                mb(v[2]),
                v[3] as f64 / frames,
                v[4] as f64 / frames,
                mb(v[5]),
            )
        })
        .collect();
    let mut writes: Vec<_> = std::mem::take(&mut same.writes).into_iter().collect();
    let declared: u64 = writes.iter().map(|w| w.1).sum();
    writes.sort_by_key(|w| std::cmp::Reverse(w.1));
    let writes: Vec<String> =
        writes.iter().take(8).map(|((line, at, len), n)| format!("line {line} {len} bytes at {at:#x}: {:.2}", *n as f64 / frames)).collect();
    format!(
        "the fed graphics heap's ranges of 8 KiB or more (LEONIDA_FED_SAME), per frame: {:.2} of {:.3} MB, alike {:.3}, cut out at 4 KiB \
         {:.3} leaving {:.1} copies, {:.2} left out whole, alike where the card may write {:.3}; the largest sums, by length: times (these): {}; \
         writes the card declared {:.2}, the most frequent: {}",
        sum(0) as f64 / frames,
        mb(bytes),
        mb(sum(1)),
        mb(sum(2)),
        sum(3) as f64 / frames,
        sum(4) as f64 / frames,
        mb(sum(5)),
        wide.join(", "),
        declared as f64 / frames,
        writes.join(", "),
    )
}

fn said(same: &mut Same, frames: f64, names: &[&str]) -> String {
    let mb = |n: u64| n as f64 / 1e6 / frames;
    let events: Vec<String> = std::mem::take(&mut same.by_event)
        .into_iter()
        .enumerate()
        .filter(|(_, t)| t[0] != 0)
        .map(|(k, t)| {
            let name = names.get(k).copied().unwrap_or("other");
            let n = |v: u64| v as f64 / frames;
            format!(
                "{name} {:.3} ({:.3}, {:.3}, {:.3}) [{:.3} from the lower end, {:.3} not sent yet; in {:.1} copies; cut {:.1} of {:.3}, {:.1} of {:.3}, {:.1} of {:.3}]",
                mb(t[0]),
                mb(t[1]),
                mb(t[2]),
                mb(t[3]),
                mb(t[12]),
                mb(t[4]),
                n(t[11]),
                n(t[5]),
                mb(t[6]),
                n(t[7]),
                mb(t[8]),
                n(t[9]),
                mb(t[10]),
            )
        })
        .collect();
    let s = std::mem::take(&mut same.sends);
    format!(
        "the fed graphics heap's bytes already up (LEONIDA_FED_SAME), MB per frame over {frames:.0} frames, by announcement: \
         all (alike, of these at the ends, not known before): {}; not read {:.3}; sends {:.2} of {:.3}, of them of 8 MiB \
         or more {:.2} of {:.3}, the longest {:.3} MB",
        events.join(", "),
        mb(std::mem::take(&mut same.unread)),
        s[0] as f64 / frames,
        mb(s[1]),
        s[2] as f64 / frames,
        mb(s[3]),
        s[4] as f64 / 1e6,
    )
}

#[cfg(test)]
mod tests {
    use super::{BLOCK, PAGE, Same, Tally, held, said, wide_said};

    /// The bytes alone: all, alike, at the ends, not known.
    fn bytes(at: usize, was: &[u8], now: &[u8], known: &[bool]) -> [u64; 4] {
        let with = vec![0; (at + now.len()).div_ceil(BLOCK)];
        held(at, was, now, (known, &[false; 8]), (&with, 1))[..4].try_into().unwrap()
    }

    #[test]
    fn a_range_is_held_by_blocks_and_its_ends_apart() {
        let was = vec![0u8; 640];
        let mut now = was.clone();
        assert_eq!(bytes(0, &was, &now, &[true]), [640, 640, 640, 0], "all alike");
        now[130] = 1;
        now[320] = 1;
        // Blocks 2 and 5 differ: two ahead, four behind, two between.
        assert_eq!(bytes(0, &was, &now, &[true]), [640, 512, 384, 0]);
        // Cut at the heap's blocks: 32 bytes, then whole ones.
        let mut now = vec![0u8; 160];
        now[32] = 1;
        assert_eq!(bytes(32, &was[..160], &now, &[true]), [160, 96, 96, 0]);
        let mut now = vec![0u8; 40];
        now[0] = 1;
        assert_eq!(bytes(32, &was[..40], &now, &[true]), [40, 8, 8, 0]);
    }

    #[test]
    fn a_page_not_known_is_neither_alike_nor_an_end() {
        let was = vec![0u8; 3 * PAGE];
        let page = PAGE as u64;
        assert_eq!(bytes(0, &was, &was, &[true, false, true]), [3 * page, 2 * page, 2 * page, page]);
    }

    /// Copies cut at alike stretches of 256, 1024 and 4096 bytes and more:
    /// their number and bytes, the ends left out of all.
    #[test]
    fn the_cuts_count_copies_and_bytes() {
        let was = vec![0u8; 3 * PAGE];
        let mut now = was.clone();
        // Blocks 1, 5 (192 alike between), 10 (256), 27 (1024), 92 (4096).
        for block in [1, 5, 10, 27, 92] {
            now[block * BLOCK] = 1;
        }
        let tally = held(0, &was, &now, (&[true; 3], &[false, true, false]), (&[0; 192], 1));
        assert_eq!(tally[13], PAGE as u64 - 64, "alike of the page the card may write");
        assert_eq!(tally[5..11], [4, 320 + 192, 3, 320 + 448, 2, 320 + 448 + 1024]);
        // Nothing differs: no copy at all.
        assert_eq!(held(0, &was, &was, (&[true; 3], &[false; 3]), (&[0; 192], 1))[5..], [0, 0, 0, 0, 0, 0, 1, 3 * PAGE as u64, 0]);
        assert_eq!(tally[12], 64, "ahead of block 1");
    }

    #[test]
    fn an_announcement_is_held_against_the_one_before() {
        let mut same = Same::new(0x10000, 0x10000 + 4 * PAGE);
        let one = vec![1u8; 2 * PAGE];
        same.note(PAGE, &one, 2);
        let mut two = one.clone();
        two[0] = 2;
        same.note(PAGE, &two, 2);
        same.note(PAGE, &two, 0);
        // Half a page never announced whole stays not known.
        same.note(3 * PAGE, &one[..64], 0);
        same.note(3 * PAGE, &one[..64], 0);
        let p = PAGE as u64;
        let bytes: Vec<&[u64]> = same.by_event.iter().map(|t| &t[..4]).collect();
        assert_eq!(bytes, [&[2 * p + 128, 2 * p, 2 * p, 128][..], &[0; 4], &[4 * p, 2 * p - 64, 2 * p - 64, 2 * p]]);
        assert_eq!((same.by_event[0][11], same.by_event[2][11]), (3, 2), "ranges");
        same.lost(2 * PAGE + 8, 2 * PAGE + 16);
        assert_eq!((&same.known[..], same.unread), (&[false, true, false, false][..], 8), "the page lost alone");
        same.unread = 0;
        let mut one: Tally = [8_000_000, 6_000_000, 4_000_000, 2_000_000, 1_000_000, 4, 500_000, 6, 1_500_000, 8, 2_500_000, 10, 1_200_000, 0];
        same.by_event = vec![one, [0; 14], [0; 14]];
        one = [0; 14];
        one[0] = 2_000_000;
        same.by_event[2] = one;
        same.sends = [4, 6_000_000, 2, 4_000_000, 3_000_000];
        let line = said(&mut same, 2.0, &["a", "b", "c"]);
        assert!(
            line.contains(
                "a 4.000 (3.000, 2.000, 1.000) [0.600 from the lower end, 0.500 not sent yet; in 5.0 copies; cut 2.0 of 0.250, 3.0 of 0.750, 4.0 of 1.250], \
                 c 1.000 (0.000, 0.000, 0.000) ["
            ),
            "{line}"
        );
        assert!(line.contains("sends 2.00 of 3.000, of them of 8 MiB or more 1.00 of 2.000, the longest 3.000 MB"), "{line}");
        assert!(same.by_event.is_empty() && same.sends == [0; 5], "begun anew");
    }

    /// The wide ranges by length, and what the card declared: a page is the
    /// card's from its declaration to its next announcement whole.
    #[test]
    fn the_wide_ranges_and_the_cards_writes_are_told() {
        let mut same = Same::new(0x10000, 0x10000 + 4 * PAGE);
        let mut one = vec![1u8; 3 * PAGE];
        same.note(0, &one, 0);
        same.declared(0xF000, 0x10001, 9);
        same.declared(0x10000 + PAGE + 5, 0x10000 + PAGE + 6, 7);
        same.declared(0x10000 + PAGE + 5, 0x10000 + PAGE + 6, 7);
        same.declared(0x10000 + 4 * PAGE, 0x90000, 9);
        assert_eq!(same.card, [true, true, false, false]);
        assert_eq!(same.writes.len(), 2, "outside the heap: none");
        same.wide.clear();
        same.note(0, &one, 0);
        assert_eq!(same.card, [false; 4], "announced whole");
        one[0] = 2;
        one[3 * PAGE - 1] = 2;
        same.note(0, &one, 0);
        same.note(0, &one, 0);
        same.note(PAGE, &one[..64], 0);
        let p = PAGE as u64;
        assert_eq!(same.wide, [(3 * PAGE, [3, 9 * p - 128, 9 * p - 128, 2, 2, 2 * p, 0])].into());
        same.wide = [(9000, [2000, 8_000_000, 6_000_000, 4, 1, 1_000_000, 0x40]), (20_000, [1, 0, 0, 1, 0, 0, 0])].into();
        let line = wide_said(&mut same, 2.0);
        assert!(line.contains("per frame: 1000.50 of 9.010 MB, alike 4.000, cut out at 4 KiB 3.000 leaving 2.5 copies, 0.50 left out whole, alike where the card may write 0.500;"), "{line}");
        assert!(line.contains("9000 bytes at 0x40: 1000.00 (4.000, 3.000, 2.0, 0.50, 0.500), 20000 bytes at 0x0: 0.50 "), "{line}");
        assert!(line.contains("writes the card declared 1.50, the most frequent: line 7 1 bytes at 0x1005: 1.00, line 9 1 bytes at 0x0: 0.50"), "{line}");
        assert!(same.wide.is_empty() && same.writes.is_empty(), "begun anew");
    }

    /// Blocks of which anything waits for the send to come, or of a page
    /// not known, are not held against the card.
    #[test]
    fn a_block_is_sent_when_none_of_it_waits() {
        let mut same = Same::new(0, 2 * PAGE);
        same.note(0, &[1; PAGE], 0);
        assert!(!same.sent(0, 64), "waits");
        same.taken();
        assert!(same.sent(0, PAGE) && !same.sent(PAGE - 64, PAGE + 1), "not known beyond");
        same.note(100, &[2; 4], 0);
        assert!(same.sent(0, 64) && !same.sent(64, 128) && !same.sent(32, 96) && same.sent(128, 192));
        assert_eq!([0x1_FFFF, 0x2_0000, 0x2_0001, 0xF_FFFF, 0x10_0000].map(super::read_every), [None, Some(97), None, None, Some(1)]);
    }

    /// Alike to an announcement that has not been sent yet, by whole blocks.
    #[test]
    fn what_was_not_sent_yet_is_told_apart() {
        let mut same = Same::new(0, PAGE);
        let one = vec![1u8; PAGE];
        same.note(0, &one, 0);
        assert_eq!(same.by_event[0][4], 0, "the first");
        same.note(0, &one, 0);
        assert_eq!(same.by_event[0][4], PAGE as u64, "again before the send");
        same.taken();
        same.note(32, &one[..160], 0);
        assert_eq!(same.by_event[0][4], PAGE as u64, "sent since");
        // Of 32..192 the blocks at 64 and 128 were announced whole.
        same.note(0, &one[..192], 0);
        assert_eq!(same.by_event[0][4], PAGE as u64 + 128);
    }
}
