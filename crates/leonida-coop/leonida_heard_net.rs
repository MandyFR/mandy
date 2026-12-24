// What a guest heard of the host's street: the session's side, included into `coop.rs`. Written for Leonida.
//
// The host slowed down by what was lost of the guests' own places, which go the other way: a host whose line was full of what
// it sent did not see it. Now a guest says once a second how many of the host's packets came, up to which time, and how old
// they were ([`HeardPacket`]); the host knows how many it had sent by that time, and so what was lost, on the way that
// counts. A guest of an older version says nothing of it, and the host judges by the way there and back as before.

use menyoo_mp_proto::heard::HeardPacket;

/// Said this often by a guest, while places of the host's street come, and until so long after the last.
const HEARD_EVERY_MS: u64 = 1_000;
const HEARD_UNTIL_MS: u64 = 2_500;
/// A guest's word of it is good for so long.
const HEARD_GOOD_MS: u64 = 4_000;
/// The host's line is full when more than one packet in so many is lost, or when they come this much later than they did at
/// best: half as late again, and so many milliseconds.
const LOST_ONE_IN: u32 = 25;
const LATER_BY: (f32, f32) = (1.5, 40.0);
/// So many packets that did not come, more than half of all, and what is said a few times only may be among them.
const MISSED: u32 = 20;

/// A guest's count, and when a packet came and when it was said last.
#[derive(Debug, Default)]
struct Counts {
    came: u32,
    newest_ms: u32,
    came_ms: u64,
    said_ms: u64,
}

static COUNTS: Mutex<Counts> = Mutex::new(Counts { came: 0, newest_ms: 0, came_ms: 0, said_ms: 0 });

/// A packet was opened: one with places of the host's street has their time.
fn count_streets(at_ms: Option<u32>) -> Option<u32> {
    if let Some(at_ms) = at_ms {
        let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if counts.came == 0 || at_ms.wrapping_sub(counts.newest_ms) as i32 > 0 {
            counts.newest_ms = at_ms;
        }
        (counts.came, counts.came_ms) = (counts.came.wrapping_add(1), coop_now_ms());
    }
    at_ms
}

/// A guest says it, when it is time.
fn say_heard(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.mode != COOP_MODE_CLIENT || rt.peers.is_empty() {
        return;
    }
    let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let comes = counts.came != 0 && now_ms.saturating_sub(counts.came_ms) < HEARD_UNTIL_MS;
    if !comes || now_ms.saturating_sub(counts.said_ms) < HEARD_EVERY_MS {
        return;
    }
    counts.said_ms = now_ms;
    let (peer_id, came, newest_ms) = (rt.local_peer_id, counts.came, counts.newest_ms);
    drop(counts);
    let late_ms = streets_age_ms().min(u32::from(u16::MAX)) as u16;
    let drawn_ms = leonida_streets_drawn_late_ms().min(u32::from(u16::MAX)) as u16;
    send_raw_to_all_locked(rt, &HeardPacket { peer_id, came, newest_ms, late_ms, drawn_ms }.encode());
}

/// What the host keeps of one guest.
#[derive(Debug, Default)]
struct GuestHears {
    guest: u32,
    /// How many packets with places had been sent, by the time in them.
    sent: std::collections::VecDeque<(u32, u32)>,
    all_sent: u32,
    /// The last word, with how many had been sent by then, and when it came.
    last: Option<(HeardPacket, u32, u64)>,
    /// Between the last two words: how many were sent, and how many of those were lost.
    lately: (u32, u32),
    /// The least they were ever late, creeping up.
    best_late_ms: f32,
}

static GUESTS_HEAR: Mutex<Vec<GuestHears>> = Mutex::new(Vec::new());
/// The times of so many sendings are kept: ten seconds of them.
const SENDINGS_KEPT: usize = 1_000;

fn guests_hear() -> std::sync::MutexGuard<'static, Vec<GuestHears>> {
    GUESTS_HEAR.lock().unwrap_or_else(|e| e.into_inner())
}

impl GuestHears {
    fn sends(&mut self, at_ms: u32, packets: u32) {
        self.all_sent = self.all_sent.wrapping_add(packets);
        self.sent.push_back((at_ms, self.all_sent));
        if self.sent.len() > SENDINGS_KEPT {
            self.sent.pop_front();
        }
    }

    /// Whether most of what went to them since their word before did not come, and that was more than a hitch of the line.
    fn hears(&mut self, heard: HeardPacket, now_ms: u64) -> bool {
        if self.last.is_some_and(|(last, ..)| (heard.newest_ms.wrapping_sub(last.newest_ms) as i32) < 0) {
            return false;
        }
        let by_then = self.sent.iter().rev().find(|s| s.0.wrapping_sub(heard.newest_ms) as i32 <= 0).map(|s| s.1);
        let Some(by_then) = by_then else { return false };
        self.lately = (0, 0);
        if let Some((last, sent, _)) = self.last {
            // (Fewer than before: they count anew.)
            let (sent, came) = (by_then.wrapping_sub(sent), heard.came.wrapping_sub(last.came));
            self.lately = if came > sent.saturating_add(1_000) { (0, 0) } else { (sent, sent.saturating_sub(came)) };
        }
        let late = f32::from(heard.late_ms);
        self.best_late_ms = if self.best_late_ms == 0.0 { late } else { (self.best_late_ms * 1.01 + 0.1).min(late) };
        self.last = Some((heard, by_then, now_ms));
        self.lately.1 >= MISSED && self.lately.1 * 2 > self.lately.0
    }

    /// Whether what goes to them fills the line. `None`: they do not say.
    fn is_full(&self, now_ms: u64) -> Option<bool> {
        let (heard, ..) = self.last.filter(|l| now_ms.saturating_sub(l.2) < HEARD_GOOD_MS)?;
        let (sent, lost) = self.lately;
        let late = f32::from(heard.late_ms) > self.best_late_ms * LATER_BY.0 + LATER_BY.1;
        Some(late || lost >= 3 && lost * LOST_ONE_IN > sent)
    }
}

/// The time `at_ms` of places for a guest, or right after that of the last they were sent: of two of one time they keep the
/// first.
fn after_the_last(guest: u32, at_ms: u32) -> u32 {
    let all = guests_hear();
    let last = all.iter().find(|g| g.guest == guest).and_then(|g| g.sent.back()).map(|s| s.0);
    last.filter(|last| (0..250).contains(&(last.wrapping_sub(at_ms) as i32))).map_or(at_ms, |last| last.wrapping_add(1))
}

/// When what a guest was sent last was read.
#[cfg(test)]
pub(crate) fn leonida_sent_last(guest: u32) -> Option<u32> {
    guests_hear().iter().find(|g| g.guest == guest).and_then(|g| g.sent.back()).map(|s| s.0)
}

/// So many packets with places of this time went to a guest.
fn note_sent(guest: u32, at_ms: u32, packets: usize) {
    let mut all = guests_hear();
    let i = all.iter().position(|g| g.guest == guest).unwrap_or_else(|| {
        all.push(GuestHears { guest, ..GuestHears::default() });
        all.len() - 1
    });
    all[i].sends(at_ms, packets as u32);
}

fn hear_heard(rt: &CoopRuntime, heard: HeardPacket, now_ms: u64) {
    let mut all = guests_hear();
    all.retain(|g| rt.peers.iter().any(|p| p.peer_id == g.guest));
    let guest = heard.peer_id;
    let missed = all.iter_mut().find(|g| g.guest == guest).is_some_and(|g| g.hears(heard, now_ms));
    drop(all);
    if missed {
        note_they_missed_it(guest);
    }
}

/// By the guests' own words, whether the host's line is full: `None` if one of them says nothing of it.
fn guests_say_it_is_full(rt: &CoopRuntime, now_ms: u64) -> Option<bool> {
    let all = guests_hear();
    let there = all.iter().filter(|g| rt.peers.iter().any(|p| p.peer_id == g.guest));
    there.map(|g| g.is_full(now_ms)).try_fold(None, |any: Option<bool>, one| Some(Some(any.unwrap_or(false) | one?)))?
}

/// For the host's log: what a guest says of it, as a line's end.
pub(crate) fn leonida_what_they_heard(guest: u32) -> String {
    let all = guests_hear();
    let Some((g, (heard, ..))) = all.iter().find(|g| g.guest == guest).and_then(|g| Some((g, g.last?))) else {
        return "they do not say what came".to_owned();
    };
    let (sent, lost) = g.lately;
    let part = lost as f32 * 100.0 / sent.max(1) as f32;
    format!("they lost {part:.1}% of {sent} packets in the last second, which came {} ms late", heard.late_ms)
}

fn forget_heard() {
    *COUNTS.lock().unwrap_or_else(|e| e.into_inner()) = Counts::default();
    guests_hear().clear();
}

#[cfg(test)]
mod leonida_heard_tests {
    use super::*;

    /// The host sends five packets at each of thirty pictures a second; a part of them is lost, and the guest's word is on
    /// its way for a while: what was sent since is not taken for lost.
    #[test]
    fn the_host_knows_what_was_lost_on_its_own_way() {
        let run = |loses: fn(u32) -> bool, late: fn(u32) -> u16| {
            let (mut g, mut came) = (GuestHears { guest: 9, ..GuestHears::default() }, 0u32);
            let mut full = Vec::new();
            for picture in 0..600u32 {
                let at_ms = 4_294_960_000u32.wrapping_add(picture * 33);
                g.sends(at_ms, 5);
                came += (0..5).filter(|i| !loses(picture * 5 + i)).count() as u32;
                if picture % 30 == 29 {
                    // (Three pictures more go out before it is heard.)
                    (1..=3).for_each(|i| g.sends(at_ms.wrapping_add(i), 0));
                    let heard = HeardPacket { peer_id: 9, came, newest_ms: at_ms, late_ms: late(picture), drawn_ms: 0 };
                    g.hears(heard, u64::from(picture) * 33);
                    full.push(g.is_full(u64::from(picture) * 33).unwrap());
                }
            }
            (full.iter().filter(|f| **f).count(), g)
        };
        let (full, g) = run(|_| false, |_| 20);
        assert_eq!((full, g.lately), (0, (150, 0)), "nothing is lost, and what is on its way is not");
        let (full, g) = run(|i| i % 10 == 3, |_| 20);
        assert!(full >= 18 && (13..=17).contains(&g.lately.1), "{full} {:?}", g.lately);
        // One in a hundred is no full line; and all come later and later when it is, though none is lost.
        assert_eq!(run(|i| i % 100 == 3, |_| 20).0, 0);
        assert!(run(|_| false, |picture| 20 + (picture / 3) as u16).0 >= 10);
        // The way to them is cut for three seconds, and they are heard all along: they missed it, once.
        let (mut g, mut came, mut missed) = (GuestHears { guest: 9, ..GuestHears::default() }, 0u32, 0);
        for picture in 0..400u32 {
            let at_ms = 5_000 + picture * 33;
            g.sends(at_ms, 2);
            let cut = (100..190).contains(&picture);
            came += if cut { 0 } else { 2 };
            if picture % 30 == 29 && !cut {
                missed += u32::from(g.hears(HeardPacket { peer_id: 9, came, newest_ms: at_ms, late_ms: 20, drawn_ms: 0 }, u64::from(at_ms)));
            }
        }
        assert_eq!(missed, 1);
        // They went silent: it is not known any more.
        let (_, g) = run(|_| false, |_| 20);
        assert_eq!(g.is_full(600 * 33 + HEARD_GOOD_MS), None);
    }
}
