//! What a refresh of a host copy copies: which pages of title memory were
//! written since the copy last took them, and of those only the 4 KiB pieces the
//! kernel says were (`LEONIDA_DIRTY_4K`, `crate::watch::subpages`), with chunks
//! passed over where nothing was written ([`super::cold_skip`]). Taken over with
//! its tests (whose it is: `docs/credits.md`, GPL-3.0-or-later).
//!
//! The pieces of a page stand for all that was written of it since a copy took it
//! only where the copy took it no earlier than the write before (`prev_ask`): else
//! some of what it lacks was taken off the kernel's answer by another asking, and
//! the page is copied whole. So is one written in a way the kernel does not say
//! by pieces (guarded memory, our own writes).

use super::cold_skip;
use crate::watch::PAGE;

/// Ranges of title memory to copy, in order and apart.
pub(super) type CopyRuns = Vec<(usize, usize)>;

pub(super) struct StalePlan {
    pub(super) runs: CopyRuns,
    #[cfg(feature = "diagnostics")]
    pub(super) why: Vec<(usize, usize, bool)>,
    pub(super) walked: usize,
    pub(super) passed: usize,
}

#[derive(Clone, Copy)]
enum PiecePage {
    Clean,
    Whole,
    Sub(u16),
}

fn push_contiguous_run(runs: &mut CopyRuns, a: usize, b: usize) {
    if a >= b {
        return;
    }
    if let Some(last) = runs.last_mut()
        && a <= last.1
    {
        last.1 = last.1.max(b);
    } else {
        runs.push((a, b));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_stale_spans(
    start: usize,
    len: usize,
    copied: &mut [u64],
    verified: Option<&mut Vec<u64>>,
    from: usize,
    to: usize,
    now: u64,
    written: &[(usize, u64)],
    subs: &[(usize, u64, u64, u16)],
    marks: Option<&[(usize, u64)]>,
) -> StalePlan {
    const KERNEL_PAGE: usize = 4096;
    const SUB_PAGES: usize = PAGE / KERNEL_PAGE;
    let base = start / PAGE;
    let end = start + len;
    let pages = base..base + copied.len();
    let mut chunks = marks
        .zip(verified)
        .map(|(marks, v)| cold_skip::Chunks::new(v, pages, marks));
    let mut writes = written.iter().peekable();
    let mut sub_iter = subs.iter().peekable();
    let (mut runs, mut run) = (CopyRuns::new(), None::<usize>);
    #[cfg(feature = "diagnostics")]
    let mut why = Vec::new();
    let (mut walked, mut passed) = (0usize, 0usize);
    let last = (to - 1) / PAGE;
    for span in cold_skip::spans(from / PAGE, last) {
        if chunks.as_ref().is_some_and(|c| c.unchanged(&span)) {
            if let Some(first) = run.take() {
                push_contiguous_run(&mut runs, (first * PAGE).max(from), (span.start * PAGE).min(to));
            }
            passed += span.len();
            continue;
        }
        walked += span.len();
        let mut all_fresh = true;
        for page in span.clone() {
            while writes.peek().is_some_and(|w| w.0 < page) {
                writes.next();
            }
            let write = match writes.peek() {
                Some(&&(p, w)) if p == page => {
                    writes.next();
                    w
                }
                _ => 0,
            };
            while sub_iter.peek().is_some_and(|s| s.0 < page) {
                sub_iter.next();
            }
            let sub = sub_iter
                .peek()
                .filter(|s| s.0 == page && s.1 == write && write != 0)
                .map(|s| (s.2, s.3));
            let at = &mut copied[page - base];
            let taken = *at;
            if taken == 0 || write > taken {
                #[cfg(feature = "diagnostics")]
                {
                    let (x, y) = ((page * PAGE).max(from), ((page + 1) * PAGE).min(to));
                    why.push((x, y, taken == 0));
                }
                if (page * PAGE).max(start) >= from && ((page + 1) * PAGE).min(end) <= to {
                    *at = now;
                }
                all_fresh &= cold_skip::fresh(*at, write);
                if let Some((prev_ask, bits)) = sub
                    && taken != 0
                    && prev_ask <= taken
                    && bits != 0
                    && bits != u16::MAX
                {
                    if let Some(first) = run.take() {
                        push_contiguous_run(&mut runs, (first * PAGE).max(from), (page * PAGE).min(to));
                    }
                    let mut k = 0usize;
                    while k < SUB_PAGES {
                        if bits & (1 << k) == 0 {
                            k += 1;
                            continue;
                        }
                        let k_start = k;
                        while k < SUB_PAGES && (bits & (1 << k)) != 0 {
                            k += 1;
                        }
                        let sub_from = (page * PAGE + k_start * KERNEL_PAGE).max(from);
                        let sub_to = (page * PAGE + k * KERNEL_PAGE).min(to);
                        push_contiguous_run(&mut runs, sub_from, sub_to);
                    }
                } else {
                    run.get_or_insert(page);
                }
            } else {
                all_fresh &= cold_skip::fresh(*at, write);
                if let Some(first) = run.take() {
                    push_contiguous_run(&mut runs, (first * PAGE).max(from), (page * PAGE).min(to));
                }
            }
        }
        if let Some(chunks) = chunks.as_mut() {
            chunks.walked(&span, all_fresh);
        }
    }
    if let Some(first) = run {
        push_contiguous_run(&mut runs, (first * PAGE).max(from), ((last + 1) * PAGE).min(to));
    }
    StalePlan {
        runs,
        #[cfg(feature = "diagnostics")]
        why,
        walked,
        passed,
    }
}

pub(super) fn plan_stale_piece_spans(
    start: usize,
    len: usize,
    copied: &mut [u64],
    pieces: &[(usize, usize)],
    span: (usize, usize),
    now: u64,
    written: &[(usize, u64)],
    subs: &[(usize, u64, u64, u16)],
) -> (CopyRuns, Vec<(usize, usize, bool)>) {
    const KERNEL_PAGE: usize = 4096;
    const SUB_PAGES: usize = PAGE / KERNEL_PAGE;
    let base = start / PAGE;
    let end = start + len;
    let first = pieces[0].0 / PAGE;
    let last = (pieces[pieces.len() - 1].1 - 1) / PAGE;
    let mut writes = written.iter().skip_while(|&&(p, _)| p < first).peekable();
    let mut sub_iter = subs.iter().skip_while(|s| s.0 < first).peekable();
    let mut stale = Vec::with_capacity(last + 1 - first);
    for page in first..=last {
        let write = match writes.peek() {
            Some(&&(p, w)) if p == page => {
                writes.next();
                w
            }
            _ => 0,
        };
        while sub_iter.peek().is_some_and(|s| s.0 < page) {
            sub_iter.next();
        }
        let sub = sub_iter
            .peek()
            .filter(|s| s.0 == page && s.1 == write && write != 0)
            .map(|s| (s.2, s.3));
        let at = &mut copied[page - base];
        let taken = *at;
        if taken == 0 || write > taken {
            let entry = if let Some((prev_ask, bits)) = sub
                && taken != 0
                && prev_ask <= taken
                && bits != 0
                && bits != u16::MAX
            {
                PiecePage::Sub(bits)
            } else {
                PiecePage::Whole
            };
            stale.push((entry, taken == 0));
            if (page * PAGE).max(start) >= span.0 && ((page + 1) * PAGE).min(end) <= span.1 {
                *at = now;
            }
        } else {
            stale.push((PiecePage::Clean, false));
        }
    }
    let mut runs = CopyRuns::new();
    let mut why = Vec::new();
    for &(a, b) in pieces {
        let mut run: Option<usize> = None;
        let (lo, hi) = (a / PAGE, (b - 1) / PAGE);
        for page in lo..=hi {
            let (kind, first_copy) = stale[page - first];
            match kind {
                PiecePage::Clean => {
                    if let Some(r) = run.take() {
                        push_contiguous_run(&mut runs, (r * PAGE).max(a), (page * PAGE).min(b));
                    }
                }
                PiecePage::Whole => {
                    let (x, y) = ((page * PAGE).max(a), ((page + 1) * PAGE).min(b));
                    if cfg!(feature = "diagnostics") && x < y {
                        why.push((x, y, first_copy));
                    }
                    run.get_or_insert(page);
                }
                PiecePage::Sub(bits) => {
                    let (x, y) = ((page * PAGE).max(a), ((page + 1) * PAGE).min(b));
                    if cfg!(feature = "diagnostics") && x < y {
                        why.push((x, y, first_copy));
                    }
                    if let Some(r) = run.take() {
                        push_contiguous_run(&mut runs, (r * PAGE).max(a), (page * PAGE).min(b));
                    }
                    let mut k = 0usize;
                    while k < SUB_PAGES {
                        if bits & (1 << k) == 0 {
                            k += 1;
                            continue;
                        }
                        let k_start = k;
                        while k < SUB_PAGES && (bits & (1 << k)) != 0 {
                            k += 1;
                        }
                        let sub_from = (page * PAGE + k_start * KERNEL_PAGE).max(a);
                        let sub_to = (page * PAGE + k * KERNEL_PAGE).min(b);
                        push_contiguous_run(&mut runs, sub_from, sub_to);
                    }
                }
            }
        }
        if let Some(r) = run {
            push_contiguous_run(&mut runs, (r * PAGE).max(a), ((hi + 1) * PAGE).min(b));
        }
    }
    (runs, why)
}

#[cfg(test)]
mod tests {
    use super::cold_skip;
    use crate::watch::PAGE;

    #[test]
    fn plan_stale_spans_copies_only_contiguous_dirty_4k_runs_and_falls_back_safely() {
        const KERNEL_PAGE: usize = 4096;
        let base_page = 0x10_000usize;
        let start = base_page * PAGE;
        let len = 2 * PAGE;
        let mut copied = vec![0u64; 2];

        // First copy (taken == 0): must copy full range even if `subs` is present.
        let p0 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            10,
            &[(base_page, 10)],
            &[(base_page, 10, 0, 0x0002)],
            None,
        );
        assert_eq!(p0.runs.as_slice(), &[(start, start + len)]);
        assert_eq!(copied, vec![10, 10]);

        // Sparse dirty 4 KiB bits (1, 2 coalesced -> 8 KiB; 5 -> 4 KiB) with prev_ask <= taken.
        let mask0 = (1u16 << 1) | (1u16 << 2) | (1u16 << 5);
        let p1 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            20,
            &[(base_page, 20)],
            &[(base_page, 20, 5, mask0)],
            None,
        );
        assert_eq!(
            p1.runs.as_slice(),
            &[
                (start + KERNEL_PAGE, start + 3 * KERNEL_PAGE),
                (start + 5 * KERNEL_PAGE, start + 6 * KERNEL_PAGE),
            ]
        );
        assert_eq!(p1.runs.iter().map(|&(a, b)| b - a).sum::<usize>(), 3 * KERNEL_PAGE);

        // Trailing subpage 15 of page 0 + leading subpage 0 of page 1 merge cleanly across 64 KiB boundary.
        let p2 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            30,
            &[(base_page, 30), (base_page + 1, 30)],
            &[(base_page, 30, 15, 1u16 << 15), (base_page + 1, 30, 10, 1u16 << 0)],
            None,
        );
        assert_eq!(
            p2.runs.as_slice(),
            &[(start + 15 * KERNEL_PAGE, start + 17 * KERNEL_PAGE)]
        );

        // prev_ask > taken -> conservatively falls back to full 64 KiB page.
        let p3 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            40,
            &[(base_page, 40)],
            &[(base_page, 40, 35, 1u16 << 1)],
            None,
        );
        assert_eq!(p3.runs.as_slice(), &[(start, start + PAGE)]);

        // Promoted u16::MAX (e.g. guard/manual write) -> conservatively copies full 64 KiB page.
        let p4 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            50,
            &[(base_page, 50)],
            &[(base_page, 50, 40, u16::MAX)],
            None,
        );
        assert_eq!(p4.runs.as_slice(), &[(start, start + PAGE)]);

        // Empty `subs` (guarded view / disabled 4k mode) -> conservatively copies full 64 KiB page.
        let p5 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            None,
            start,
            start + len,
            60,
            &[(base_page + 1, 60)],
            &[],
            None,
        );
        assert_eq!(p5.runs.as_slice(), &[(start + PAGE, start + 2 * PAGE)]);
    }

    #[test]
    fn plan_stale_piece_spans_copies_only_dirty_4k_runs_clipped_to_pieces() {
        const KERNEL_PAGE: usize = 4096;
        let base_page = 0x20_000usize;
        let start = base_page * PAGE;
        let len = 2 * PAGE;
        let mut copied = vec![10u64; 2];
        let pieces = [
            (start + 2 * KERNEL_PAGE, start + 7 * KERNEL_PAGE),
            (start + 12 * KERNEL_PAGE, start + 20 * KERNEL_PAGE),
        ];
        // Page 0 has dirty bits 0 (outside pieces), 3, 4 (inside piece 0), 12 (inside piece 1);
        // Page 1 has bit 1 (offset 17 * 4K inside piece 1).
        let (runs, _) = super::plan_stale_piece_spans(
            start,
            len,
            &mut copied,
            &pieces,
            (start, start + len),
            20,
            &[(base_page, 20), (base_page + 1, 20)],
            &[
                (base_page, 20, 10, (1u16 << 0) | (1u16 << 3) | (1u16 << 4) | (1u16 << 12)),
                (base_page + 1, 20, 10, 1u16 << 1),
            ],
        );
        assert_eq!(
            runs.as_slice(),
            &[
                (start + 3 * KERNEL_PAGE, start + 5 * KERNEL_PAGE),
                (start + 12 * KERNEL_PAGE, start + 13 * KERNEL_PAGE),
                (start + 17 * KERNEL_PAGE, start + 18 * KERNEL_PAGE),
            ]
        );

        // Conservative 0xFFFF promotion copies exact piece-clipped whole pages.
        let (fallback, _) = super::plan_stale_piece_spans(
            start,
            len,
            &mut copied,
            &pieces,
            (start, start + len),
            30,
            &[(base_page, 30)],
            &[(base_page, 30, 20, u16::MAX)],
        );
        assert_eq!(
            fallback.as_slice(),
            &[
                (start + 2 * KERNEL_PAGE, start + 7 * KERNEL_PAGE),
                (start + 12 * KERNEL_PAGE, start + PAGE),
            ]
        );
    }

    #[test]
    fn cold_skip_skips_untouched_2mib_chunks_and_catches_new_writes() {
        let base_page = 0x40_000usize; // chunk-aligned (divisible by 32)
        let chunk_pages = cold_skip::CHUNK_PAGES;
        assert_eq!(base_page % chunk_pages, 0);
        let pages = 2 * chunk_pages; // 4 MiB = 2 chunks
        let start = base_page * PAGE;
        let len = pages * PAGE;
        let mut copied = vec![0u64; pages];
        let mut verified = vec![0u64; 2];

        let mut journal = cold_skip::Written::new();
        journal.insert(base_page + 3, 10);

        let mut written = Vec::new();
        let mut marks = Vec::new();
        journal.extend_noted(base_page, base_page + pages, Some(&mut marks), &mut written);

        // First walk: copied == 0 everywhere, so both chunks are walked (64 pages) and stamped fresh.
        let p1 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            Some(&mut verified),
            start,
            start + len,
            10,
            &written,
            &[],
            Some(&marks),
        );
        assert_eq!(p1.runs.as_slice(), &[(start, start + len)]);
        assert_eq!(p1.walked, 64);
        assert_eq!(p1.passed, 0);

        // Second walk with unchanged journal marks: both 2 MiB chunks are skipped in O(1).
        written.clear();
        marks.clear();
        journal.extend_noted(base_page, base_page + pages, Some(&mut marks), &mut written);
        let p2 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            Some(&mut verified),
            start,
            start + len,
            11,
            &written,
            &[],
            Some(&marks),
        );
        assert!(p2.runs.is_empty());
        assert_eq!(p2.walked, 0);
        assert_eq!(p2.passed, 64);

        // Write a page inside chunk 1: chunk 0 is skipped (32 pages passed) while chunk 1 catches the write.
        let dirty_page = base_page + chunk_pages + 5;
        journal.insert(dirty_page, 12);
        written.clear();
        marks.clear();
        journal.extend_noted(base_page, base_page + pages, Some(&mut marks), &mut written);
        let p3 = super::plan_stale_spans(
            start,
            len,
            &mut copied,
            Some(&mut verified),
            start,
            start + len,
            12,
            &written,
            &[],
            Some(&marks),
        );
        assert_eq!(p3.passed, 32);
        assert_eq!(p3.walked, 32);
        assert_eq!(p3.runs.as_slice(), &[(dirty_page * PAGE, (dirty_page + 1) * PAGE)]);
    }
}
