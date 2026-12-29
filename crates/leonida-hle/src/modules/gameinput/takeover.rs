//! A pad plugged in or switched on while the keyboard's stand-in pad is
//! connected goes on the stand-in's device. The title took that device as
//! its gamepad (the keyboard pressed A on it), and a device going away
//! brings up its "controller disconnected" screen: before, the stand-in
//! went in the very poll the pad came, and the player had to press A again
//! (at the profile screen, say: Space, then a wireless pad switched on).
//!
//! So the stand-in's device stays connected and now carries the pad's
//! state (the keys on top, as on every pad), its rumble goes to the pad's
//! host slot, and the pad's own device stays disconnected. When the pad
//! goes, the stand-in's device is the keyboard's again, or goes too when the
//! pad was the device in use ([`super::drop_pause`]).
//!
//! Only a pad the title has not seen moves: one whose own device is
//! connected stays there, and a pad present at the start or connecting while
//! the stand-in is held back gets its own device.
//!
//! Off with `LEONIDA_PAD_DROP_PAUSE=0`, as the hold is (`State::poll`).

use super::{PADS, PadState};

#[derive(Default)]
pub(super) struct Takeover {
    slot: Option<usize>,
}

impl Takeover {
    /// The host slot of the pad on the stand-in's device, if any.
    pub(super) fn slot(&self) -> Option<usize> {
        self.slot
    }

    /// One poll: takes the pad that is on the stand-in's device out of its
    /// host slot in `pads` and returns its state. `own`: per host slot,
    /// whether its own device was connected at the last poll; `stand_in`:
    /// whether the stand-in's was.
    pub(super) fn poll(
        &mut self,
        pads: &mut [Option<PadState>; PADS],
        own: [bool; PADS],
        stand_in: bool,
    ) -> Option<PadState> {
        if let Some(slot) = self.slot
            && pads[slot].is_none()
        {
            tracing::info!(slot, "input: the pad on the stand-in pad's device is gone");
            self.slot = None;
        }
        if self.slot.is_none() && stand_in {
            self.slot = (0..PADS).find(|&slot| pads[slot].is_some() && !own[slot]);
            if let Some(slot) = self.slot {
                tracing::info!(
                    slot,
                    "input: a pad connected beside the keyboard's stand-in pad: it goes on the stand-in's device"
                );
            }
        }
        pads[self.slot?].take()
    }
}

/// The host slot that rumble set on device `index` goes to: a pad's own,
/// and for the stand-in's device (`fallback`) the slot of the pad on it,
/// if any. Other devices (the keyboard) have none.
pub(super) fn rumble_slot(index: usize, fallback: usize, on_stand_in: impl FnOnce() -> Option<usize>) -> Option<usize> {
    if index < PADS {
        Some(index)
    } else if index == fallback {
        on_stand_in()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [Option<PadState>; PADS] = [None; PADS];
    const UNSEEN: [bool; PADS] = [false; PADS];

    fn pad(buttons: u32) -> Option<PadState> {
        Some(PadState { buttons, ..Default::default() })
    }

    #[test]
    fn a_pad_connecting_beside_the_stand_in_goes_on_its_device_until_it_leaves() {
        let mut t = Takeover::default();
        assert_eq!(t.poll(&mut [None; PADS], UNSEEN, true), None);
        assert_eq!(t.slot(), None);
        // Slot 2 connects: its state moves to the stand-in's device and its
        // own slot is left empty, on this poll and on every later one.
        for buttons in [0x1000, 0x2000, 0] {
            let mut pads = [None, None, pad(buttons), None];
            assert_eq!(t.poll(&mut pads, UNSEEN, true), pad(buttons));
            assert_eq!(pads, NONE);
            assert_eq!(t.slot(), Some(2));
        }
        // It goes: the stand-in's device is the keyboard's again.
        assert_eq!(t.poll(&mut [None; PADS], UNSEEN, true), None);
        assert_eq!(t.slot(), None);
        // It comes back: on the stand-in's device again.
        assert_eq!(t.poll(&mut [None, None, pad(1), None], UNSEEN, true), pad(1));
    }

    #[test]
    fn a_second_pad_keeps_a_device_of_its_own() {
        let mut t = Takeover::default();
        assert_eq!(t.poll(&mut [pad(1), None, None, None], UNSEEN, true), pad(1));
        let mut pads = [pad(1), pad(2), None, None];
        assert_eq!(t.poll(&mut pads, UNSEEN, true), pad(1));
        assert_eq!(pads, [None, pad(2), None, None]);
    }

    #[test]
    fn no_takeover_without_the_stand_in_or_of_a_pad_the_title_has_seen() {
        // The stand-in is not connected (a pad there from the start, or the
        // stand-in held back after a drop): the pad is a device of its own.
        let mut t = Takeover::default();
        let mut pads = [pad(1), None, None, None];
        assert_eq!(t.poll(&mut pads, UNSEEN, false), None);
        assert_eq!(pads, [pad(1), None, None, None]);
        // The pad on the stand-in's device goes while slot 2's pad has its
        // own device: that one stays where the title knows it.
        let mut t = Takeover::default();
        assert_eq!(t.poll(&mut [None, pad(1), None, None], UNSEEN, true), pad(1));
        let seen = [false, false, true, false];
        assert_eq!(t.poll(&mut [None, pad(1), pad(2), None], seen, true), pad(1));
        let mut pads = [None, None, pad(2), None];
        assert_eq!(t.poll(&mut pads, seen, true), None);
        assert_eq!(pads, [None, None, pad(2), None]);
        // An unseen pad in the same poll takes over.
        let mut t = Takeover::default();
        assert_eq!(t.poll(&mut [None, pad(1), None, None], UNSEEN, true), pad(1));
        let mut pads = [None, None, pad(2), pad(3)];
        assert_eq!(t.poll(&mut pads, seen, true), pad(3));
        assert_eq!(pads, [None, None, pad(2), None]);
    }

    #[test]
    fn rumble_on_the_stand_in_device_reaches_the_pad_on_it() {
        let fallback = PADS;
        assert_eq!(rumble_slot(fallback, fallback, || Some(2)), Some(2));
        assert_eq!(rumble_slot(fallback, fallback, || None), None, "the keyboard alone: nowhere");
        assert_eq!(rumble_slot(1, fallback, || Some(2)), Some(1));
        assert_eq!(rumble_slot(fallback + 1, fallback, || Some(2)), None, "the keyboard's own device");
    }
}

/// What the title is told, through a registered connection callback, as
/// pads come and go beside the keyboard: `State::poll` end to end, with
/// [`super::drop_pause`] and [`super::grace`].
#[cfg(test)]
mod connection_tests {
    use super::super::*;
    use std::time::Duration;

    extern "system" fn ignore(_: u64, _: *mut c_void, _: *const Device, _: u64, _: u32, _: u32) {}

    /// A hub's state with the title registered for gamepad connections, the
    /// pad-drop handling on with no grace period.
    fn state() -> State {
        state_with(Some(Duration::ZERO))
    }

    /// The same with a grace period (`None`: `LEONIDA_PAD_DROP_PAUSE=0`).
    fn state_with(grace: Option<Duration>) -> State {
        State {
            mapped: true,
            both: Default::default(),
            grace: grace::Grace::new(grace),
            drop_pause: Default::default(),
            takeover: Default::default(),
            taps: Default::default(),
            pad_taps: Default::default(),
            slots: Default::default(),
            callbacks: vec![Registration {
                token: 1,
                device: 0,
                kind: GAMEPAD_KIND,
                status: STATUS_CONNECTED,
                context: 0,
                callback: ignore,
            }],
            pending: Vec::new(),
            running: Vec::new(),
        }
    }

    /// One poll: (device, connected) per callback the title gets.
    fn told(state: &mut State, devices: &[Device; DEVICES], pads: [Option<PadState>; PADS], keys: &[u8]) -> Vec<(usize, bool)> {
        told_at(state, devices, pads, keys, Instant::now())
    }

    /// The same at `at`.
    fn told_at(
        state: &mut State,
        devices: &[Device; DEVICES],
        pads: [Option<PadState>; PADS],
        keys: &[u8],
        at: Instant,
    ) -> Vec<(usize, bool)> {
        let keys = keys.iter().map(|&vk| KeyState { virtual_key: vk, ..Default::default() }).collect();
        state
            .poll_at(devices, pads, keys, false, at)
            .iter()
            .map(|e| (e.device, e.current & STATUS_CONNECTED != 0))
            .collect()
    }

    const AT_REST: PadState = PadState {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    };
    const IDLE: Option<PadState> = Some(AT_REST);
    const PRESS_A: Option<PadState> = Some(PadState { buttons: A, ..AT_REST });

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        // The mouse button count is global; the mouse tests send button messages.
        mouse::tests::MOUSE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn a_pad_connecting_beside_the_stand_in_leaves_the_titles_gamepad_connected() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let mut s = state();
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), [(FALLBACK, true)]);
        assert_eq!(told(&mut s, &devices, [None; PADS], b" "), []);
        // No change for the title: no "controller disconnected" screen.
        assert_eq!(told(&mut s, &devices, [None, IDLE, None, None], &[]), []);
        assert_eq!(told(&mut s, &devices, [None, PRESS_A, None, None], &[]), []);
        assert_eq!(s.takeover.slot(), Some(1));
        // A second pad is a device of its own.
        assert_eq!(told(&mut s, &devices, [None, IDLE, IDLE, None], &[]), [(2, true)]);
        // A pad there from the start is a device of its own; the stand-in never connects.
        let mut s = state();
        assert_eq!(told(&mut s, &devices, [IDLE, None, None, None], &[]), [(0, true)]);
        assert_eq!(told(&mut s, &devices, [PRESS_A, None, None, None], &[]), []);
    }

    #[test]
    fn the_pad_in_use_going_leaves_the_title_without_a_gamepad_until_a_key_or_a_pad() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let mut s = state();
        assert_eq!(told(&mut s, &devices, [IDLE, None, None, None], &[]), [(0, true)]);
        assert_eq!(told(&mut s, &devices, [PRESS_A, None, None, None], &[]), []);
        // Gone: the title loses its gamepad and gets no other.
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), [(0, false)]);
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), []);
        // Back: the title's to take again.
        assert_eq!(told(&mut s, &devices, [IDLE, None, None, None], &[]), [(0, true)]);
        assert_eq!(told(&mut s, &devices, [PRESS_A, None, None, None], &[]), []);
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), [(0, false)]);
        // A key brings the keyboard's stand-in.
        assert_eq!(told(&mut s, &devices, [None; PADS], b"W"), [(FALLBACK, true)]);
    }

    #[test]
    fn an_idle_pad_going_while_the_keyboard_plays_hands_over_to_the_stand_in() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let mut s = state();
        assert_eq!(told(&mut s, &devices, [IDLE, None, None, None], &[]), [(0, true)]);
        assert_eq!(told(&mut s, &devices, [IDLE, None, None, None], b"W"), []);
        assert_eq!(told(&mut s, &devices, [None; PADS], b"W"), [(0, false), (FALLBACK, true)]);
    }

    #[test]
    fn the_pad_on_the_stand_in_device_going_while_in_use_shows_the_disconnect_once() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let mut s = state();
        // Keyboard first, then a pad switched on: it takes the stand-in's device.
        assert_eq!(told(&mut s, &devices, [None; PADS], b" "), [(FALLBACK, true)]);
        assert_eq!(told(&mut s, &devices, [None, IDLE, None, None], &[]), []);
        assert_eq!(told(&mut s, &devices, [None, PRESS_A, None, None], &[]), []);
        // Its battery goes: the device the title holds goes too.
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), [(FALLBACK, false)]);
        assert_eq!(told(&mut s, &devices, [None; PADS], &[]), []);
        // Back on: the stand-in is held back, so the pad has its own device.
        assert_eq!(told(&mut s, &devices, [None, IDLE, None, None], &[]), [(1, true)]);
        assert_eq!(s.takeover.slot(), None);
    }

    const GRACE: Option<Duration> = Some(grace::GRACE);

    fn ms(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    /// The pad in use, then gone: (device, connected) per poll at each time.
    fn pad_in_use(s: &mut State, devices: &[Device; DEVICES], t: Instant) {
        assert_eq!(told_at(s, devices, [IDLE, None, None, None], &[], t), [(0, true)]);
        assert_eq!(told_at(s, devices, [PRESS_A, None, None, None], &[], ms(t, 8)), []);
    }

    #[test]
    fn the_pad_in_use_disconnects_after_the_grace_period_and_reconnects() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let t = Instant::now();
        let mut s = state_with(GRACE);
        pad_in_use(&mut s, &devices, t);
        // Gone: nothing for the grace period, then the title loses its
        // gamepad and gets no stand-in (its own disconnected screen).
        for at in [16, 500, 1500] {
            assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, at)), [], "{at} ms");
        }
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 1516)), [(0, false)]);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 5000)), []);
        // Plugged back: the title sees its gamepad again.
        assert_eq!(told_at(&mut s, &devices, [IDLE, None, None, None], &[], ms(t, 9000)), [(0, true)]);
    }

    #[test]
    fn an_emulator_making_its_pad_again_within_the_grace_period_is_no_disconnect() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let t = Instant::now();
        // Back in the same host slot.
        let mut s = state_with(GRACE);
        pad_in_use(&mut s, &devices, t);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 16)), []);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 600)), []);
        assert_eq!(told_at(&mut s, &devices, [IDLE, None, None, None], &[], ms(t, 700)), []);
        assert_eq!(told_at(&mut s, &devices, [PRESS_A, None, None, None], &[], ms(t, 5000)), []);
        // Back in the next host slot (the real pad hidden, a virtual copy up):
        // the same device, and rumble follows it.
        let mut s = state_with(GRACE);
        pad_in_use(&mut s, &devices, t);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 16)), []);
        assert_eq!(told_at(&mut s, &devices, [None, IDLE, None, None], &[], ms(t, 400)), []);
        assert_eq!(told_at(&mut s, &devices, [None, PRESS_A, None, None], &[], ms(t, 5000)), []);
        assert_eq!(s.grace.host(0), 1);
        // What the poll publishes for set_rumble.
        assert_eq!(s.rumble_hosts(), [Some(1), Some(1), Some(2), Some(3), None]);
    }

    #[test]
    fn switching_to_the_keyboard_then_losing_the_pad_hands_over_without_a_pause() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let t = Instant::now();
        let mut s = state_with(GRACE);
        pad_in_use(&mut s, &devices, t);
        assert_eq!(told_at(&mut s, &devices, [IDLE, None, None, None], b"W", ms(t, 16)), []);
        // The pad switches itself off while the keyboard plays: after the
        // grace period the stand-in comes in the same poll the pad goes.
        assert_eq!(told_at(&mut s, &devices, [None; PADS], b"W", ms(t, 100)), []);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], b"W", ms(t, 1700)), [(0, false), (FALLBACK, true)]);
    }

    #[test]
    fn switched_off_a_drop_hands_over_to_the_stand_in_at_once_as_before() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let t = Instant::now();
        let mut s = state_with(None);
        pad_in_use(&mut s, &devices, t);
        assert_eq!(told_at(&mut s, &devices, [None; PADS], &[], ms(t, 16)), [(0, false), (FALLBACK, true)]);
        // A pad switched on beside the stand-in: a device of its own, the stand-in goes.
        assert_eq!(told_at(&mut s, &devices, [None, IDLE, None, None], &[], ms(t, 32)), [(1, true), (FALLBACK, false)]);
    }

    /// A replayed tape of the keyboard's pad (slot 4) with 2 s gaps between
    /// presses: slot 0 has no pad in each gap.
    #[test]
    fn a_replayed_tape_with_gaps_gives_the_devices_of_before_the_handling() {
        let _guard = lock();
        let devices: [Device; DEVICES] = std::array::from_fn(Device::new);
        let tape = [
            tape::text(0, FALLBACK, PRESS_A),
            tape::text(100, FALLBACK, None),
            tape::text(2100, FALLBACK, PRESS_A),
            tape::text(2200, FALLBACK, None),
            tape::text(4200, FALLBACK, PRESS_A),
        ]
        .join("\n");
        let times = [0, 50, 100, 150, 1000, 2000, 2100, 2150, 2200, 3000, 4100, 4200, 4250];
        let pads = tape::replayed_pads(&tape, &times);
        assert_eq!(pads[1][0], PRESS_A, "the taped keys press slot 0");
        assert_eq!(pads[2][0], None, "and leave it empty in a gap");
        let t = Instant::now();
        let run = |grace: Option<Duration>| {
            let mut s = state_with(grace);
            let mut told = Vec::new();
            let mut no_gamepad = false;
            for (&ms, &p) in times.iter().zip(&pads) {
                told.push(told_at(&mut s, &devices, p, &[], t + Duration::from_millis(ms)));
                no_gamepad |= !s.slots[..=FALLBACK].iter().any(|slot| slot.connected);
            }
            (told, no_gamepad)
        };
        // Before the handling: slot 0 goes and the stand-in comes in the same
        // poll, and back, at each gap.
        let (before, before_without) = run(None);
        assert!(!before_without);
        assert_eq!(before[2], [(0, false), (FALLBACK, true)]);
        assert_eq!(before[6], [(0, true), (FALLBACK, false)]);
        // A replay turns the handling off: the very same devices.
        let replayed = grace::period(true, true, false);
        assert_eq!(replayed, None);
        assert_eq!(run(replayed), (before.clone(), false));
        // What it avoids: on, the taped presses made slot 0 the pad in use,
        // and a gap past the grace period left the title without a gamepad.
        let (on, on_without) = run(grace::period(true, false, false));
        assert!(on_without);
        assert_ne!(on, before);
    }
}
