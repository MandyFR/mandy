//! When a character made for a remote car is put into its seat, and what a failure costs. Written for Leonida.
//!
//! The engine used to seat a driver in the very update the title gave it (it comes out of the creation
//! queue, [`crate::creation`], an update after it was asked for), and, when the seat did not take, to
//! remove it at once and make another ten updates later, for ever (one model was made 68 times, about
//! every quarter of a second). A character seated before it is complete ended the game on a null component
//! inside the title.
//!
//! This is the pure part, tested without the game: one entry per car (its key), counted in updates.
//! A driver is seated one update after it arrived at the soonest ([`ARRIVAL_WAIT`]), and again after a growing
//! pause when the seat did not take ([`RETRY_DELAYS`]); after the last try the car stays without a driver
//! ([`Step::Drop`], told once) and a key made too often is set aside for a while ([`Seating::arrived`]).
//!
//! What crashed was a character with a part missing: it is looked for now (`leonida_seats.rs`), and one that is not
//! all there waits ([`Seating::not_yet`]), which is no failure. So a character is seated in the update after it came,
//! and a car whose character would not sit has another one soon: a minute without a driver is a car seen empty.

/// Updates a character waits after it arrived before it is seated.
pub const ARRIVAL_WAIT: u64 = 1;
/// Updates a character may stay pending, whatever happens to the car's slot: then it is taken away.
pub const PENDING_MAX: u64 = 600;
/// Updates to wait after the 1st, 2nd, ... failed seating before the next try; the last failure gives up.
pub const RETRY_DELAYS: [u64; 3] = [2, 6, 18];
/// A key whose character arrived more than `MAX_ARRIVALS` times within `ARRIVAL_WINDOW` updates is set aside
/// for `ASIDE_FOR` updates.
pub const MAX_ARRIVALS: usize = 6;
pub const ARRIVAL_WINDOW: u64 = 1200;
pub const ASIDE_FOR: u64 = 600;
/// Updates a car that was given up on is left without a driver before it may be tried again.
pub const GIVEN_UP_FOR: u64 = 60;
/// How many cars the giving up of is remembered as told.
const TOLD_KEPT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing is pending for this car: a character may be asked for.
    Free,
    /// Nothing is pending and nothing may be asked for now (given up on, or set aside).
    Hold,
    /// A character is waiting for its time (or for the engine).
    Wait,
    /// Seat this character now.
    Seat(u64),
    /// Stop: take this character away (the car, or the character, is gone, or the last try failed).
    Drop(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Accepted,
    /// Made too often in too short a time: the character is to be taken away.
    SetAside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Tried again after `after` updates.
    Retry { after: u64 },
    /// No more tries: the car stays without a driver, and `first` is true the one time this is to be told.
    GaveUp { first: bool },
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    key: u64,
    veh: u64,
    ped: u64,
    since: u64,
    due: u64,
    failures: usize,
}

#[derive(Debug, Default)]
pub struct Seating {
    pending: Vec<Pending>,
    /// (key, update it may be tried again): given up on.
    given_up: Vec<(u64, u64)>,
    /// (key, update it may be tried again): made too often.
    aside: Vec<(u64, u64)>,
    /// (key, update) of each character that arrived.
    arrivals: Vec<(u64, u64)>,
    /// Keys whose giving up was told already (the most recent ones).
    told: Vec<u64>,
}

impl Seating {
    pub const fn new() -> Seating {
        Seating { pending: Vec::new(), given_up: Vec::new(), aside: Vec::new(), arrivals: Vec::new(), told: Vec::new() }
    }

    /// What to do for the car `key` in update `now`; `veh_live` and `ped_live` (asked of the pending character) say whether the title still has them.
    pub fn step(&mut self, key: u64, now: u64, veh_live: bool, ped_live: impl Fn(u64) -> bool) -> Step {
        self.given_up.retain(|&(_, until)| now < until);
        self.aside.retain(|&(_, until)| now < until);
        let Some(i) = self.pending.iter().position(|p| p.key == key) else {
            let held = self.given_up.iter().chain(self.aside.iter()).any(|&(k, _)| k == key);
            return if held { Step::Hold } else { Step::Free };
        };
        let p = self.pending[i];
        if !veh_live || !ped_live(p.ped) {
            self.pending.remove(i);
            return Step::Drop(p.ped);
        }
        if now < p.due {
            Step::Wait
        } else {
            Step::Seat(p.ped)
        }
    }

    /// The title gave the character `ped` for the car `veh`, in update `now`.
    /// A character already pending for the key is replaced and handed back (to be taken away).
    pub fn arrived(&mut self, key: u64, veh: u64, ped: u64, now: u64) -> (Arrival, Option<u64>) {
        self.arrivals.retain(|&(_, at)| now.saturating_sub(at) < ARRIVAL_WINDOW);
        let made = self.arrivals.iter().filter(|&&(k, _)| k == key).count();
        if made >= MAX_ARRIVALS {
            self.arrivals.retain(|&(k, _)| k != key);
            self.aside.retain(|&(k, _)| k != key);
            self.aside.push((key, now + ASIDE_FOR));
            return (Arrival::SetAside, None);
        }
        self.arrivals.push((key, now));
        let old = self.cancel(key).filter(|&o| o != ped);
        self.pending.push(Pending { key, veh, ped, since: now, due: now + ARRIVAL_WAIT, failures: 0 });
        (Arrival::Accepted, old)
    }

    /// The seating did not take. The character stays for another try, or goes ([`Step::Drop`] is not given:
    /// the caller takes it away and the car is held).
    pub fn failed(&mut self, key: u64, now: u64) -> (Failure, Option<u64>) {
        let Some(i) = self.pending.iter().position(|p| p.key == key) else {
            return (Failure::GaveUp { first: false }, None);
        };
        let n = self.pending[i].failures;
        if n < RETRY_DELAYS.len() {
            let after = RETRY_DELAYS[n];
            self.pending[i].failures = n + 1;
            self.pending[i].due = now + after;
            return (Failure::Retry { after }, None);
        }
        let ped = self.pending.remove(i).ped;
        let first = !self.told.contains(&key);
        if first {
            if self.told.len() >= TOLD_KEPT {
                self.told.remove(0);
            }
            self.told.push(key);
        }
        self.given_up.retain(|&(k, _)| k != key);
        self.given_up.push((key, now + GIVEN_UP_FOR));
        (Failure::GaveUp { first }, Some(ped))
    }

    /// The character is not all there: looked at again at the next update, and no failure.
    pub fn not_yet(&mut self, key: u64, now: u64) {
        self.pending.iter_mut().filter(|p| p.key == key).for_each(|p| p.due = now + 1);
    }

    /// The character got out of its seat: it is put back. It was made once, and that was counted then.
    pub fn again(&mut self, key: u64, veh: u64, ped: u64, now: u64) {
        self.pending.retain(|p| p.key != key);
        self.pending.push(Pending { key, veh, ped, since: now, due: now, failures: 0 });
    }

    /// The character is seated: nothing is pending for the car any more.
    pub fn seated(&mut self, key: u64) {
        self.pending.retain(|p| p.key != key);
    }

    /// Of those pending only these are wanted any more, by key and car: the others are handed back to be taken away.
    pub fn keep_only(&mut self, wanted: impl Fn(u64, u64) -> bool) -> Vec<u64> {
        let mut gone = Vec::new();
        self.pending.retain(|p| {
            let stays = wanted(p.key, p.veh);
            if !stays {
                gone.push(p.ped);
            }
            stays
        });
        gone
    }

    /// The car no longer wants a driver: the pending character, if any, is handed back to be taken away.
    pub fn cancel(&mut self, key: u64) -> Option<u64> {
        let i = self.pending.iter().position(|p| p.key == key)?;
        Some(self.pending.remove(i).ped)
    }

    /// Characters whose car is gone from the title, or that waited too long: not seated, to be taken away.
    pub fn sweep(&mut self, now: u64, veh_live: impl Fn(u64) -> bool) -> Vec<u64> {
        let mut gone = Vec::new();
        self.pending.retain(|p| {
            if veh_live(p.veh) && now.saturating_sub(p.since) < PENDING_MAX {
                true
            } else {
                gone.push(p.ped);
                false
            }
        });
        gone
    }

    /// Forgets everything (a session ended): the characters pending are given back to be taken away.
    pub fn clear(&mut self) -> Vec<u64> {
        let peds = self.pending.drain(..).map(|p| p.ped).collect();
        self.given_up.clear();
        self.aside.clear();
        self.arrivals.clear();
        self.told.clear();
        peds
    }

    /// How many are there and wait for a seat, of those whose key is such a one.
    pub fn waiting_of(&self, is: impl Fn(u64) -> bool) -> usize {
        self.pending.iter().filter(|p| is(p.key)).count()
    }

    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAR: u64 = 0x4000_0001;
    const VEH: u64 = 0x1_0000_0000;
    const PED: u64 = 0x2_0000_0000;

    fn arrived_at(s: &mut Seating, now: u64) {
        assert_eq!(s.arrived(CAR, VEH, PED, now), (Arrival::Accepted, None));
    }

    #[test]
    fn nothing_is_pending_for_a_new_car() {
        let mut s = Seating::new();
        assert_eq!(s.step(CAR, 1, true, |_| true), Step::Free);
    }

    #[test]
    fn a_character_is_not_seated_in_the_update_it_arrived() {
        let mut s = Seating::new();
        arrived_at(&mut s, 100);
        assert_eq!(s.step(CAR, 100, true, |_| true), Step::Wait);
        assert_eq!(s.step(CAR, 100 + ARRIVAL_WAIT - 1, true, |_| true), Step::Wait);
        assert_eq!(s.step(CAR, 100 + ARRIVAL_WAIT, true, |_| true), Step::Seat(PED));
    }

    #[test]
    fn the_pause_grows_with_each_failure() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        let mut now = ARRIVAL_WAIT;
        let mut waits = Vec::new();
        for _ in 0..RETRY_DELAYS.len() {
            assert_eq!(s.step(CAR, now, true, |_| true), Step::Seat(PED));
            let (f, ped) = s.failed(CAR, now);
            assert_eq!(ped, None, "the character is kept for the next try");
            let Failure::Retry { after } = f else { panic!("gave up too early: {f:?}") };
            waits.push(after);
            assert_eq!(s.step(CAR, now + after - 1, true, |_| true), Step::Wait);
            now += after;
        }
        assert_eq!(waits, RETRY_DELAYS);
        assert!(waits.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_tries_are_capped_and_the_gap_is_told_once() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        let mut now = ARRIVAL_WAIT;
        for d in RETRY_DELAYS {
            assert!(matches!(s.failed(CAR, now), (Failure::Retry { .. }, None)));
            now += d;
        }
        assert_eq!(s.step(CAR, now, true, |_| true), Step::Seat(PED));
        assert_eq!(s.failed(CAR, now), (Failure::GaveUp { first: true }, Some(PED)));
        assert_eq!(s.step(CAR, now + 1, true, |_| true), Step::Hold, "no new character for a car given up on");
        assert_eq!(s.len(), 0);
        // Later (the hold is over) the car may be tried again; giving up a second time is not told again.
        let later = now + GIVEN_UP_FOR;
        assert_eq!(s.step(CAR, later, true, |_| true), Step::Free);
        arrived_at(&mut s, later);
        for _ in 0..RETRY_DELAYS.len() {
            s.failed(CAR, later + 1);
        }
        assert_eq!(s.failed(CAR, later + 1), (Failure::GaveUp { first: false }, Some(PED)));
    }

    #[test]
    fn a_key_made_too_often_is_set_aside_for_a_while() {
        let mut s = Seating::new();
        let mut now = 0;
        for _ in 0..MAX_ARRIVALS {
            assert_eq!(s.arrived(CAR, VEH, PED, now), (Arrival::Accepted, None));
            s.seated(CAR);
            now += 10;
        }
        assert_eq!(s.arrived(CAR, VEH, PED, now), (Arrival::SetAside, None));
        assert_eq!(s.step(CAR, now + 1, true, |_| true), Step::Hold);
        assert_eq!(s.len(), 0, "a character set aside is not kept");
        assert_eq!(s.step(CAR, now + ASIDE_FOR, true, |_| true), Step::Free);
        assert_eq!(s.arrived(CAR, VEH, PED, now + ASIDE_FOR), (Arrival::Accepted, None));
    }

    #[test]
    fn arrivals_spread_over_time_are_not_a_loop() {
        let mut s = Seating::new();
        for i in 0..(MAX_ARRIVALS as u64 * 3) {
            assert_eq!(s.arrived(CAR, VEH, PED, i * ARRIVAL_WINDOW / 2), (Arrival::Accepted, None));
            s.seated(CAR);
        }
    }

    #[test]
    fn a_car_that_vanishes_while_waiting_seats_nobody() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        s.failed(CAR, 1);
        assert_eq!(s.step(CAR, 5, false, |_| true), Step::Drop(PED));
        assert_eq!(s.len(), 0);
        assert_eq!(s.step(CAR, 6, true, |_| true), Step::Free, "nothing is left behind");
    }

    #[test]
    fn a_car_that_vanishes_unseen_is_swept() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        assert_eq!(s.arrived(CAR + 1, VEH + 1, PED + 1, 0), (Arrival::Accepted, None));
        let gone = s.sweep(5, |v| v != VEH);
        assert_eq!(gone, vec![PED]);
        assert_eq!(s.len(), 1);
        assert_eq!(s.clear(), vec![PED + 1]);
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn a_character_gone_from_the_title_is_dropped_not_seated() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        assert_eq!(s.step(CAR, 50, true, |_| false), Step::Drop(PED));
    }

    #[test]
    fn a_second_arrival_for_a_waiting_key_hands_back_the_first() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        assert_eq!(s.arrived(CAR, VEH, PED + 7, 5), (Arrival::Accepted, Some(PED)));
        assert_eq!(s.len(), 1);
        assert_eq!(s.step(CAR, 5 + ARRIVAL_WAIT, true, |_| true), Step::Seat(PED + 7));
    }

    #[test]
    fn a_failure_for_an_unknown_key_changes_nothing() {
        let mut s = Seating::new();
        assert_eq!(s.failed(CAR, 3), (Failure::GaveUp { first: false }, None));
        assert_eq!(s.step(CAR, 4, true, |_| true), Step::Free);
    }

    #[test]
    fn clear_forgets_given_up_aside_and_arrivals() {
        let mut s = Seating::new();
        // Given up on.
        arrived_at(&mut s, 0);
        for _ in 0..=RETRY_DELAYS.len() {
            s.failed(CAR, 1);
        }
        assert_eq!(s.step(CAR, 2, true, |_| true), Step::Hold);
        // Set aside, another key.
        for i in 0..=MAX_ARRIVALS as u64 {
            s.arrived(CAR + 1, VEH, PED, i);
            s.seated(CAR + 1);
        }
        assert_eq!(s.step(CAR + 1, 10, true, |_| true), Step::Hold);
        arrived_at(&mut s, 3);
        let peds = s.clear();
        assert_eq!(peds, vec![PED]);
        assert_eq!(s.step(CAR, 11, true, |_| true), Step::Free);
        assert_eq!(s.step(CAR + 1, 11, true, |_| true), Step::Free);
        // The arrivals are forgotten too: the key is accepted again at once.
        for i in 0..MAX_ARRIVALS as u64 {
            assert_eq!(s.arrived(CAR + 1, VEH, PED, 12 + i).0, Arrival::Accepted);
            s.seated(CAR + 1);
        }
    }

    #[test]
    fn what_is_told_is_remembered_for_a_bounded_number_of_cars() {
        let mut s = Seating::new();
        for k in 0..(TOLD_KEPT as u64 + 5) {
            s.arrived(k, VEH, PED, 0);
            for _ in 0..RETRY_DELAYS.len() {
                s.failed(k, 1);
            }
            assert_eq!(s.failed(k, 1), (Failure::GaveUp { first: true }, Some(PED)));
        }
        assert!(s.told.len() <= TOLD_KEPT);
        // The oldest was forgotten: it is told again; the newest is not.
        s.arrived(0, VEH, PED, 5000);
        for _ in 0..RETRY_DELAYS.len() {
            s.failed(0, 5001);
        }
        assert_eq!(s.failed(0, 5001), (Failure::GaveUp { first: true }, Some(PED)));
        let last = TOLD_KEPT as u64 + 4;
        s.arrived(last, VEH, PED, 5000);
        for _ in 0..RETRY_DELAYS.len() {
            s.failed(last, 5001);
        }
        assert_eq!(s.failed(last, 5001), (Failure::GaveUp { first: false }, Some(PED)));
    }

    #[test]
    fn a_character_pending_too_long_is_swept_even_with_its_car_alive() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        assert!(s.sweep(PENDING_MAX - 1, |_| true).is_empty());
        assert_eq!(s.sweep(PENDING_MAX, |_| true), vec![PED]);
        assert!(!s.waiting());
    }

    #[test]
    fn a_car_without_a_driver_any_more_gives_back_its_character() {
        let mut s = Seating::new();
        arrived_at(&mut s, 0);
        assert_eq!(s.cancel(CAR), Some(PED));
        assert_eq!(s.cancel(CAR), None);
    }
}
