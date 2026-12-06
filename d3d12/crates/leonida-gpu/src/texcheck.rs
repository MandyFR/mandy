//! Phase 0 of texture events (`LEONIDA_TEX_EVENTS=check`, off by default; no effect on the picture): how many bytes
//! of title texture memory the layer reads to find changes ([`crate::texture`]'s refresh) while the title's own
//! streaming says it changed nothing. Every second with a refresh, a line in the log: the bytes read, the title's
//! texture events in that second (`leonida_loader::mip_counts`, given by the front end through
//! [`set_title_counts`]), and the running total of bytes read in seconds without any event, the part a layer driven
//! by the title's events could skip (an upper bound: movies and the title's other CPU-written textures are not
//! streamed).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The switch, shared with `leonida_loader::mip_counts`.
pub const TEX_EVENTS_ENV: &str = "LEONIDA_TEX_EVENTS";

/// Reads the title's event counts (added, refused, released).
type Counts = fn() -> (u64, u64, u64);

static TITLE_COUNTS: OnceLock<Counts> = OnceLock::new();
/// Bytes read in the current second; the second's start (ms since [`started`]); the events at its start.
static BYTES: AtomicU64 = AtomicU64::new(0);
static SECOND_AT: AtomicU64 = AtomicU64::new(0);
static EVENTS_AT: AtomicU64 = AtomicU64::new(0);
/// Totals: bytes read, and bytes read in seconds without any title event.
static TOTAL: AtomicU64 = AtomicU64::new(0);
static QUIET: AtomicU64 = AtomicU64::new(0);

/// Whether [`TEX_EVENTS_ENV`]'s value asks for the check.
fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("check"))
}

/// Whether the check is on: asked, and the title's counts given (the loader's hooks placed).
pub fn on() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| asked(std::env::var(TEX_EVENTS_ENV).ok().as_deref())) && TITLE_COUNTS.get().is_some()
}

/// The front end gives the title's event counts once the loader's hooks are placed.
pub fn set_title_counts(counts: Counts) {
    let _ = TITLE_COUNTS.set(counts);
}

fn started() -> &'static std::time::Instant {
    static AT: OnceLock<std::time::Instant> = OnceLock::new();
    AT.get_or_init(std::time::Instant::now)
}

fn events() -> u64 {
    TITLE_COUNTS.get().map_or(0, |counts| {
        let (added, refused, released) = counts();
        added + refused + released
    })
}

/// A refresh read `bytes` of title memory.
pub(crate) fn refreshed(bytes: usize) {
    if bytes == 0 || !on() {
        return;
    }
    BYTES.fetch_add(bytes as u64, Relaxed);
    let now = started().elapsed().as_millis() as u64;
    let at = SECOND_AT.load(Relaxed);
    if now < at + 1000 || SECOND_AT.compare_exchange(at, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let read = BYTES.swap(0, Relaxed);
    let events = events();
    let new_events = events - EVENTS_AT.swap(events, Relaxed).min(events);
    let total = TOTAL.fetch_add(read, Relaxed) + read;
    let quiet = QUIET.fetch_add(quiet_part(read, new_events), Relaxed) + quiet_part(read, new_events);
    tracing::info!(
        "texture events (check): {} MB of texture memory read in the last second, {new_events} streaming events of \
         the title; {} of {} MB read so far fell in seconds without any event",
        read >> 20,
        quiet >> 20,
        total >> 20
    );
}

/// The bytes of a second that a layer driven by the title's events could have skipped.
fn quiet_part(read: u64, events: u64) -> u64 {
    if events == 0 { read } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_check_asks() {
        assert!(!asked(None));
        assert!(!asked(Some("1")));
        assert!(asked(Some("check")));
    }

    #[test]
    fn a_second_with_events_is_not_quiet() {
        assert_eq!(quiet_part(100, 0), 100);
        assert_eq!(quiet_part(100, 3), 0);
    }
}
