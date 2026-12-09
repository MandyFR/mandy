//! Table constant buffers filled when their list is closed
//! (`LEONIDA_FILL_AT_CLOSE=1`, or `check`; off by default).
//!
//! [`crate::host::HostList::constants`] records a fill step per table
//! constant buffer: at submission, the submitting thread copies the bytes
//! from title memory into the list's scratch memory. Some 11,000 of them a
//! frame land on that one thread. When the list is closed, by the thread
//! that recorded it, the steps are all known: those whose source lies whole
//! in memory the title reserved as GPU execute-read (the console's `0x8000`
//! label without a GPU write bit) are copied there and then, and their
//! steps become empty host steps that keep their places.
//!
//! The GPU does not write execute-read memory, so no flight or shader
//! changes those bytes between the close and the submission. What could is
//! the title itself, writing a constant after the close of the list that
//! binds it: `check` copies at the close the same way, keeps the bytes, and
//! compares them with the source at the submission; the `FILL_AT_CLOSE`
//! line says how many differed (expected 0).
//!
//! Which memory is execute-read is known by `leonida-hle`'s table of the
//! title's reservations (`memclass`), which registers [`register`] when the
//! switch is set. Until then, and for any other source, the fill stays a
//! step of the submission.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What `LEONIDA_FILL_AT_CLOSE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    On,
    Check,
}

fn parse(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some(v) if v.eq_ignore_ascii_case("check") => Mode::Check,
        _ => Mode::Off,
    }
}

/// `LEONIDA_FILL_AT_CLOSE`, read once.
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| parse(std::env::var("LEONIDA_FILL_AT_CLOSE").ok().as_deref()))
}

static EXECUTE_READ: OnceLock<fn(usize, usize) -> bool> = OnceLock::new();

/// `leonida-hle` hands the test of a range (start, bytes): whether it lies
/// whole in GPU execute-read memory. The first call counts.
pub fn register(test: fn(usize, usize) -> bool) {
    let _ = EXECUTE_READ.set(test);
}

/// Whether a table constant fill from `[src, src + len)` is done at the
/// close: the switch is set, the test is registered and says yes.
pub(crate) fn takes(src: usize, len: usize) -> bool {
    if mode() == Mode::Off || len == 0 {
        return false;
    }
    let taken = EXECUTE_READ.get().is_some_and(|test| test(src, len));
    let at = if taken { &STATS.taken } else { &STATS.left };
    at[0].fetch_add(1, Relaxed);
    at[1].fetch_add(len as u64, Relaxed);
    taken
}

/// Counts since the last line: (fills, bytes) done at a close and left to
/// the submission; closes that did any and their time; fills compared by the
/// check, those that differed and their differing bytes.
struct Stats {
    taken: [AtomicU64; 2],
    left: [AtomicU64; 2],
    closes: AtomicU64,
    close_us: AtomicU64,
    compared: AtomicU64,
    differed: AtomicU64,
    differed_bytes: AtomicU64,
}

static STATS: Stats = Stats {
    taken: [AtomicU64::new(0), AtomicU64::new(0)],
    left: [AtomicU64::new(0), AtomicU64::new(0)],
    closes: AtomicU64::new(0),
    close_us: AtomicU64::new(0),
    compared: AtomicU64::new(0),
    differed: AtomicU64::new(0),
    differed_bytes: AtomicU64::new(0),
};

/// A close did fills, in `us` microseconds.
pub(crate) fn closed(us: u64) {
    STATS.closes.fetch_add(1, Relaxed);
    STATS.close_us.fetch_add(us, Relaxed);
}

/// The check, at the submission: the bytes kept at the close (`then`)
/// against those of the source now (`now`), the source being `src`.
pub(crate) fn compare(src: usize, then: &[u8], now: &[u8]) {
    STATS.compared.fetch_add(1, Relaxed);
    let differ = then.iter().zip(now).filter(|(a, b)| a != b).count();
    if differ == 0 {
        return;
    }
    STATS.differed.fetch_add(1, Relaxed);
    STATS.differed_bytes.fetch_add(differ as u64, Relaxed);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 16 {
        let first = then.iter().zip(now).position(|(a, b)| a != b).unwrap_or(0);
        tracing::warn!(
            "FILL_AT_CLOSE check: {src:#x}+{:#x} changed between the close and the submission: {differ} bytes, \
             the first at +{first:#x} (16 of these are said)",
            then.len()
        );
    }
    say_now_and_then();
}

/// Says [`line`], at most every 10 s, from the submitting thread.
pub(crate) fn say_now_and_then() {
    static NEXT: AtomicU64 = AtomicU64::new(10);
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let next = NEXT.load(Relaxed);
    if now >= next
        && NEXT.compare_exchange(next, now + 10, Relaxed, Relaxed).is_ok()
        && let Some(text) = line()
    {
        tracing::info!("{text}");
    }
}

/// What was counted since the last line, taken; `None` if nothing was.
pub fn line() -> Option<String> {
    let take = |a: &AtomicU64| a.swap(0, Relaxed);
    let (taken, taken_bytes) = (take(&STATS.taken[0]), take(&STATS.taken[1]));
    let (left, left_bytes) = (take(&STATS.left[0]), take(&STATS.left[1]));
    let (closes, us) = (take(&STATS.closes), take(&STATS.close_us));
    let (compared, differed, differed_bytes) =
        (take(&STATS.compared), take(&STATS.differed), take(&STATS.differed_bytes));
    if taken + left == 0 {
        return None;
    }
    Some(format!(
        "FILL_AT_CLOSE: {taken} table constant fills at {closes} closes ({:.2} MB, {:.2} ms over the recording threads), \
         {left} left to the submission ({:.2} MB); check: {compared} compared, {differed} changed ({differed_bytes} bytes)",
        taken_bytes as f64 / 1e6,
        us as f64 / 1e3,
        left_bytes as f64 / 1e6,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_and_check_turn_it_on() {
        assert_eq!(parse(None), Mode::Off);
        assert_eq!(parse(Some("0")), Mode::Off);
        assert_eq!(parse(Some(" 1 ")), Mode::On);
        assert_eq!(parse(Some("Check")), Mode::Check);
        assert_eq!(parse(Some("on")), Mode::Off);
    }

    #[test]
    fn without_the_switch_no_fill_is_taken() {
        if mode() == Mode::Off {
            assert!(!takes(0x1000, 256));
        }
    }
}
