//! The storage workers on a hybrid processor's efficiency cores while the title plays (`LEONIDA_STORAGE_ECORES`, off).
//!
//! In a fast drive the title reads 470 MB a second: a worker inflates each read, lays its texels out, makes the texture
//! and queues its copy, and the first two do so above the title's threads ([`super::shield`]). On a processor with two
//! kinds of core that puts them on the fast ones, where the threads that record the frame are; what is taken from one
//! of those is taken from the frame. With the switch on, a worker asks for the efficiency cores while the title plays
//! (CPU sets, a preference and no mask, `crate::modules::placement::storage_worker`) and for any core again in a
//! loading screen or the menu, where nothing else needs the fast ones. The same reads, the same bytes, the same order
//! and priorities. A read takes longer on such a core: the line of the real-time batches says how much later they come.
//!
//! `LEONIDA_STORAGE_ECORES=report` places nothing and says the same line, to compare with. Nothing changes on a
//! processor with one kind of core.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::modules::placement;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Off,
    Report,
    On,
}

/// `LEONIDA_STORAGE_ECORES`: off unless a switch word turns it on; `report` counts alone.
fn mode_of(value: Option<&std::ffi::OsStr>) -> Mode {
    match value.is_some_and(|v| v.to_string_lossy().trim().eq_ignore_ascii_case("report")) {
        true => Mode::Report,
        false if leonida_core::switch::value_on("LEONIDA_STORAGE_ECORES", value) => Mode::On,
        false => Mode::Off,
    }
}

/// The mode of the run, off where the processor has no efficiency cores to give. Read once.
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = mode_of(std::env::var_os("LEONIDA_STORAGE_ECORES").as_deref());
        if mode == Mode::Off {
            return mode;
        }
        let there = placement::has_storage_cores();
        tracing::info!(
            ?mode,
            efficiency_cores = there,
            "dstorage: the workers run on the processor's efficiency cores while the title plays (LEONIDA_STORAGE_ECORES)"
        );
        if there { mode } else { Mode::Off }
    })
}

/// Reads done on the efficiency cores and on the others since the last line, and their microseconds.
static COUNTS: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];

thread_local! {
    /// What the read this worker runs has spent in file reads and sleeps.
    static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// A worker's cores.
pub(super) struct Cores {
    mode: Mode,
    slow: bool,
    began: Option<Instant>,
}

impl Cores {
    pub(super) fn new() -> Self {
        Self { mode: mode(), slow: false, began: None }
    }

    /// The worker begins a read: on the efficiency cores where the title plays.
    pub(super) fn begin(&mut self) {
        if self.mode == Mode::Off {
            return;
        }
        let playing = leonida_gpu::pipeline::in_play();
        if self.mode == Mode::On && playing != self.slow {
            placement::storage_worker(playing);
            self.slow = playing;
        }
        // (Loadings are not counted.)
        self.began = playing.then(Instant::now);
        WAITED.set(Duration::ZERO);
    }

    /// Its read is done and landed.
    pub(super) fn end(&mut self) {
        let Some(began) = self.began.take() else { return };
        let took = began.elapsed().saturating_sub(WAITED.get());
        let [reads, us] = &COUNTS[usize::from(placement::on_a_slower_core() != Some(true))];
        reads.fetch_add(1, Relaxed);
        us.fetch_add(took.as_micros() as u64, Relaxed);
    }
}

/// The read this worker runs spent `time` in a file read or a sleep.
#[inline]
pub(super) fn waited(time: Duration) {
    WAITED.set(WAITED.get() + time);
}

/// Whether what a read waits for is counted here.
#[inline]
pub(super) fn counts() -> bool {
    mode() != Mode::Off
}

/// The counts since the last line, `past` ago.
pub(super) fn say(past: Duration) {
    let counts = COUNTS.each_ref().map(|kind| kind.each_ref().map(|c| c.swap(0, Relaxed)));
    if let Some(line) = line(past, mode() == Mode::On, counts) {
        tracing::info!("{line}");
    }
}

/// The line of `past` with these [`COUNTS`]. None with no read.
fn line(past: Duration, on: bool, counts: [[u64; 2]; 2]) -> Option<String> {
    let [[slow, slow_us], [fast, fast_us]] = counts;
    if slow + fast == 0 {
        return None;
    }
    let ms = |us: u64| us as f64 / 1e3;
    let each = |us: u64, reads: u64| if reads == 0 { 0.0 } else { us as f64 / reads as f64 };
    Some(format!(
        "dstorage: the cores the reads ran on in play over {:.1} s (LEONIDA_STORAGE_ECORES={}): {slow} on the efficiency \
         cores, {:.1} ms of them ({:.0} us each); {fast} on the others, {:.1} ms ({:.0} us each)",
        past.as_secs_f64(),
        if on { "1" } else { "report" },
        ms(slow_us),
        each(slow_us, slow),
        ms(fast_us),
        each(fast_us, fast),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_a_word_or_report() {
        for (value, mode) in [
            (None, Mode::Off),
            (Some("0"), Mode::Off),
            (Some("1"), Mode::On),
            (Some("on"), Mode::On),
            (Some(" Report "), Mode::Report),
        ] {
            assert_eq!(mode_of(value.map(std::ffi::OsStr::new)), mode, "{value:?}");
        }
    }

    #[test]
    fn the_line_says_what_the_fast_cores_were_spared() {
        let past = Duration::from_secs(10);
        assert_eq!(line(past, true, [[0; 2]; 2]), None);
        let on = line(past, true, [[50_000, 5_000_000], [0, 0]]).unwrap();
        assert!(on.contains("ECORES=1): 50000 on the efficiency cores, 5000.0 ms of them (100 us each); 0 on the others"), "{on}");
        let report = line(past, false, [[10, 1500], [30, 1800]]).unwrap();
        assert!(report.contains("=report): 10 on") && report.contains("30 on the others, 1.8 ms (60 us each)"), "{report}");
    }

    /// The file reads and sleeps of a read are no time of the processor's.
    #[test]
    fn a_reads_waits_are_left_out() {
        let mut cores = Cores { mode: Mode::Report, slow: false, began: Some(Instant::now() - Duration::from_secs(3)) };
        WAITED.set(Duration::ZERO);
        waited(Duration::from_secs(1));
        waited(Duration::from_secs(1));
        let before: u64 = COUNTS.iter().map(|kind| kind[1].load(Relaxed)).sum();
        cores.end();
        let after: u64 = COUNTS.iter().map(|kind| kind[1].load(Relaxed)).sum();
        assert!((1_000_000..1_500_000).contains(&(after - before)), "{}", after - before);
        cores.end();
        assert_eq!(COUNTS.iter().map(|kind| kind[1].load(Relaxed)).sum::<u64>(), after, "once");
    }
}
