// The thread that tells the guests of the host's street: included into `hook.rs`. Written for Leonida.
//
// What the title's thread read of a picture ([`Glance`]) goes to it, and all the rest is done there: who is told what, in
// which packets, and the sending. The title's thread hands a picture over and goes on; it never waits. When the thread is
// two pictures behind the next ones are put together ([`Glance::and_then`]) until it takes them: nothing is left out, and
// each thing is where it was read last.
//
// And it goes on when the title's thread does not: while the host's game loads, stalls or is held no picture comes, the
// guests drew everything on by its last speed, and what was on no list any more went. After a quarter of a second it says
// that everything stands where it was, which is so, and the list goes on.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};

/// A picture, for these guests; for none: the session has nobody any more.
type ForTheTeller = (Glance, Vec<crate::coop::FarGuest>);

/// So many pictures may wait for it.
const PICTURES_WAIT: usize = 2;
/// Without a picture for this long the host's game hangs; and for so long the thread goes on for it: a mission's film, in
/// which the host tells nothing of its streets, is to be over before they are the guest's own again.
const HANGS_MS: u64 = 250;
const HANGS_MOST_MS: u64 = 10_000;

struct ToTheTeller {
    hands: SyncSender<ForTheTeller>,
    /// What it had no room for.
    kept: Option<Glance>,
    /// Nor for the word that the session has nobody any more: that comes before whatever is of the next.
    over: bool,
}

/// It failed once: all is done on the title's thread from then on, where what fails ends the session and is cleaned up.
static TELLER_FAILED: AtomicBool = AtomicBool::new(false);

static TO_THE_TELLER: Mutex<Option<ToTheTeller>> = Mutex::new(None);

/// `LEONIDA_ONLINE_TELLER=0`, on the host's PC: all is done on the title's thread.
fn tells_on_its_own() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    leonida_stays_on(&ON, "LEONIDA_ONLINE_TELLER") && !TELLER_FAILED.load(Ordering::Acquire)
}

/// What the thread runs. A failure in it left the session's lock as nobody takes it any more, and everybody without a
/// session that still seemed to be there.
fn runs_the_teller(work: impl FnOnce()) {
    crate::lock::this_thread_can_wait();
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_ok() {
        return;
    }
    TELLER_FAILED.store(true, Ordering::Release);
    crate::coop::leonida_unpoison();
    tracing::error!("online: the thread that tells of the host's street failed: it is told from the title's from now on");
}

impl Glance {
    /// This one and a later one as one: how things are by the later, where it says so.
    fn and_then(mut self, later: Self) -> Self {
        let Self { now_ms, at_ms, host, players, there, states, places, looked_us } = later;
        let news: std::collections::BTreeSet<u32> = places.iter().map(|p| p.number).collect();
        self.places.retain(|p| !news.contains(&p.number));
        self.places.extend(places);
        // (One that came after a round was done is not on that round's list, and went with it.)
        for (people, there) in &mut self.there {
            there.extend(states.iter().filter(|s| (s.sort == SeenSort::Person) == *people).map(|s| s.place.number));
        }
        // (Where one was when its state was read is older than what came of its places since.)
        let news: std::collections::BTreeSet<u32> = states.iter().map(|s| s.place.number).collect();
        self.states.retain(|s| !news.contains(&s.place.number));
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
        let begins = std::thread::Builder::new().name("leonida-streets".to_owned()).spawn(move || runs_the_teller(|| tell_the_guests(&takes)));
        if let Err(e) = begins {
            tracing::warn!("online: no thread for the host's street ({e}): it is told from the title's");
            return tell_at_once(&picture, &guests);
        }
        *to = Some(ToTheTeller { hands, kept: None, over: false });
    }
    // (It is gone, which it never should be: another begins with the next picture.)
    if to.as_mut().is_some_and(|teller| !teller.takes(picture, guests)) {
        *to = None;
    }
}

impl ToTheTeller {
    /// Hands it a picture, or keeps it; false: the thread is gone.
    fn takes(&mut self, picture: Glance, guests: Vec<crate::coop::FarGuest>) -> bool {
        let nobody = guests.is_empty();
        if nobody {
            // (Nothing of the session that is over goes into the next.)
            (self.kept, self.over) = (None, true);
        }
        if self.over {
            match self.hands.try_send((Glance::default(), Vec::new())) {
                Ok(()) => self.over = false,
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => return false,
            }
        }
        if nobody {
            return true;
        }
        let picture = match self.kept.take() {
            Some(kept) => kept.and_then(picture),
            None => picture,
        };
        if self.over {
            self.kept = Some(picture);
            return true;
        }
        match self.hands.try_send((picture, guests)) {
            Ok(()) => true,
            Err(TrySendError::Full((picture, _))) => {
                self.kept = Some(picture);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

/// What the thread does: each picture as it comes, for as long as the game runs; and one of its own now and then while none
/// comes.
fn tell_the_guests(takes: &Receiver<ForTheTeller>) {
    // The last that came, without what it said, and when.
    let mut last: Option<(Glance, Vec<crate::coop::FarGuest>, Instant)> = None;
    let mut stood_ms = 0;
    loop {
        let next = match &last {
            Some(_) => takes.recv_timeout(Duration::from_millis(HANGS_MS / 5)),
            None => takes.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match next {
            Ok((picture, guests)) => {
                tell_at_once(&picture, &guests);
                let Glance { now_ms, at_ms, host, looked_us, .. } = picture;
                let as_it_was = Glance { now_ms, at_ms, host, looked_us, players: picture.players, ..Glance::default() };
                last = (!guests.is_empty()).then(|| (as_it_was, guests, Instant::now()));
                stood_ms = 0;
            }
            Err(RecvTimeoutError::Timeout) => {
                let Some((was, guests, since)) = &last else { continue };
                let passed = since.elapsed().as_millis() as u64;
                // (That nobody is left may be what the title's thread could not hand over.)
                let nobody = passed >= HANGS_MS && crate::coop::leonida_far_guests().is_some_and(|there| there.is_empty());
                if nobody || passed > HANGS_MOST_MS {
                    if nobody {
                        *VIEWS.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    last = None;
                } else if passed >= stood_ms + HANGS_MS {
                    stood_ms = passed;
                    tell_at_once(&while_it_hangs(was, passed), guests);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// A picture of a game that shows none, `passed` ms after the last: everything stands where it was.
fn while_it_hangs(was: &Glance, passed: u64) -> Glance {
    let views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    Glance {
        now_ms: was.now_ms + passed,
        at_ms: was.at_ms.wrapping_add(passed as u32),
        host: was.host,
        players: was.players.clone(),
        places: views.as_ref().map_or_else(Vec::new, Views::come_to_a_stand),
        looked_us: was.looked_us,
        ..Glance::default()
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

/// For a test with a session: `pictures` of a car that drives past the guest, one each 20 ms or as soon as the thread has told
/// of the one before, on a PC that is slow at it; and after half of them the host's game hangs for `hangs_ms`.
#[cfg(test)]
pub(crate) fn leonida_hand_pictures_for_tests(guest: crate::coop::FarGuest, pictures: u32, hangs_ms: u64) {
    let turned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let from = hook_monotonic_ms();
    for i in 0..pictures {
        let hung_ms = if i >= pictures / 2 { hangs_ms } else { 0 };
        if i == pictures / 2 {
            std::thread::sleep(Duration::from_millis(hangs_ms));
        }
        let at = [guest.at[0] + 10.0, guest.at[1] + 0.3 * i as f32, guest.at[2]];
        let place = PlaceRead { number: 77, at, turned, goes: [0.0, 15.0, 0.0], by_its_way: false };
        let (model, sort, state, at_ms) = (11, SeenSort::Car, SeenState::default(), crate::coop::leonida_now_ms());
        let new = StateRead { place, entity: 0x20_0000, model, sort, state, drives: true };
        let picture = Glance {
            now_ms: from + u64::from(i) * 20 + hung_ms,
            at_ms,
            host: guest.at,
            players: vec![guest.at],
            states: if i == 0 { vec![new] } else { Vec::new() },
            places: vec![place],
            ..Glance::default()
        };
        hand_to_the_teller(picture, vec![guest]);
        std::thread::sleep(Duration::from_millis(20));
        let told = || crate::coop::leonida_sent_last(guest.id).is_some_and(|last| last.wrapping_sub(at_ms) as i32 >= 0);
        (0..100).take_while(|_| !told()).for_each(|_| std::thread::sleep(Duration::from_millis(5)));
    }
    hand_to_the_teller(Glance::default(), Vec::new());
}

/// Every guest is told as much of a street as there is, `ms` long, at sixty pictures a second: 220 cars that all go and 120
/// people, as the teller tells it, those behind a relay in what it leaves them.
#[cfg(test)]
pub(crate) fn leonida_tell_a_full_street_for_tests(at: [f32; 3], ms: u64) {
    let one = |net_id: u32, is_veh: bool, moved: f32| crate::coop::WorldSyncEntity {
        net_id,
        is_veh,
        model_hash: 7 + u64::from(net_id % 9),
        pos: [at[0] + (net_id % 40) as f32 * 7.0 + moved, at[1] + (net_id / 40) as f32 * 9.0, at[2]],
        vel: [9.0, 0.0, 0.0],
        ..Default::default()
    };
    let (began, mut relay, mut i) = (Instant::now(), RelayRoom::default(), 0u64);
    while began.elapsed() < Duration::from_millis(ms) {
        let moved = i as f32 * 0.15;
        let news = crate::coop::StreetNews {
            cars: (1..=220).map(|id| one(id, true, moved)).collect(),
            people: (1_001..=1_120).map(|id| one(id, false, moved)).collect(),
            // (How the cars stand, and four times a second the list of all that is there.)
            turned: (1..=220).map(|id| (id, [3.0, -1.0])).collect(),
            named: (i % 15 == 0).then(|| ((1..=440).collect(), (1_001..=1_280).collect(), true)),
            stands: Some(([at[0] as i32, at[1] as i32], 450)),
            ..Default::default()
        };
        if let Some(guests) = crate::coop::leonida_far_guests() {
            let by_relay = crate::coop::leonida_by_relay();
            relay.each(&guests, &by_relay, hook_monotonic_ms(), |g| crate::coop::leonida_tell_streets(g.id, &news).unwrap_or(0));
        }
        i += 1;
        std::thread::sleep((began + Duration::from_micros(16_667 * i)).saturating_duration_since(Instant::now()));
    }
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
        let mut teller = ToTheTeller { hands, kept: None, over: false };
        let began = Instant::now();
        for i in 0..200u32 {
            assert!(teller.takes(picture_of(i), vec![A_GUEST]));
        }
        assert!(began.elapsed() < std::time::Duration::from_millis(500));
        let mut last = std::collections::BTreeMap::new();
        for (picture, _) in takes.try_iter().chain(teller.kept.take().map(|p| (p, Vec::new()))) {
            last.extend(picture.places.iter().map(|p| (p.number, p.at[0])));
        }
        let expected: std::collections::BTreeMap<u32, f32> = (193..200u32).map(|i| (i % 7, i as f32)).collect();
        assert_eq!(last, expected);
    }

    const A_GUEST: crate::coop::FarGuest = crate::coop::FarGuest { id: 9, at: [0.0; 3], room: 600, all: None };

    /// The session is over while the thread is two pictures behind: it hears of that all the same, before anything of the
    /// next session, and nothing of the last goes into that one.
    #[test]
    fn a_session_that_ends_while_the_thread_is_behind_is_over_for_it_too() {
        let (hands, takes) = sync_channel::<ForTheTeller>(PICTURES_WAIT);
        let mut teller = ToTheTeller { hands, kept: None, over: false };
        (0..4).for_each(|i| assert!(teller.takes(picture_of(i), vec![A_GUEST])));
        assert!(teller.takes(Glance::default(), Vec::new()));
        assert!(teller.takes(picture_of(5), vec![A_GUEST]), "another begins, and it is as far behind");
        let got = |takes: &Receiver<ForTheTeller>| -> Vec<(bool, Vec<u32>)> {
            takes.try_iter().map(|(picture, guests)| (guests.is_empty(), picture.places.iter().map(|p| p.number).collect())).collect()
        };
        assert_eq!(got(&takes), [(false, vec![0]), (false, vec![1])]);
        assert!(teller.takes(picture_of(6), vec![A_GUEST]));
        assert_eq!(got(&takes), [(true, vec![]), (false, vec![5, 6])]);
        drop(takes);
        assert!(!teller.takes(picture_of(7), vec![A_GUEST]), "it is gone");
    }

    /// A car that came right after a round of all cars was done: put together with the picture of the round it was taken for
    /// one that went.
    #[test]
    fn one_that_came_after_a_round_is_there_still() {
        let state = |number: u32, sort: SeenSort, x: f32| StateRead {
            place: place(number, x, 0.0), entity: u64::from(number), model: 11, sort, state: SeenState::default(), drives: false,
        };
        let round = Glance { there: vec![(false, vec![1]), (true, vec![2])], states: vec![state(1, SeenSort::Car, 1.0)], ..Glance::default() };
        let after = Glance { states: vec![state(3, SeenSort::Car, 3.0), state(4, SeenSort::Person, 4.0), state(1, SeenSort::Car, 1.5)], ..Glance::default() };
        let one = round.and_then(after);
        assert_eq!(one.states.len(), 3, "each once");
        let mut views = Views { slow: 1.0, ..Views::default() };
        views.take(&Glance { states: vec![state(2, SeenSort::Person, 2.0), state(5, SeenSort::Car, 5.0)], ..Glance::default() });
        views.take(&one);
        let there: Vec<(u32, f32)> = views.known.iter().map(|(n, k)| (*n, k.place.at[0])).collect();
        assert_eq!(there, [(1, 1.5), (2, 2.0), (3, 3.0), (4, 4.0)]);
    }

    /// What fails in the thread does not leave a session nobody can use: the lock is free, and the title's thread goes on.
    #[test]
    fn a_thread_that_fails_leaves_the_session_and_the_work() {
        let fails = || runs_the_teller(|| crate::coop::leonida_fails_with_the_session_for_tests());
        std::thread::spawn(fails).join().unwrap();
        let (on_its_own, there) = (tells_on_its_own(), crate::coop::leonida_line().is_some());
        TELLER_FAILED.store(false, Ordering::Release);
        assert!(!on_its_own && there);
    }

    fn picture_of(i: u32) -> Glance {
        Glance { now_ms: u64::from(i), places: vec![place(i % 7, i as f32, 1.0)], ..Glance::default() }
    }
}
