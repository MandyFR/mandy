// What the title keeps alive around this player, in one line of the log every half a minute of a session: included into
// `hook.rs`. Written for Leonida.
//
// What a guest can be shown of the host's world is what the host's game has at that moment, and a guest's game has room for
// so many more. Neither is known but from the title's own tables while it runs. The line also says how long it takes to
// read all of it, the way the streets are read for a guest. Nothing is changed.

const CENSUS_EVERY_MS: u64 = 30_000;
/// How many are nearer than each of these, in metres.
const CENSUS_WITHIN_M: [f32; 6] = [50.0, 100.0, 150.0, 250.0, 400.0, 800.0];

/// Those of one sort, by how far they are.
#[derive(Debug, Default)]
struct Sort {
    name: &'static str,
    away_m: Vec<f32>,
}

impl Sort {
    fn new(name: &'static str) -> Self {
        Self { name, away_m: Vec::new() }
    }

    fn says(&self) -> String {
        let within = CENSUS_WITHIN_M.map(|m| self.away_m.iter().filter(|away| **away <= m).count().to_string());
        let most = self.away_m.iter().copied().fold(0.0, f32::max);
        format!("{} {} ({}; {most:.0} m at most)", self.away_m.len(), self.name, within.join("/"))
    }
}

/// How many a pool of the title has, and how many it can have.
fn census_room(base: u64, rvas: &RvaTable, pool_rva: u64) -> (u32, u32) {
    let pool = trainer::safe_read::<u64>((base + pool_rva) as usize).filter(|pool| *pool > 0x10000);
    let word = |off: u64| pool.and_then(|pool| trainer::safe_read::<u32>((pool + off) as usize)).unwrap_or(0);
    (word(rvas.pool_active_count), word(rvas.pool_max_count))
}

/// The line, for a player at `me`.
fn census(base: u64, rvas: &RvaTable, me: [f32; 3]) -> String {
    let all = |pool: u64| trainer::find_nearby_entities_in_pool(base, rvas, pool, me, 100_000.0, &[], usize::MAX);
    let moves = |entity: u64, mps: f32| read_entity_velocity_direct(base, rvas, entity).is_some_and(|v| dist3m(v, [0.0; 3]) > mps);
    let began = Instant::now();
    let [mut driven, mut parked, mut flying, mut boats, mut rails, mut missions] =
        ["cars and bikes driven or moving", "parked", "aircraft", "boats", "on rails", "of a mission"].map(Sort::new);
    let cars = all(rvas.vehicle_pool);
    let looked = began.elapsed();
    let began = Instant::now();
    let mut read = 0;
    for &(away, veh) in &cars {
        // (The title is taking it away, or only its place is left.)
        if standing(base, rvas, veh, entity_number(rvas, veh)) != Standing::Whole {
            continue;
        }
        read += 1;
        let _ = std::hint::black_box((read_entity_model_hash64(veh), read_veh_damage_snapshot(base, rvas, veh, true)));
        let has_driver = read_veh_driver_ped_safe(base, rvas, veh).is_some();
        let sort = match read_vehicle_type(veh, rvas) {
            _ if is_mission_entity(base, rvas, veh) => &mut missions,
            Some(1 | 5 | 6) => &mut flying,
            Some(9..=11) => &mut boats,
            _ if goes_on_rails(rvas, veh) => &mut rails,
            _ if has_driver || moves(veh, 0.5) => &mut driven,
            _ => &mut parked,
        };
        sort.away_m.push(away);
    }
    let cars_read = began.elapsed();
    let began = Instant::now();
    let [mut walk, mut stand, mut ride, mut dead, mut animals] =
        ["people who walk", "who stand or sit", "in vehicles", "dead", "animals"].map(Sort::new);
    for (away, ped) in all(rvas.ped_pool) {
        let animal = || {
            crate::names::lookup_ped(read_entity_model_hash64(ped))
                .is_some_and(|e| crate::names::classify_ped_entry(&e, false) == crate::names::PedSkinGroup::Animal)
        };
        let sort = if is_ped_dead_safe(base, rvas, ped) {
            &mut dead
        } else if read_ped_vehicle_ptr(base, rvas, ped).is_some() {
            &mut ride
        } else if animal() {
            &mut animals
        } else if moves(ped, 0.3) {
            &mut walk
        } else {
            &mut stand
        };
        sort.away_m.push(away);
    }
    let people_read = began.elapsed();
    let began = Instant::now();
    let [mut things, mut bodies, mut moving] = ["objects", "of them with a body", "that move"].map(Sort::new);
    for (away, thing) in all(rvas.object_pool) {
        things.away_m.push(away);
        let body = trainer::safe_read::<u64>((thing + rvas.entity_ph_inst) as usize).unwrap_or(0);
        if rvas.entity_ph_inst != 0 && body != 0 {
            bodies.away_m.push(away);
            if moves(thing, 0.2) {
                moving.away_m.push(away);
            }
        }
    }
    let rooms = [("vehicles", rvas.vehicle_pool), ("people", rvas.ped_pool), ("objects", rvas.object_pool)]
        .map(|(name, pool)| {
            let (has, most) = census_room(base, rvas, pool);
            format!("{has} of {most} {name}")
        });
    let sorts = [
        &driven, &parked, &flying, &boats, &rails, &missions, &walk, &stand, &ride, &dead, &animals, &things, &bodies, &moving,
    ];
    format!(
        "{} (how many within 50/100/150/250/400/800 m); the title's room: {}; read in {} us, {read} vehicles in {} us, the \
         people in {} us, the objects in {} us",
        sorts.map(Sort::says).join(", "),
        rooms.join(", "),
        looked.as_micros(),
        cars_read.as_micros(),
        people_read.as_micros(),
        began.elapsed().as_micros(),
    )
}

fn dist3m(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// Says it when it is time.
fn step_census(base: u64, rvas: &RvaTable) {
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    let now_ms = hook_monotonic_ms();
    if !crate::coop::is_active() || now_ms.saturating_sub(LAST_MS.load(Ordering::Relaxed)) < CENSUS_EVERY_MS {
        return;
    }
    let Some(me) = read_local_ped(base, rvas) else { return };
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(me, rvas) else { return };
    LAST_MS.store(now_ms, Ordering::Relaxed);
    let side = if crate::coop::is_world_sync_authority() { "the host's" } else { "a guest's" };
    tracing::info!(target: "leonida_coop::meter", "online, what is alive around ({side} game): {}", census(base, rvas, at));
}

#[cfg(test)]
mod leonida_census_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    #[test]
    fn everything_around_is_counted_by_how_far_it_is() {
        let t = title();
        let me = t.player([0.0, 100.0, 20.0]);
        let car = |m: f32| t.make(Kind::Vehicle, [m, 100.0, 20.0]);
        let (first, ..) = (car(10.0), car(120.0), car(900.0));
        t.sit(t.make(Kind::Ped, [10.0, 100.0, 20.0]), first, 0);
        t.make(Kind::Ped, [60.0, 100.0, 20.0]);
        t.make(Kind::Object, [70.0, 100.0, 20.0]);
        let line = census(BASE, &t.table, trainer::read_entity_basis_and_pos(me, &t.table).unwrap().3);
        for part in [
            "1 cars and bikes driven or moving (1/1/1/1/1/1; 10 m at most)",
            "2 parked (0/0/1/1/1/1; 900 m at most)",
            "2 who stand or sit (1/2/2/2/2/2; 60 m at most)",
            "1 in vehicles (1/1/1/1/1/1; 10 m at most)",
            "1 objects (0/1/1/1/1/1; 70 m at most)",
            " of 24 vehicles, ",
        ] {
            assert!(line.contains(part), "{part:?} is not in {line:?}");
        }
        assert!(t.did().is_empty(), "nothing is asked of the title");
    }
}
