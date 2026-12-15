//! A grace period before a host pad that went away is a gone pad for the
//! title (`LEONIDA_PAD_DROP_PAUSE`).
//!
//! A controller emulator (DS4Windows, Steam Input, a ViGEm virtual pad)
//! takes its virtual pad down and makes it again when it starts, when it
//! changes profile, when Steam Input is switched on or off: the host has no
//! pad for a fraction of a second, then a pad again, in the same slot or in
//! the next one. Told at once, the title would see its gamepad go, and with
//! [`super::drop_pause`] pause the game for nothing.
//!
//! So a pad's device stays connected [`GRACE`] after its host pad is gone,
//! at rest (the keys still press it, as they press every pad): a pad that
//! comes back in that time carries on on the same device, and the title has
//! seen nothing. A pad that comes back in another host slot while one is in
//! its grace period is taken for the same pad (an emulator's copy often
//! comes up beside the pad it replaces) and goes on that device. Past the
//! grace period the device goes, as a console says a pad that dropped out
//! is gone after a moment of lost signal.
//!
//! The devices the title sees are seats here; which host slot feeds each
//! one is kept for rumble (`host`).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{PADS, PadState};

/// How long a host pad may be gone before the title is told. Long enough
/// for an emulator to make its virtual pad again (a few hundred
/// milliseconds when it starts or swaps profile, up to about a second when
/// Steam Input is toggled), short enough that a pad that really dropped out
/// pauses the game while the player still remembers what happened: a
/// console itself takes a moment to call a wireless pad lost.
pub(super) const GRACE: Duration = Duration::from_millis(1500);

/// The grace period when the host's pads come from XInput (no SDL3): it
/// asks about an empty slot on a thread of its own, every 100 ms after a
/// slot emptied (`host::recheck_after`) but up to 67 ms a slot, so an
/// emulator's copy can be seen some 400 ms after it came. A second more
/// keeps a copy that took a second to come inside the grace period.
pub(super) const GRACE_XINPUT: Duration = Duration::from_millis(2500);

/// Set when the host's pads come from XInput, before the hub starts.
pub(super) static XINPUT_HOST: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seat {
    /// The host slot feeding this device.
    host: usize,
    /// When its host pad went, while in the grace period.
    missing_since: Option<Instant>,
}

pub(super) struct Grace {
    /// The grace period; `None`: off, the host's slots are the devices.
    period: Option<Duration>,
    seats: [Option<Seat>; PADS],
}

impl Grace {
    pub(super) fn new(period: Option<Duration>) -> Grace {
        Grace { period, seats: [None; PADS] }
    }

    /// Whether the pad-drop handling is on (`LEONIDA_PAD_DROP_PAUSE`): this
    /// grace period, the hold of [`super::drop_pause`] and the takeover of
    /// [`super::takeover`].
    pub(super) fn on(&self) -> bool {
        self.period.is_some()
    }

    /// The host slot that feeds device `seat`: rumble set on that device
    /// goes there. A device with no host pad, or with the grace period off,
    /// answers its own index.
    pub(super) fn host(&self, seat: usize) -> usize {
        self.seats.get(seat).copied().flatten().map_or(seat, |s| s.host)
    }

    /// One poll: the host's pads in, the devices' pads out.
    pub(super) fn poll(&mut self, host: [Option<PadState>; PADS], now: Instant) -> [Option<PadState>; PADS] {
        let Some(period) = self.period else {
            return host;
        };
        // Host pads no device takes yet.
        for slot in 0..PADS {
            if host[slot].is_none() || self.seats.iter().flatten().any(|s| s.host == slot) {
                continue;
            }
            let waiting = (!period.is_zero())
                .then(|| self.seats.iter().position(|s| s.is_some_and(|s| host[s.host].is_none())))
                .flatten();
            let seat = match waiting {
                Some(seat) => {
                    tracing::info!(
                        seat,
                        slot,
                        "input: a pad came back in another host slot within the grace period: same device"
                    );
                    seat
                }
                // Its own index when free, else the first free one (a seat
                // taken by a pad that came back elsewhere).
                None if self.seats[slot].is_none() => slot,
                None => match self.seats.iter().position(Option::is_none) {
                    Some(seat) => seat,
                    None => continue,
                },
            };
            self.seats[seat] = Some(Seat { host: slot, missing_since: None });
        }
        let mut out = [None; PADS];
        for (index, seat) in self.seats.iter_mut().enumerate() {
            let Some(s) = seat else { continue };
            if let Some(pad) = host[s.host] {
                if s.missing_since.take().is_some() {
                    tracing::info!(seat = index, "input: the pad came back within the grace period");
                }
                out[index] = Some(pad);
                continue;
            }
            let since = *s.missing_since.get_or_insert(now);
            if now.saturating_duration_since(since) < period {
                out[index] = Some(PadState::default());
            } else {
                if !period.is_zero() {
                    tracing::info!(seat = index, ms = period.as_millis() as u64, "input: the pad stayed away past the grace period: gone");
                }
                *seat = None;
            }
        }
        out
    }
}

/// `LEONIDA_PAD_DROP_PAUSE`: on unless `0`, `off`, `false` or `no`.
pub(super) fn enabled_by(raw: Option<&str>) -> bool {
    !raw.map(str::trim).is_some_and(|v| {
        v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("no")
    })
}

/// Whether the pad-drop handling is on: `LEONIDA_PAD_DROP_PAUSE` (read
/// once) and no tape replayed (`LEONIDA_INPUT_REPLAY`, [`period`]).
pub(super) fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let asked = *ON.get_or_init(|| enabled_by(std::env::var("LEONIDA_PAD_DROP_PAUSE").ok().as_deref()));
    asked && !super::tape::REPLAYING.load(Ordering::Relaxed)
}

/// The grace period: `None` (the handling off) when the switch turns it
/// off or a tape is replayed. A replay hands slot 0 the taped keys' pad,
/// gone at each release of every key: held back or kept in a grace period,
/// the run would part from the one taped and from the other arm of an A/B,
/// so a replay keeps the devices exactly as before the handling.
pub(super) fn period(asked: bool, replaying: bool, xinput: bool) -> Option<Duration> {
    (asked && !replaying).then_some(if xinput { GRACE_XINPUT } else { GRACE })
}

/// The grace period for the hub (after the host and the tape are set up).
pub(super) fn from_env() -> Option<Duration> {
    let replaying = super::tape::REPLAYING.load(Ordering::Relaxed);
    let grace = period(switch_on() || replaying, replaying, XINPUT_HOST.load(Ordering::Relaxed));
    tracing::info!(
        on = grace.is_some(),
        replaying,
        grace_ms = grace.map(|g| g.as_millis() as u64),
        "input: pad drop pause (LEONIDA_PAD_DROP_PAUSE; off while a tape is replayed)"
    );
    grace
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(buttons: u32) -> Option<PadState> {
        Some(PadState { buttons, ..Default::default() })
    }

    const REST: Option<PadState> = Some(PadState {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    });

    fn ms(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_pad_back_within_the_grace_period_never_left() {
        let t = Instant::now();
        let mut g = Grace::new(Some(GRACE));
        assert_eq!(g.poll([pad(1), None, None, None], t), [pad(1), None, None, None]);
        // Gone for 400 ms: at rest on its device all along.
        for step in [8, 100, 400] {
            assert_eq!(g.poll([None; PADS], ms(t, step)), [REST, None, None, None]);
        }
        assert_eq!(g.poll([pad(2), None, None, None], ms(t, 408)), [pad(2), None, None, None]);
        // A new grace period from the next drop.
        assert_eq!(g.poll([None; PADS], ms(t, 2000)), [REST, None, None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 3400)), [REST, None, None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 3500)), [None; PADS]);
    }

    #[test]
    fn a_pad_away_past_the_grace_period_is_gone_then_back_on_its_slot() {
        let t = Instant::now();
        let mut g = Grace::new(Some(GRACE));
        g.poll([None, pad(1), None, None], t);
        assert_eq!(g.poll([None; PADS], ms(t, 10)), [None, REST, None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 1509)), [None, REST, None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 1510)), [None; PADS]);
        assert_eq!(g.poll([None; PADS], ms(t, 5000)), [None; PADS]);
        assert_eq!(g.poll([None, pad(3), None, None], ms(t, 6000)), [None, pad(3), None, None]);
        assert_eq!(g.host(1), 1);
    }

    #[test]
    fn an_emulator_copy_in_another_slot_takes_the_device_of_the_pad_it_replaces() {
        let t = Instant::now();
        let mut g = Grace::new(Some(GRACE));
        g.poll([pad(1), None, None, None], t);
        // The real pad hidden and the virtual copy up in the same poll.
        assert_eq!(g.poll([None, pad(1), None, None], ms(t, 8)), [pad(1), None, None, None]);
        assert_eq!(g.host(0), 1, "rumble on device 0 reaches the copy");
        // Hidden first, the copy a moment later.
        let mut g = Grace::new(Some(GRACE));
        g.poll([pad(1), None, None, None], t);
        assert_eq!(g.poll([None; PADS], ms(t, 8)), [REST, None, None, None]);
        assert_eq!(g.poll([None, pad(4), None, None], ms(t, 300)), [pad(4), None, None, None]);
        assert_eq!(g.host(0), 1);
        // Later a pad in host slot 0 is a device of its own, on the free seat 1.
        assert_eq!(g.poll([pad(2), pad(4), None, None], ms(t, 9000)), [pad(4), pad(2), None, None]);
        assert_eq!(g.host(1), 0);
        assert_eq!(g.host(2), 2, "no pad: its own index");
    }

    #[test]
    fn a_second_pad_beside_one_that_stays_is_a_device_of_its_own() {
        let t = Instant::now();
        let mut g = Grace::new(Some(GRACE));
        g.poll([pad(1), None, None, None], t);
        assert_eq!(g.poll([pad(1), pad(2), None, None], ms(t, 8)), [pad(1), pad(2), None, None]);
    }

    #[test]
    fn off_or_zero_the_host_pads_go_through() {
        let t = Instant::now();
        let mut g = Grace::new(None);
        g.poll([pad(1), None, None, None], t);
        assert_eq!(g.poll([None, pad(1), None, None], ms(t, 8)), [None, pad(1), None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 16)), [None; PADS]);
        assert_eq!(g.host(1), 1);
        // A zero period: gone at once, no device taken over by a newcomer.
        let mut g = Grace::new(Some(Duration::ZERO));
        g.poll([pad(1), None, None, None], t);
        assert_eq!(g.poll([None, pad(1), None, None], ms(t, 8)), [None, pad(1), None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 16)), [None; PADS]);
    }

    #[test]
    fn over_xinput_a_copy_seen_late_is_still_the_same_pad() {
        let t = Instant::now();
        let mut g = Grace::new(Some(GRACE_XINPUT));
        g.poll([pad(1), None, None, None], t);
        assert_eq!(g.poll([None; PADS], ms(t, 8)), [REST, None, None, None]);
        // Its copy came after a second, XInput saw it 400 ms later.
        assert_eq!(g.poll([None; PADS], ms(t, 1400)), [REST, None, None, None]);
        assert_eq!(g.poll([None, pad(1), None, None], ms(t, 1408)), [pad(1), None, None, None]);
        // A pad that really dropped out is gone after 2.5 s.
        let mut g = Grace::new(Some(GRACE_XINPUT));
        g.poll([pad(1), None, None, None], t);
        g.poll([None; PADS], ms(t, 8));
        assert_eq!(g.poll([None; PADS], ms(t, 2507)), [REST, None, None, None]);
        assert_eq!(g.poll([None; PADS], ms(t, 2508)), [None; PADS]);
    }

    #[test]
    fn a_replay_or_the_switch_turns_it_off() {
        assert_eq!(period(true, false, false), Some(GRACE));
        assert_eq!(period(true, false, true), Some(GRACE_XINPUT));
        assert_eq!(period(true, true, false), None);
        assert_eq!(period(true, true, true), None);
        assert_eq!(period(false, false, false), None);
    }

    #[test]
    fn the_switch_is_on_unless_turned_off() {
        assert!(enabled_by(None));
        assert!(enabled_by(Some("1")));
        assert!(enabled_by(Some("on")));
        assert!(enabled_by(Some("")));
        for off in ["0", "off", "OFF", " false ", "no"] {
            assert!(!enabled_by(Some(off)), "{off}");
        }
    }
}
