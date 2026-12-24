//! What of a context and of a thread is, at a cut of the whole phase, not as it
//! was behind the phase's prologue: that is what a piece that begins there must be
//! given, and all of it.
//!
//! A piece is given the names (`super::names`), the draw state, the shared tables
//! and the viewport. Whether that is all is looked at here while the phase is
//! looked at whole: the context's bytes, the thread's own words and its elements
//! of the title's arrays with one for each thread are compared, eight bytes at a
//! time, and every place that differs and is none of these is said in the log
//! once, with the frames it differed in ([`says`]). Nothing is decided by it. Most
//! of what it finds is a context's bookkeeping: of its list, its memory, and what
//! was applied to the list last.

use std::sync::{Mutex, MutexGuard};

use super::steps::PIECES;

/// The part of a context that is looked at, in words of eight bytes, and of the
/// thread's block (from `tls+0x700` on: before it lie the runtime's own).
const CONTEXT: usize = super::names::CONTEXT_LEN / 8;
const THREAD_FROM: usize = 0x700;
const THREAD: usize = (0x1480 - THREAD_FROM) / 8;
const BOTH: usize = CONTEXT + THREAD;

/// A thread's element of one of the title's arrays: the array's place in the
/// title, the element's address, its bytes.
#[derive(Clone, Copy, Debug)]
pub(in crate::subrender) struct Element {
    pub(in crate::subrender) array: usize,
    pub(in crate::subrender) at: usize,
    pub(in crate::subrender) len: usize,
}

/// What is given already, or only says where the title has something: ranges of a
/// context.
const KNOWN: [(usize, usize); 6] = [
    // The names and the lengths beside them; the constants a context has of its own.
    (0x0040, 0x73F0),
    (0x7440, 0xDA40),
    // By name: the bytes behind constants and a view, for a flush when another takes the name.
    (0xDB40, 0x1_2180),
    // The draw state, as set and as applied; the shared tables.
    (0x1_2310, 0x1_2528),
    (0x3_2160, 0x3_2180),
    // The views a context has of its own.
    (0x3_21A0, 0x4_75A0),
];

struct Found {
    start: Vec<u64>,
    /// The arrays, one behind the other: their places, and how many words of each.
    arrays: Vec<(usize, usize)>,
    /// By cut: how often it was looked at, and how often each word differed.
    looked: [u32; PIECES],
    differs: [Vec<u16>; PIECES],
    said: bool,
}

impl Found {
    const fn new() -> Self {
        Self { start: Vec::new(), arrays: Vec::new(), looked: [0; PIECES], differs: [const { Vec::new() }; PIECES], said: false }
    }
}

static FOUND: [Mutex<Found>; 2] = [const { Mutex::new(Found::new()) }; 2];

fn found(phase: u8) -> MutexGuard<'static, Found> {
    FOUND[usize::from(phase)].lock().unwrap_or_else(|e| e.into_inner())
}

/// The words of `context`, of the thread's block at `thread` (0: none) and of its
/// `elements`.
///
/// # Safety
/// All are live (or a test's memory as long).
unsafe fn words(context: usize, thread: usize, elements: &[Element]) -> Vec<u64> {
    let mut out = Vec::with_capacity(BOTH);
    // (A thread's element of an array of the title's need not begin at a multiple of eight.)
    // SAFETY: by contract.
    let half = |at: usize| u64::from(unsafe { (at as *const u32).read_volatile() });
    let mut from = |at: usize, n: usize| out.extend((0..n).map(|i| half(at + i * 8) | half(at + i * 8 + 4) << 32));
    from(context, CONTEXT);
    if thread != 0 {
        from(thread + THREAD_FROM, THREAD);
    }
    for element in elements {
        from(element.at, element.len / 8);
    }
    out
}

/// The whole phase is behind its prologue, on this thread.
///
/// # Safety
/// As [`words`].
pub(super) unsafe fn start(phase: u8, context: usize, thread: usize, elements: &[Element]) {
    let mut found = found(phase);
    if !found.said {
        // SAFETY: by contract.
        found.start = unsafe { words(context, thread, elements) };
        found.arrays = elements.iter().map(|element| (element.array, element.len / 8)).collect();
    }
}

/// The whole phase is at `cut`.
///
/// # Safety
/// As [`words`].
pub(super) unsafe fn at_cut(phase: u8, cut: usize, context: usize, thread: usize, elements: &[Element]) {
    let mut found = found(phase);
    let found = &mut *found;
    if found.said || found.start.is_empty() {
        return;
    }
    // SAFETY: by contract.
    let now = unsafe { words(context, thread, elements) };
    if now.len() != found.start.len() {
        return;
    }
    found.looked[cut] += 1;
    let differs = &mut found.differs[cut];
    differs.resize(now.len(), 0);
    for ((n, now), start) in differs.iter_mut().zip(&now).zip(&found.start) {
        *n += u16::from(now != start);
    }
}

/// Where word `i` is, for the log: of what, and the byte in it.
fn place(arrays: &[(usize, usize)], i: usize) -> (String, usize) {
    if i < CONTEXT {
        return (String::new(), i * 8);
    }
    if i < BOTH {
        return ("tls".to_string(), (i - CONTEXT) * 8 + THREAD_FROM);
    }
    let mut i = i - BOTH;
    for &(array, n) in arrays {
        if i < n {
            return (format!("own[title+{array:#x}]"), i * 8);
        }
        i -= n;
    }
    ("?".to_string(), i)
}

/// The phase was looked at long enough: what was found, once.
pub(super) fn says(phase: u8) -> Option<String> {
    let mut found = found(phase);
    if found.said || found.looked.iter().all(|&n| n == 0) {
        return None;
    }
    found.said = true;
    found.start = Vec::new();
    let mut out = Vec::new();
    for cut in (1..PIECES).filter(|&cut| found.looked[cut] != 0) {
        let known = |i: usize| i < CONTEXT && KNOWN.iter().any(|&(from, to)| (from..to).contains(&(i * 8)));
        // Words side by side of one thing are one place.
        let mut places: Vec<(String, usize, usize, u16)> = Vec::new();
        for (i, &n) in found.differs[cut].iter().enumerate().filter(|&(i, &n)| n != 0 && !known(i)) {
            let (what, at) = place(&found.arrays, i);
            match places.last_mut() {
                Some((of, _, to, most)) if at == *to && *of == what => (*to, *most) = (at + 8, n.max(*most)),
                _ => places.push((what, at, at + 8, n)),
            }
        }
        let says = |(what, from, to, n): &(String, usize, usize, u16)| {
            let to = if to - from > 8 { format!("..{to:#x}") } else { String::new() };
            format!("{what}+{from:#x}{to} x{n}")
        };
        let said: Vec<String> = places.iter().take(120).map(says).collect();
        let more = places.len().saturating_sub(120);
        out.push(format!(
            "cut {cut}, {} frames: {}{}",
            found.looked[cut],
            if said.is_empty() { "nothing".to_string() } else { said.join(" ") },
            if more == 0 { String::new() } else { format!(" and {more} more") },
        ));
    }
    found.differs = [const { Vec::new() }; PIECES];
    Some(out.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_piece_is_not_given_is_said_once() {
        let _one = super::super::one_at_a_time();
        *found(1) = Found::new();
        let mut context = vec![0u64; CONTEXT];
        let mut thread = vec![0u64; 0x1480 / 8];
        let mut own = vec![0u64; 8];
        let (c, t, o) = (context.as_mut_ptr() as usize, thread.as_mut_ptr() as usize, own.as_mut_ptr() as usize);
        let elements = [Element { array: 0x100, at: o, len: 16 }, Element { array: 0x200, at: o + 16, len: 16 }];
        assert_eq!(says(1), None);
        for frame in 0..3u64 {
            // SAFETY: the test's own memory.
            unsafe {
                let put = |at: usize, value: u64| (at as *mut u64).write_volatile(value);
                start(1, c, t, &elements);
                // Given already.
                put(c + 0x48, frame + 1);
                put(c + 0x1_2368, frame + 9);
                // Not: two side by side, one in one frame of three, one of the thread's.
                put(c + 0x1_3000, frame + 7);
                put(c + 0x1_3008, frame + 7);
                put(c + 0x2_0000, u64::from(frame >= 1));
                put(t + 0x978, 100 + frame);
                // The last word of one array and the first of the next.
                put(o + 8, frame + 1);
                put(o + 16, frame + 1);
                at_cut(1, 1, c, t, &elements);
            }
        }
        assert_eq!(says(1).unwrap(), "cut 1, 3 frames: +0x13000..0x13010 x3 +0x20000 x1 tls+0x978 x3 own[title+0x100]+0x8 x3 own[title+0x200]+0x0 x3");
        assert_eq!(says(1), None);
        assert!(KNOWN.windows(2).all(|two| two[0].1 <= two[1].0) && KNOWN[5].1 <= CONTEXT * 8);
    }
}
