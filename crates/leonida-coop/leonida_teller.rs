// The thread that tells the guests of the host's street: included into `hook.rs`. Written for Leonida.
//
// What the title's thread read of a picture ([`Glance`]) goes to it, and all the rest is done there: who is told what, in
// which packets, and the sending. The title's thread hands a picture over and goes on; it never waits. When the thread is
// two pictures behind the next ones are put together ([`Glance::and_then`]) until it takes them: nothing is left out, and
// each thing is where it was read last.

use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};

/// A picture, for these guests; for none: the session has nobody any more.
type ForTheTeller = (Glance, Vec<crate::coop::FarGuest>);

/// So many pictures may wait for it.
const PICTURES_WAIT: usize = 2;

struct ToTheTeller {
    hands: SyncSender<ForTheTeller>,
    /// What it had no room for.
    kept: Option<Glance>,
}

static TO_THE_TELLER: Mutex<Option<ToTheTeller>> = Mutex::new(None);

/// `LEONIDA_ONLINE_TELLER=0`, on the host's PC: all is done on the title's thread.
fn tells_on_its_own() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    leonida_stays_on(&ON, "LEONIDA_ONLINE_TELLER")
}

impl Glance {
    /// This one and a later one as one: how things are by the later, where it says so.
    fn and_then(mut self, later: Self) -> Self {
        let Self { now_ms, at_ms, host, players, there, states, places, looked_us } = later;
        let news: std::collections::BTreeSet<u32> = places.iter().map(|p| p.number).collect();
        self.places.retain(|p| !news.contains(&p.number));
        self.places.extend(places);
        // (Where one was when its state was read is older than what came of its places since.)
        self.states.extend(states);
        self.there.extend(there);
        (self.now_ms, self.at_ms, self.host, self.players) = (now_ms, at_ms, host, players);
        self.looked_us = self.looked_us.max(looked_us);
        self
    }
}

/// Hands a picture to the thread, which begins with the first.
fn hand_to_the_teller(picture: Glance, guests: Vec<crate::coop::FarGuest>) {
    let mut to = TO_THE_TELLER.lock().unwrap_or_else(|e| e.into_inner());
    if to.is_none() {
        let (hands, takes) = sync_channel(PICTURES_WAIT);
        let begins = std::thread::Builder::new().name("leonida-streets".to_owned()).spawn(move || tell_the_guests(&takes));
        if let Err(e) = begins {
            tracing::warn!("online: no thread for the host's street ({e}): it is told from the title's");
            return tell_at_once(&picture, &guests);
        }
        *to = Some(ToTheTeller { hands, kept: None });
    }
    let Some(teller) = to.as_mut() else { return };
    let picture = match teller.kept.take() {
        Some(kept) => kept.and_then(picture),
        None => picture,
    };
    match teller.hands.try_send((picture, guests)) {
        Ok(()) => {}
        Err(TrySendError::Full((picture, _))) => teller.kept = Some(picture),
        // (It is gone, which it never should be: another begins with the next picture.)
        Err(TrySendError::Disconnected(_)) => *to = None,
    }
}

/// What the thread does: each picture as it comes, for as long as the game runs.
fn tell_the_guests(takes: &Receiver<ForTheTeller>) {
    while let Ok((picture, guests)) = takes.recv() {
        tell_at_once(&picture, &guests);
    }
}

/// Decides what each guest is told of a picture, and sends it.
fn tell_at_once(picture: &Glance, guests: &[crate::coop::FarGuest]) {
    let mut views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    if guests.is_empty() {
        *views = None;
        return;
    }
    let views = views.get_or_insert_with(|| Views { slow: 1.0, ..Views::default() });
    views.step(picture, guests);
    if let Some(line) = crate::coop::leonida_line() {
        views.line.now = line;
    }
    views.weigh(picture.looked_us, picture.now_ms);
    say_what_is_told(views, guests, picture.now_ms);
}

/// For a test with a session: `pictures` of a car that drives past the guest, one each 20 ms, by the thread.
#[cfg(test)]
pub(crate) fn leonida_hand_pictures_for_tests(guest: crate::coop::FarGuest, pictures: u32) {
    let turned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let from = hook_monotonic_ms();
    for i in 0..pictures {
        let at = [guest.at[0] + 10.0, guest.at[1] + 0.3 * i as f32, guest.at[2]];
        let place = PlaceRead { number: 77, at, turned, goes: [0.0, 15.0, 0.0], by_its_way: false };
        let (model, sort, state) = (11, SeenSort::Car, SeenState::default());
        let new = StateRead { place, entity: 0x20_0000, model, sort, state, drives: true, colours: [None; 2] };
        let picture = Glance {
            now_ms: from + u64::from(i) * 20,
            at_ms: crate::coop::leonida_now_ms(),
            host: guest.at,
            players: vec![guest.at],
            states: if i == 0 { vec![new] } else { Vec::new() },
            places: vec![place],
            ..Glance::default()
        };
        hand_to_the_teller(picture, vec![guest]);
        std::thread::sleep(Duration::from_millis(20));
    }
    hand_to_the_teller(Glance::default(), Vec::new());
}

#[cfg(test)]
mod leonida_teller_tests {
    use super::*;

    fn place(number: u32, x: f32, goes: f32) -> PlaceRead {
        PlaceRead { number, at: [x, 0.0, 0.0], turned: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], goes: [goes, 0.0, 0.0], by_its_way: false }
    }

    /// The thread is behind: of three pictures it gets one, with each thing where it was last, one that stopped in between
    /// too, and both rounds.
    #[test]
    fn pictures_that_wait_are_one_and_nothing_is_left_out() {
        let of = |ms: u64, places: Vec<PlaceRead>, there: Vec<(bool, Vec<u32>)>| Glance {
            now_ms: ms, at_ms: ms as u32, places, there, looked_us: ms as f32, ..Glance::default()
        };
        let first = of(16, vec![place(1, 1.0, 9.0), place(2, 5.0, 3.0)], vec![(true, vec![2])]);
        let second = of(33, vec![place(1, 1.2, 9.0), place(2, 5.1, 0.0)], vec![(false, vec![1])]);
        let third = of(50, vec![place(1, 1.4, 9.0)], vec![]);
        let one = first.and_then(second).and_then(third);
        let at: Vec<(u32, f32, f32)> = one.places.iter().map(|p| (p.number, p.at[0], p.goes[0])).collect();
        assert_eq!(at, [(2, 5.1, 0.0), (1, 1.4, 9.0)]);
        assert_eq!((one.now_ms, one.at_ms, one.there.len(), one.looked_us), (50, 50, 2, 50.0));
    }

    /// Pictures are handed over faster than they are told, and all of what they say comes out in the end.
    #[test]
    fn the_titles_thread_never_waits() {
        let (hands, takes) = sync_channel::<ForTheTeller>(PICTURES_WAIT);
        let mut teller = ToTheTeller { hands, kept: None };
        let began = Instant::now();
        for i in 0..200u32 {
            let picture = Glance { now_ms: u64::from(i), places: vec![place(i % 7, i as f32, 1.0)], ..Glance::default() };
            let picture = teller.kept.take().map_or(picture_of(i), |kept| kept.and_then(picture));
            if let Err(TrySendError::Full((picture, _))) = teller.hands.try_send((picture, Vec::new())) {
                teller.kept = Some(picture);
            }
        }
        assert!(began.elapsed() < std::time::Duration::from_millis(500));
        let mut last = std::collections::BTreeMap::new();
        for (picture, _) in takes.try_iter().chain(teller.kept.take().map(|p| (p, Vec::new()))) {
            last.extend(picture.places.iter().map(|p| (p.number, p.at[0])));
        }
        let expected: std::collections::BTreeMap<u32, f32> = (193..200u32).map(|i| (i % 7, i as f32)).collect();
        assert_eq!(last, expected);
    }

    fn picture_of(i: u32) -> Glance {
        Glance { now_ms: u64::from(i), places: vec![place(i % 7, i as f32, 1.0)], ..Glance::default() }
    }
}
