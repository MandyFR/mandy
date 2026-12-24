// What a guest sees of the host's streets stays there: included into `hook.rs`, after `leonida_pinned.rs`. Written for Leonida.
//
// The title keeps a street around its own player, and takes away what is far from them, or behind them. It knows nothing of a
// friend who stands two hundred metres on and looks at that very street: what it gives up there vanishes before their eyes, for
// they have what the host has. Of a full street that is some forty cars a minute within two hundred metres of the friend.
//
// The title never takes away an entity of the sort that stays (its judge of that has nothing more to ask then). So what is near
// a guest is of that sort for as long as it is near one, as whom they fight is already (`hold_for_the_guests`), and is what it was
// before once it is not. With a vehicle goes whoever sits in it: the title takes a driver away whatever becomes of their car,
// which would stand there with nobody in it.

/// This near to a guest a vehicle is held, and somebody on foot; and until it is this much farther.
const SEEN_FROM_M: [f32; 2] = [200.0, 70.0];
const SEEN_ON: f32 = 1.25;
/// So many of each at the most, the nearest first: the title makes others for those it does not count any more, and has room
/// for some hundreds.
const SEEN_MOST: [usize; 2] = [70, 40];
/// The streets are looked through for them this often.
const SEEN_EVERY_MS: u64 = 250;
const SEATS_HELD: i32 = 6;

/// One of the host's own: whether it is a vehicle, the entity, and the title's number.
type OneOfTheHosts = (bool, u64, u32);

#[derive(Debug, Default)]
struct SeenByGuests {
    ms: u64,
    /// Those that are to be held.
    hold: Vec<OneOfTheHosts>,
    /// All that were near a guest at that look, held or not: what is not there at the next was taken away before them.
    near: Vec<OneOfTheHosts>,
    said_ms: u64,
    went: [u32; 2],
    most: usize,
}

static SEEN_BY_GUESTS: Mutex<Option<SeenByGuests>> = Mutex::new(None);

/// `LEONIDA_ONLINE_HOLD_SEEN=0`: the host's title takes away what it will, whoever sees it.
fn what_is_seen_is_held() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_HOLD_SEEN")
}

/// Who and what is to be held for the guests at `guests`, for they see it, `had` being held for that already; and all that is
/// near one of them.
fn seen_by(base: u64, rvas: &RvaTable, host: [f32; 3], guests: &[[f32; 3]], had: &[OneOfTheHosts]) -> (Vec<OneOfTheHosts>, Vec<OneOfTheHosts>) {
    let all: Vec<OneOfTheHosts> = {
        let map = COOP_WS_HOST_NET_MAP.lock().unwrap_or_else(|e| e.into_inner());
        map.as_ref().map_or_else(Vec::new, |map| map.values().copied().collect())
    };
    let mut near_one: Vec<(f32, OneOfTheHosts)> = all
        .into_iter()
        .filter(|(_, entity, number)| *entity > 0x10000 && entity_number(rvas, *entity) == *number)
        .filter_map(|one| {
            let (_, _, _, at) = trainer::read_entity_basis_and_pos(one.1, rvas)?;
            let away = guests.iter().map(|g| on_the_map(*g, at)).fold(f32::INFINITY, f32::min);
            let farthest = SEEN_FROM_M[usize::from(!one.0)] * if had.contains(&one) { SEEN_ON } else { 1.0 };
            (away < farthest && !near(at, host, HELD_FROM_M)).then_some((away, one))
        })
        .collect();
    near_one.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.2.cmp(&b.1.2)));
    let mut hold = Vec::new();
    for (i, most) in SEEN_MOST.into_iter().enumerate() {
        for (_, one) in near_one.iter().filter(|(_, one)| usize::from(!one.0) == i).take(most) {
            hold.push(*one);
            if one.0 && vehicle_is_all_there(base, rvas, one.1, one.2) {
                let sits = (0..SEATS_HELD).filter_map(|seat| read_veh_seat_ped_safe(base, rvas, one.1, seat));
                hold.extend(sits.map(|ped| (false, ped, entity_number(rvas, ped))));
            }
        }
    }
    hold.sort_unstable();
    hold.dedup();
    (hold, near_one.into_iter().map(|(_, one)| one).collect())
}

/// As a host, at each update: those to hold because a guest sees them. Looked for now and then.
fn held_for_they_are_seen(base: u64, rvas: &RvaTable, host: [f32; 3], now_ms: u64) -> Vec<OneOfTheHosts> {
    let mut seen = SEEN_BY_GUESTS.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    if now_ms.saturating_sub(seen.ms) < SEEN_EVERY_MS && seen.ms != 0 {
        return seen.hold.clone();
    }
    // (The session is held by another thread: as they were.)
    let Some(guests) = crate::coop::leonida_far_guests() else { return seen.hold.clone() };
    let guests: Vec<[f32; 3]> = guests.iter().map(|g| g.at).collect();
    note_what_went(base, rvas, seen, now_ms);
    let (hold, near_one) = if guests.is_empty() { Default::default() } else { seen_by(base, rvas, host, &guests, &seen.hold) };
    seen.most = seen.most.max(hold.len());
    (seen.ms, seen.near) = (now_ms.max(1), near_one);
    seen.hold = if what_is_seen_is_held() { hold } else { Vec::new() };
    seen.hold.clone()
}

/// What was near a guest at the last look and is not there any more was taken away before their eyes: counted, and said.
fn note_what_went(base: u64, rvas: &RvaTable, seen: &mut SeenByGuests, now_ms: u64) {
    for one in &seen.near {
        let pool = if one.0 { rvas.vehicle_pool } else { rvas.ped_pool };
        if entity_number(rvas, one.1) != one.2 || !trainer::is_entity_live_in_pool(base, rvas, pool, one.1) {
            seen.went[usize::from(!one.0)] += 1;
        }
    }
    if now_ms.saturating_sub(seen.said_ms) >= 10_000 {
        let [cars, people] = std::mem::take(&mut seen.went);
        let most = std::mem::take(&mut seen.most);
        if seen.said_ms != 0 && most + (cars + people) as usize > 0 {
            tracing::info!(
                target: "leonida_coop::meter",
                "online, what the guests see of these streets: {most} held for them at most in the last 10 s{}; the title took {cars} vehicles away \
                 within {:.0} m of one of them all the same, and {people} people within {:.0} m",
                if what_is_seen_is_held() { "" } else { " if they were (LEONIDA_ONLINE_HOLD_SEEN=0)" },
                SEEN_FROM_M[0],
                SEEN_FROM_M[1],
            );
        }
        seen.said_ms = now_ms.max(1);
    }
}

/// The session is over.
fn forget_what_is_seen() {
    *SEEN_BY_GUESTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod leonida_seen_by_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    extern "system" fn set_kind(ped: u64, kind: u32) {
        fake_title::set_kind(ped, kind);
    }

    /// Sixty cars with somebody at the wheel drive up and down a street of four hundred metres, the host stands at its one end,
    /// and a guest in its middle. The title goes by its rule: what is farther than 120 m from its player goes, unless it is of
    /// the sort that stays; and a driver goes whatever their car is. How many went before the guest's eyes, how many cars stood
    /// there without their driver, and of what sort all are after the guest left.
    fn a_minute(holds: bool) -> (usize, usize, Vec<u8>) {
        let mut t = title();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let guest = [HERE[0] + 200.0, HERE[1], HERE[2]];
        let ambient = |one: u64| (fake_title::set_kind(one, 5), fake_title::set_model(one, 11), one).2;
        let mut cars: Vec<(u64, u64, f32)> = (0..60)
            .map(|i| {
                let car = ambient(t.make(Kind::Vehicle, [HERE[0] + 6.0 * i as f32, HERE[1] + (i % 2) as f32 * 4.0, HERE[2]]));
                let driver = ambient(t.make(Kind::Ped, HERE));
                t.sit(driver, car, 0);
                (car, driver, if i % 2 == 0 { 9.0 } else { -9.0 })
            })
            .collect();
        let (mut went, mut empty, mut had) = (0, 0, Vec::new());
        for ms in (0..60_000u64).step_by(250) {
            for (car, _, goes) in &mut cars {
                let at = fake_title::place(*car);
                if !(0.0..=400.0).contains(&(at[0] - HERE[0])) {
                    *goes = -*goes;
                }
                fake_title::set_place(*car, [at[0] + *goes * 0.25, at[1], at[2]]);
            }
            cars.iter().filter(|c| t.live(c.1)).for_each(|c| fake_title::set_place(c.1, fake_title::place(c.0)));
            let map = cars.iter().map(|c| (fake_title::number(c.0), (true, c.0, fake_title::number(c.0))));
            *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map.collect());
            let guests: &[[f32; 3]] = if ms < 55_000 { &[guest] } else { &[] };
            had = if holds { seen_by(BASE, &t.table, HERE, guests, &had).0 } else { Vec::new() };
            hold_these(BASE, &t.table, HERE, &[], &had);
            // The title's turn.
            cars.retain(|(car, driver, _)| {
                let at = fake_title::place(*car);
                let far = on_the_map(at, HERE) > 120.0;
                let goes = |one: u64| far && !matches!(read_entity_pop_type(one, &t.table), 6 | 7);
                let seen = ms < 55_000 && on_the_map(at, guest) < 150.0;
                if goes(*car) {
                    went += usize::from(seen);
                    fake_title::remove(*driver);
                    fake_title::remove(*car);
                    return false;
                }
                if goes(*driver) {
                    empty += usize::from(seen);
                    fake_title::remove(*driver);
                }
                true
            });
        }
        let sorts = cars.iter().flat_map(|c| [c.0, c.1]).filter(|one| t.live(*one)).map(|one| read_entity_pop_type(one, &t.table)).collect();
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        (went, empty, sorts)
    }

    #[test]
    fn what_a_guest_sees_is_not_taken_away_before_them() {
        let (went, ..) = a_minute(false);
        assert!(went > 20, "the title's rule: {went}");
        let (went, empty, sorts) = a_minute(true);
        assert_eq!((went, empty), (0, 0), "before the guest's eyes, and cars without their driver");
        // The guest left: all is the title's again, and what is far from the host is gone.
        assert!(!sorts.is_empty() && sorts.iter().all(|sort| *sort == 5), "{sorts:?}");
    }
}
