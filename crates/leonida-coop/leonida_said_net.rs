// What is said again until it must have come: included into `coop.rs`. Written for Leonida.
//
// What a player shows, what burns, who sits where: a word of it stands until the next, and one that is lost is not missed
// until then. Such a word was said three times when something changed, a tenth of a second apart, and then every two seconds
// or more: on a line that loses one packet in ten all three went now and then, and the others were two seconds behind. Now it
// goes with each update for half a second, four times a second until it is three seconds old, and then as each kind has it.
//
// It is how things are that is said, and never that something is to be done: heard again, it changes nothing.
//
// The others take so many packets a second from one player ([`RxClass::per_second`]) and a relay so many from each, and the
// places are among them. A place is not to be lost for a word: those have a room of their own ([`Room`]), and one there is no
// room for goes with a later update. What changed goes then as often as it did before, and no oftener: a fire that spreads is
// another at each update.

/// With each update until it is so old.
pub(crate) const SAID_WITH_EACH_MS: u64 = 500;
/// And then this often until it is so old.
const SAID_SOON_MS: u64 = 250;
pub(crate) const SAID_SOON_UNTIL_MS: u64 = 3_000;
/// An update that comes sooner than this after the last does not count as one: a game may have two hundred a second.
const SAID_APART_MS: u64 = 15;
/// What changed waits no longer than this after the last word, room or none.
const CHANGE_WAITS_MS: u64 = 50;
/// What there may be hundreds of, or goes in a packet of its own, is said again so long after it changed.
pub(crate) const SAID_AGAIN_AFTER_MS: [u64; 6] = [50, 150, 350, 750, 1_500, 3_000];

/// The room for what is said again, in milliseconds of it: a packet takes so much, and there is no more than that at once. Of
/// the six hundred a second a full street takes three hundred for one guest, four hundred as it comes, and the host's own
/// places sixty.
const PACKET_TAKES_MS: u64 = 12;
const ROOM_MOST_MS: u64 = 480;

#[derive(Debug)]
struct Room {
    left_ms: u64,
    at_ms: u64,
}

impl Room {
    const fn new() -> Self {
        Self { left_ms: ROOM_MOST_MS, at_ms: 0 }
    }

    fn at(&mut self, now_ms: u64) {
        self.left_ms = (self.left_ms + now_ms.saturating_sub(self.at_ms)).min(ROOM_MOST_MS);
        self.at_ms = now_ms;
    }

    /// Whether something may be said again that was said last `since_ms` ago. What was said just now leaves the last half to
    /// what waits for longer, and that the less the longer: so each has its turn.
    fn is_for(&self, since_ms: u64) -> bool {
        const LATELY_MS: u64 = 3 * SAID_APART_MS;
        self.left_ms >= (ROOM_MOST_MS / 2 * LATELY_MS / since_ms.max(LATELY_MS)).max(PACKET_TAKES_MS)
    }

    fn takes(&mut self, packets: usize) {
        self.left_ms = self.left_ms.saturating_sub(PACKET_TAKES_MS * packets as u64);
    }
}

/// For what is no word said again.
static ROOM_FOR_ALL: Room = Room::new();

/// The one room there is, as of now.
fn room_to_say_again(now_ms: u64) -> std::sync::MutexGuard<'static, Room> {
    static ROOM: Mutex<Room> = Mutex::new(Room::new());
    let mut room = ROOM.lock().unwrap_or_else(|e| e.into_inner());
    room.at(now_ms);
    room
}

/// When a word last changed, and when it was said last. 0: never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Said {
    changed_ms: u64,
    said_ms: u64,
}

/// `LEONIDA_ONLINE_SAID_OFTEN=0`: what changed is said three times, a tenth of a second apart, and then as each kind has it: as
/// before.
fn is_said_often() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_SAID_OFTEN")
}

impl Said {
    const NEVER: Self = Self { changed_ms: 0, said_ms: 0 };

    /// How often it is to be said by now, `later_ms` being how often once it is old.
    fn every_ms(&self, later_ms: u64, now_ms: u64) -> u64 {
        match now_ms.saturating_sub(self.changed_ms) {
            _ if self.changed_ms == 0 => later_ms,
            old_ms if !is_said_often() => if old_ms < 250 { 100 } else { later_ms },
            ..SAID_WITH_EACH_MS => SAID_APART_MS,
            ..SAID_SOON_UNTIL_MS => SAID_SOON_MS.min(later_ms),
            _ => later_ms,
        }
    }

    /// Whether it is to be said now; then it is taken to be. `changed`: it is another than was said.
    fn is_due(&mut self, changed: bool, later_ms: u64, now_ms: u64, room: &Room) -> bool {
        let since_ms = now_ms.saturating_sub(self.said_ms);
        let due = if changed {
            self.said_ms == 0 || since_ms >= CHANGE_WAITS_MS || since_ms >= SAID_APART_MS && room.is_for(since_ms)
        } else {
            since_ms >= self.every_ms(later_ms, now_ms) && room.is_for(since_ms)
        };
        if due {
            self.said_ms = now_ms.max(1);
            if changed {
                self.changed_ms = self.said_ms;
            }
        }
        due
    }

    /// Whether it changed, and that is so long ago.
    fn is_older_than(&self, ms: u64, now_ms: u64) -> bool {
        self.changed_ms != 0 && now_ms.saturating_sub(self.changed_ms) >= ms
    }
}

#[cfg(test)]
mod leonida_said_net_tests {
    use super::*;

    /// The times at which a word is said that changes at `changes` and is looked at every `frame_ms`.
    fn said(changes: &[u64], later_ms: u64, frame_ms: u64, until: u64) -> Vec<u64> {
        let (mut word, mut room) = (Said::NEVER, Room::new());
        let mut waits: Vec<u64> = Vec::new();
        (1_000..until)
            .step_by(frame_ms as usize)
            .filter(|ms| {
                room.at(*ms);
                waits.extend(changes.iter().filter(|c| (ms - frame_ms + 1..=*ms).contains(c)));
                let due = word.is_due(!waits.is_empty(), later_ms, *ms, &room);
                if due {
                    waits.clear();
                    room.takes(1);
                }
                due
            })
            .collect()
    }

    #[test]
    fn a_change_goes_with_each_update_then_four_times_a_second_then_as_ever() {
        let all = said(&[2_000], 2_000, 16, 12_000);
        let of = |from: u64, to: u64| all.iter().filter(|ms| (from..to).contains(*ms)).count();
        assert_eq!(all.iter().find(|ms| **ms >= 2_000), Some(&2_008), "at once");
        assert!((28..=32).contains(&of(2_000, 2_508)) && (9..=11).contains(&of(2_508, 5_008)), "{all:?}");
        assert!((3..=4).contains(&of(5_008, 12_000)), "{all:?}");
        // A game of two hundred and forty pictures a second says it no oftener than one of sixty.
        assert!(said(&[2_000], 2_000, 4, 2_500).len() <= 33);
        // What is over, and never said once it is old.
        let all = said(&[2_000], u64::MAX, 16, 60_000);
        assert!(all[0] == 2_008 && *all.last().unwrap() < 5_100, "{all:?}");
        assert!(said(&[], u64::MAX, 16, 60_000).is_empty(), "what never was is not said");
    }

    /// Six kinds that are other at each update, as a fire that spreads, for as long as they like: each goes as often as it did
    /// before, and all of them together leave a full street its room.
    #[test]
    fn what_is_other_at_each_update_leaves_the_places_their_room_as_well() {
        let mut words = [Said::NEVER; 6];
        let mut room = Room::new();
        let mut said = [0; 6];
        for ms in (1_000..11_000u64).step_by(16) {
            room.at(ms);
            for (word, said) in words.iter_mut().zip(&mut said) {
                if word.is_due(true, 2_000, ms, &room) {
                    room.takes(1);
                    *said += 1;
                }
            }
        }
        assert!(said.iter().all(|n| (150..=200).contains(n)) && said.iter().sum::<usize>() <= 1_250, "{said:?} in ten seconds");
    }

    /// Ten kinds that change all the time: what is new goes, and nothing is said again but what there is room for.
    #[test]
    fn what_is_said_again_leaves_the_places_their_room() {
        let mut words = [Said::NEVER; 10];
        let mut room = Room::new();
        let (mut waits, mut new, mut again) = ([false; 10], 0, [0; 10]);
        for ms in (1_000..11_000u64).step_by(16) {
            room.at(ms);
            for (i, word) in words.iter_mut().enumerate() {
                waits[i] |= (ms - 1_000) % 1_008 == 16 * i as u64;
                if word.is_due(waits[i], 2_000, ms, &room) {
                    room.takes(1);
                    let changed = std::mem::take(&mut waits[i]);
                    (new, again[i]) = (new + usize::from(changed), again[i] + usize::from(!changed));
                }
            }
        }
        let all: usize = again.iter().sum();
        assert!(new >= 90 && (new + all) / 10 <= 90, "{new} new, {all} again in ten seconds");
        assert!(again.iter().all(|n| *n > all / 40), "each has its turn: {again:?}");
    }
}
