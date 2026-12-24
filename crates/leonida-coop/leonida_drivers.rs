// Who sits at the wheel of the host's cars: included into `hook.rs`. Written for Leonida.
//
// The engine put a driver into sixteen cars of the host's at the most, whichever came first of those within 75 m, one every
// ten updates. A guest is told of 120 cars now, of which some forty drive within sight of who is in them: the others went
// about with nobody in them. And all the drivers were one and the same person.
//
// Here the nearest have one ([`who_has_a_driver`]): as many as drive within 150 m in a busy street, as counted in the real
// game (3 within 50 m, 16 to 100, 25 to 150), from as near as somebody behind a windscreen is still to be made out. They
// are not the host's very people, which are not told, but one that this game has loaded for the passers-by around, and not
// the same for each car ([`Drivers::model_for`]).
//
// Further away a car has nobody in it, as the title itself has it: the traffic it drives without its being in the physics
// has nobody at the wheel at the host's either.

/// The most drivers. `LEONIDA_ONLINE_DRIVERS` says another number.
const DRIVERS_MOST: usize = 44;
/// From how near a car is given one, and how far it keeps it, in metres on the map.
const DRIVER_FROM_M: f32 = 130.0;
const DRIVER_UNTIL_M: f32 = 160.0;
/// A car that has one already counts this much nearer: two that change places do not change drivers.
const DRIVER_HAD_NEARER_M: f32 = 25.0;
/// One is asked for no sooner than this many updates after the last.
const DRIVER_EVERY: u64 = 4;
/// Places of the title's for people that are left alone: its own passers-by, and what a script makes.
const PEOPLE_LEFT: usize = 80;
/// So many different faces.
const FACES_MOST: usize = 12;

fn drivers_asked() -> usize {
    static ASKED: OnceLock<usize> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let said = std::env::var("LEONIDA_ONLINE_DRIVERS").ok().and_then(|v| v.trim().parse::<usize>().ok());
        said.inspect(|n| tracing::info!("online: LEONIDA_ONLINE_DRIVERS={n}")).unwrap_or(DRIVERS_MOST).min(120)
    })
}

/// One of the host's cars that has a driver there.
#[derive(Clone, Copy, Debug)]
struct DrivenCar {
    net_id: u32,
    veh: u64,
    away: f32,
    /// It has one here.
    has: bool,
}

/// Of the host's cars those that are to have a driver here, and those that lose theirs.
fn who_has_a_driver(cars: &[DrivenCar], most: usize) -> (Vec<u32>, Vec<u64>) {
    let mut near: Vec<(f32, &DrivenCar)> = cars
        .iter()
        .filter(|c| c.away <= if c.has { DRIVER_UNTIL_M } else { DRIVER_FROM_M })
        .map(|c| (if c.has { c.away - DRIVER_HAD_NEARER_M } else { c.away }, c))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(most);
    let to_have: Vec<u32> = near.into_iter().map(|(_, c)| c.net_id).collect();
    let lose = cars.iter().filter(|c| c.has && !to_have.contains(&c.net_id)).map(|c| c.veh).collect();
    (to_have, lose)
}

/// What one update does about them.
#[derive(Debug, Default)]
struct Drivers {
    to_have: Vec<u32>,
    lose: Vec<u64>,
    most: usize,
    /// Of whom there is one in this game now: passers-by who may drive.
    faces: Vec<u64>,
}

impl Drivers {
    /// Who drives car `net_id`: always the same as long as the same people are around.
    fn model_for(&self, net_id: u32) -> Option<u64> {
        let which = (net_id.wrapping_mul(0x9E37_79B9) >> 16) as usize;
        self.faces.get(which % self.faces.len().max(1)).copied()
    }
}

/// Who drives which car, from when one was first asked for, and when that was used last. The title takes some updates to
/// make somebody, and one made for another face than the one wanted by then is thrown away: the people around change all
/// the time, and there would be no driver at all.
static FACE_OF: Mutex<Vec<(u32, u64, u64)>> = Mutex::new(Vec::new());
/// The session is over.
pub(crate) fn leonida_forget_faces() {
    FACE_OF.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// In updates: a car that gets its driver back within this gets the same one.
const FACE_KEPT: u64 = 3_600;

/// The model of the driver of car `net_id`, or what `other` finds when there is nobody around to take one from (0: nobody).
fn face_of(drivers: &Drivers, net_id: u32, tick: u64, other: impl FnOnce() -> u64) -> u64 {
    let mut faces = FACE_OF.lock().unwrap_or_else(|e| e.into_inner());
    faces.retain(|f| tick.saturating_sub(f.2) < FACE_KEPT);
    if let Some(one) = faces.iter_mut().find(|f| f.0 == net_id) {
        one.2 = tick;
        return one.1;
    }
    let model = drivers.model_for(net_id).unwrap_or_else(other);
    if model != 0 {
        faces.push((net_id, model, tick));
    }
    model
}

/// How many there may be: as many as asked, fewer when this game labours at the host's things or has little room for people.
fn drivers_there_may_be(asked: usize, here: usize, (taken, room): (u32, u32), part: f32) -> usize {
    let left = if room == 0 { usize::MAX } else { (here + room.saturating_sub(taken) as usize).saturating_sub(PEOPLE_LEFT) };
    ((asked as f32 * part.clamp(0.0, 1.0)).ceil() as usize).min(left)
}

fn drivers_wanted(
    base: u64,
    rvas: &RvaTable,
    slots: &[CoopWorldSyncSlot],
    player: [f32; 3],
    may_drive: impl Fn(u64) -> bool,
) -> Drivers {
    let seated: Vec<u64> = COOP_WS_DRIVER_PEDS.try_lock().map(|all| all.iter().map(|d| d.1).collect()).unwrap_or_default();
    let driven = |s: &CoopWorldSyncSlot| s.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0;
    // (The host's got out: so does the one here, wherever the car is.)
    let cars: Vec<DrivenCar> = slots
        .iter()
        .filter(|s| s.is_veh && s.ent_ptr > 0x10000)
        .map(|s| DrivenCar {
            net_id: s.net_id,
            veh: s.ent_ptr,
            away: if driven(s) { on_the_map(s.target_pos, player) } else { f32::INFINITY },
            has: seated.contains(&s.ent_ptr),
        })
        .collect();
    let part = BROUGHT.lock().unwrap_or_else(|e| e.into_inner()).part;
    let most = drivers_there_may_be(drivers_asked(), seated.len(), census_room(base, rvas, rvas.ped_pool), part);
    // (No more of them while scripts hold too much: `leonida_all.rs`.)
    let most = if held_stops(base, rvas)[1] { most.min(seated.len()) } else { most };
    let (to_have, lose) = who_has_a_driver(&cars, most);
    let mut faces: Vec<u64> = Vec::new();
    if cars.iter().any(|c| !c.has && to_have.contains(&c.net_id)) {
        for slot in slots.iter().filter(|s| !s.is_veh && s.ent_ptr > 0x10000 && !s.last_dead && !s.is_mission) {
            if faces.len() < FACES_MOST && !faces.contains(&slot.model_hash) && may_drive(slot.model_hash) {
                faces.push(slot.model_hash);
            }
        }
        // (Slots come and go in any order.)
        faces.sort_unstable();
    }
    Drivers { to_have, lose, most, faces }
}

/// Whether one of the host's passers-by may stand for a driver: no animal, no player, nobody of a story, no police.
fn is_an_ordinary_driver(rvas: &RvaTable, model: u64, own_model: u64, players: &[u64]) -> bool {
    use crate::names::PedSkinGroup::{Animal, LawAndService, Player, StoryMission};
    let (one, other) = (rvas.protag_model_hash_0, rvas.protag_model_hash_1);
    !should_exclude_world_sync_ped_model(model, false, one, other, own_model, players)
        && crate::names::lookup_ped(model).is_none_or(|entry| {
            !matches!(crate::names::classify_ped_entry(&entry, false), Animal | Player | StoryMission | LawAndService)
        })
}

#[cfg(test)]
mod leonida_drivers_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn car(net_id: u32, away: f32, has: bool) -> DrivenCar {
        DrivenCar { net_id, veh: 0x10_0000 + u64::from(net_id), away, has }
    }

    /// The street that was counted in the real game: every car that drives where its driver can be made out has one.
    #[test]
    fn whoever_is_near_enough_to_be_seen_has_a_driver() {
        let rings = [(3, 25.0), (16, 75.0), (25, 125.0), (78, 220.0)];
        let mut street = Vec::new();
        for (n, away) in rings {
            (0..n).for_each(|_| street.push(car(street.len() as u32 + 1, away, false)));
        }
        let (to_have, lose) = who_has_a_driver(&street, DRIVERS_MOST);
        assert_eq!((to_have.len(), lose.len()), (44, 0));
        assert!(to_have.iter().all(|id| *id <= 44));
        // With room for sixteen it is the nearest, and not whichever comes first.
        street.reverse();
        assert!(who_has_a_driver(&street, 16).0.iter().all(|id| *id <= 19));
    }

    #[test]
    fn a_driver_stays_at_the_edge_and_goes_when_it_is_far_or_somebody_nearer_needs_the_place() {
        assert_eq!(who_has_a_driver(&[car(1, 150.0, true), car(2, 150.0, false)], 9), (vec![1], vec![]));
        assert_eq!(who_has_a_driver(&[car(1, 170.0, true)], 9), (vec![], vec![0x10_0001]));
        // One place for two: not to and fro as they pass each other.
        let two = |a: f32, b: f32| who_has_a_driver(&[car(1, a, true), car(2, b, false)], 1).0;
        assert_eq!([two(50.0, 40.0), two(50.0, 20.0)], [vec![1], vec![2]]);
        assert_eq!(who_has_a_driver(&[car(1, 50.0, true)], 0), (vec![], vec![0x10_0001]));
    }

    #[test]
    fn there_are_fewer_when_the_game_labours_or_is_full() {
        assert_eq!(drivers_there_may_be(44, 0, (300, 600), 1.0), 44);
        assert_eq!(drivers_there_may_be(44, 0, (300, 600), 0.5), 22);
        // Thirty here and ten places left beside those left alone: they stay, and ten more may come.
        assert_eq!(drivers_there_may_be(44, 30, (510, 600), 1.0), 40);
        assert_eq!(drivers_there_may_be(44, 30, (590, 600), 1.0), 0);
        assert_eq!(drivers_there_may_be(44, 0, (0, 0), 1.0), 44, "a pool that cannot be read");
    }

    #[test]
    fn they_are_not_all_the_same_person() {
        let t = title();
        t.player(HERE);
        COOP_WS_DRIVER_PEDS.lock().unwrap().clear();
        let mut slots = Vec::new();
        for i in 0..20u32 {
            let mut slot = leonida_streets_tests::slot(i + 1, [HERE[0] + 5.0 * i as f32, HERE[1], HERE[2]]);
            slot.is_veh = i < 12;
            slot.ent_ptr = t.make(if i < 12 { Kind::Vehicle } else { Kind::Ped }, slot.target_pos);
            slot.veh_flags = crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
            // (Five sorts of passers-by, one of which may not drive.)
            slot.model_hash = 100 + u64::from(i % 5);
            slots.push(slot);
        }
        let all = drivers_wanted(BASE, &t.table, &slots, HERE, |model| model != 103);
        assert_eq!((all.to_have.len(), all.faces.clone()), (12, vec![100, 101, 102, 104]));
        let who: std::collections::BTreeSet<_> = (1..=12).filter_map(|id| all.model_for(id)).collect();
        assert!(who.len() >= 3, "{who:?}");
        // The people around are others by the time the title has made one: it is still the one that was asked for.
        FACE_OF.lock().unwrap().clear();
        let first = face_of(&all, 3, 10, || 0);
        let others = Drivers { faces: vec![900, 901], ..Drivers::default() };
        assert_eq!([face_of(&others, 3, 14, || 0), face_of(&Drivers::default(), 3, 20, || 77)], [first; 2]);
        assert!([900, 901].contains(&face_of(&others, 3, 20 + FACE_KEPT, || 0)), "long after it is somebody else");
        assert_eq!(face_of(&Drivers::default(), 5, 4_000, || 0), 0, "nobody: asked again the next time");
        assert_eq!([face_of(&Drivers::default(), 5, 4_004, || 77), face_of(&all, 5, 4_008, || 0)], [77; 2]);
        FACE_OF.lock().unwrap().clear();
        // One that has nobody at the wheel at the host's gets nobody, and who sits there here goes.
        slots[0].veh_flags = 0;
        COOP_WS_DRIVER_PEDS.lock().unwrap().push((1, slots[0].ent_ptr, slots[12].ent_ptr));
        let now = drivers_wanted(BASE, &t.table, &slots, HERE, |_| true);
        assert!(!now.to_have.contains(&1) && now.lose == [slots[0].ent_ptr]);
        COOP_WS_DRIVER_PEDS.lock().unwrap().clear();
    }
}
