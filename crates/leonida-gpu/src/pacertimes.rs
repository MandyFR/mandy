//! `LEONIDA_PACER_TIMES=1`: a diagnostic read-out of the frame generation
//! pacer ([`crate::dlssfg`]), one INFO line per 5 s window, no change of
//! behaviour. Two guesses for pictures that leave in pairs: the pacer thread
//! wakes late (timer granularity), or our `Present` waits in the graphics
//! queue behind the next frame's work.
//!
//! Off (the default) the cost is one read of a `OnceLock` per use.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::host::Host;

/// Length of one window of the read-out.
const WINDOW: Duration = Duration::from_secs(5);

/// Two pictures presented closer than this are a pair.
const PAIR_BELOW: Duration = Duration::from_millis(4);

/// Whether the read-out is on (`LEONIDA_PACER_TIMES`, read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_PACER_TIMES");
        if on {
            tracing::info!("frame generation: pacer times are read out (LEONIDA_PACER_TIMES)");
        }
        on
    })
}

/// Which of our pictures a present shows.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Generated = 0,
    Kept = 1,
}

/// What one window has seen.
#[derive(Default)]
struct Window {
    /// Late of the pacer's waits for a picture's time (the wait ran out).
    wake: Vec<Duration>,
    /// Late of the pacer's 500 us looks while it waits for the card.
    poll: Vec<Duration>,
    /// Time inside our `Present` call, by kind.
    call: [Vec<Duration>; 2],
    /// From our `Present` call's return to the graphics queue having run
    /// everything up to and including it, by kind.
    behind: [Vec<Duration>; 2],
    /// When our `Present` calls returned, in order.
    called_at: Vec<Instant>,
    /// When the queue had run up to each of them, in order.
    done_at: Vec<Instant>,
}

static WINDOW_SEEN: Mutex<Option<Window>> = Mutex::new(None);

fn seen(f: impl FnOnce(&mut Window)) {
    let mut guard = WINDOW_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Window::default));
}

/// The pacer woke at `now` from a wait that ended at `wanted`.
pub(crate) fn woke(wanted: Instant, now: Instant) {
    seen(|w| w.wake.push(now.saturating_duration_since(wanted)));
}

/// As [`woke`], for the 500 us look while the card makes a picture.
pub(crate) fn polled(wanted: Instant, now: Instant) {
    seen(|w| w.poll.push(now.saturating_duration_since(wanted)));
}

/// Median, 95th percentile (nearest rank) and largest of `values`, sorting
/// them; none when there are none.
fn spread(values: &mut [Duration]) -> Option<(Duration, Duration, Duration)> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let n = values.len();
    Some((values[n / 2], values[(n * 95).div_ceil(100) - 1], values[n - 1]))
}

/// How many of the times (in order) follow the one before by less than `below`.
fn pairs(times: &[Instant], below: Duration) -> usize {
    times.windows(2).filter(|w| w[1].saturating_duration_since(w[0]) < below).count()
}

fn said(label: &str, values: &mut [Duration]) -> String {
    match spread(values) {
        Some((median, p95, max)) => format!(
            "{label} {} (median/p95/max ms) {:.2}/{:.2}/{:.2}",
            values.len(),
            median.as_secs_f64() * 1e3,
            p95.as_secs_f64() * 1e3,
            max.as_secs_f64() * 1e3,
        ),
        None => format!("{label} 0"),
    }
}

fn line(mut w: Window) -> String {
    let [call_generated, call_kept] = &mut w.call;
    let [behind_generated, behind_kept] = &mut w.behind;
    format!(
        "  frame generation pacer times ({}s): {}; {}; Present call: {}, {}; Present return to queue done: {}, {}; \
         pairs under {} ms: {} of {} at Present return, {} of {} at queue done",
        WINDOW.as_secs(),
        said("wake lateness, waits", &mut w.wake),
        said("looks every 0.5 ms", &mut w.poll),
        said("generated", call_generated),
        said("kept", call_kept),
        said("generated", behind_generated),
        said("kept", behind_kept),
        PAIR_BELOW.as_millis(),
        pairs(&w.called_at, PAIR_BELOW),
        w.called_at.len(),
        pairs(&w.done_at, PAIR_BELOW),
        w.done_at.len(),
    )
}

/// Follows our presents: after each, a signal on the graphics queue on a
/// fence of its own, and a thread that notes when it passes.
pub(crate) struct Tracker {
    fence: ID3D12Fence,
    sent: AtomicU64,
    tx: Mutex<Sender<(u64, Kind, Instant)>>,
}

impl Tracker {
    pub(crate) fn new(host: &Host) -> Option<Tracker> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        let (tx, rx) = channel();
        let waiting = fence.clone();
        std::thread::Builder::new().name("pacer-times".into()).spawn(move || watch(&waiting, &rx)).ok()?;
        Some(Tracker { fence, sent: AtomicU64::new(0), tx: Mutex::new(tx) })
    }

    /// Our present of a picture of this kind took from `called` to `returned`.
    pub(crate) fn presented(&self, host: &Host, kind: Kind, called: Instant, returned: Instant) {
        seen(|w| {
            w.call[kind as usize].push(returned.saturating_duration_since(called));
            w.called_at.push(returned);
        });
        let value = self.sent.fetch_add(1, Relaxed) + 1;
        if host.signal_after_present(&self.fence, value).is_ok() {
            let _ = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send((value, kind, returned));
        }
    }
}

/// Waits for each signal in turn, notes when it passed and writes the line
/// of a window when it is over.
fn watch(fence: &ID3D12Fence, rx: &Receiver<(u64, Kind, Instant)>) {
    // SAFETY: an unnamed auto-reset event, closed below.
    let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else { return };
    let mut started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok((value, kind, returned)) => {
                // SAFETY: our fence and event.
                let ready = unsafe {
                    fence.SetEventOnCompletion(value, event).is_ok() && WaitForSingleObject(event, 2000) == WAIT_OBJECT_0
                };
                if ready {
                    let done = Instant::now();
                    seen(|w| {
                        w.behind[kind as usize].push(done.saturating_duration_since(returned));
                        w.done_at.push(done);
                    });
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if started.elapsed() >= WINDOW {
            started = Instant::now();
            let window = WINDOW_SEEN.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(w) = window.filter(|w| !w.called_at.is_empty() || !w.wake.is_empty()) {
                tracing::info!("{}", line(w));
            }
        }
    }
    // SAFETY: the event made above.
    unsafe {
        let _ = CloseHandle(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn spread_of_nothing_is_none() {
        assert!(spread(&mut []).is_none());
    }

    #[test]
    fn spread_gives_median_p95_and_max() {
        let mut v: Vec<Duration> = (1..=20).rev().map(ms).collect();
        assert_eq!(spread(&mut v), Some((ms(11), ms(19), ms(20))));
        assert_eq!(spread(&mut [ms(7)]), Some((ms(7), ms(7), ms(7))));
        assert_eq!(spread(&mut [ms(3), ms(1)]), Some((ms(3), ms(3), ms(3))));
    }

    #[test]
    fn pairs_are_gaps_under_the_limit() {
        let t = Instant::now();
        let at = |n: u64| t + ms(n);
        // Gaps 2, 27, 3, 4, 30: 2 and 3 are pairs; 4 is not under 4.
        let times = [at(0), at(2), at(29), at(32), at(36), at(66)];
        assert_eq!(pairs(&times, ms(4)), 2);
        assert_eq!(pairs(&times[..1], ms(4)), 0);
        assert_eq!(pairs(&[], ms(4)), 0);
    }

    #[test]
    fn the_line_names_what_was_seen() {
        let t = Instant::now();
        let w = Window { wake: vec![ms(1), ms(15)], called_at: vec![t, t + ms(2)], ..Window::default() };
        let text = line(w);
        assert!(text.contains("wake lateness, waits 2 (median/p95/max ms) 15.00/15.00/15.00"), "{text}");
        assert!(text.contains("pairs under 4 ms: 1 of 2 at Present return, 0 of 0 at queue done"), "{text}");
    }
}
