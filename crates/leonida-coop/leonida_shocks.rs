// What a shock does to a car of the host's, measured: included into `hook.rs`. Written for Leonida.
//
// NOTHING IS SENT, and nothing is changed: a few lines of the log. A guest who runs into one of the host's cars is to move
// the true one, and for that a shock has to be known from everything else that is off by a little.
//
// At a guest's a car of the host's is given its speed at every update ([`note_speed_given`]). What it has at the next one
// is that, but for the road and the springs: how much that is is counted here, and beside it what it is as this player's
// vehicle is against it ([`look_for_a_shock`]). At the host's the true cars around a friend's vehicle are looked at, which
// runs into them there as well: whether they are moved by it ([`look_for_a_friends_shock`]). And how far from the host its
// cars are in the title's physics at all: one that is not would not be moved by anything ([`Views::in_the_physics`]).
//
// A tool of research, off for players: the host's looks through all the title's vehicles at every update for each friend who
// drives. `LEONIDA_ONLINE_SHOCKS=1`, on the PC whose log is wanted, has it. It goes once the shock itself is told.

/// Off by up to so much, in metres a second.
const OFF_BY: [f32; 7] = [0.1, 0.25, 0.5, 1.0, 1.5, 2.5, 4.0];
/// From this on it is written down by itself, and at the host's.
const OFF_TOLD: f32 = 1.0;
const JUMP_TOLD: f32 = 1.5;
/// The speed given at the update before, and no older one.
const GIVEN_FOR_MS: u64 = 120;
/// A shock is over when nothing was off for this long.
const SHOCK_LASTS_MS: u64 = 400;
const SHOCKS_EVERY_MS: u64 = 30_000;
/// So many shocks by themselves in that time.
const SHOCKS_AT_ONCE: usize = 6;
/// This near, besides what the two reach, a car may be touched.
const TOUCH_GAP_M: f32 = 0.8;
/// How far from the player a car is looked at, and from a friend's vehicle.
const SHOCKS_WITHIN_M: f32 = 60.0;
const FRIENDS_REACH_M: f32 = 7.5;

fn shocks_are_measured() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test) || *ON.get_or_init(|| switched("LEONIDA_ONLINE_SHOCKS", "1"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shock {
    number: u32,
    began_ms: u64,
    last_ms: u64,
    /// By how much its speed was off, where it was the most.
    off: [f32; 3],
    /// How fast it was to go, and how fast the vehicle that ran into it went before and after.
    goes: f32,
    by: [f32; 2],
    /// What its engine lost, and how far the host was, or at the host's this player.
    lost: f32,
    away_m: f32,
}

#[derive(Debug, Default)]
struct Shocks {
    /// By number: the speed given, or at the host's the one it had, and when.
    was: std::collections::BTreeMap<u32, ([f32; 3], u64)>,
    /// How often by how much, of those nobody was near and of those this player's vehicle was against.
    alone: [u32; OFF_BY.len() + 1],
    near: [u32; OFF_BY.len() + 1],
    shocks: Vec<Shock>,
    /// How fast this player's vehicle went at the update before.
    mine: Option<(f32, u64)>,
    said_ms: u64,
    told: usize,
}

static SHOCKS: Mutex<Option<Shocks>> = Mutex::new(None);

/// The session is over.
pub(crate) fn leonida_forget_shocks() {
    *SHOCKS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn how_fast(v: [f32; 3]) -> f32 {
    dist3m(v, [0.0; 3])
}

impl Shocks {
    /// The speed given to car `number` at the update before, once.
    fn given(&mut self, number: u32, now_ms: u64) -> Option<[f32; 3]> {
        self.was.remove(&number).filter(|was| now_ms.saturating_sub(was.1) <= GIVEN_FOR_MS).map(|was| was.0)
    }

    /// A car was to go at `given` and goes at `is`. `against`: this player's vehicle is against it.
    fn look(&mut self, given: [f32; 3], is: [f32; 3], against: bool) -> Option<[f32; 3]> {
        let off: [f32; 3] = std::array::from_fn(|i| is[i] - given[i]);
        let which = OFF_BY.iter().position(|by| how_fast(off) <= *by).unwrap_or(OFF_BY.len());
        if against { self.near[which] += 1 } else { self.alone[which] += 1 }
        (against && how_fast(off) >= OFF_TOLD).then_some(off)
    }

    fn note(&mut self, new: Shock) {
        let same = |s: &&mut Shock| s.number == new.number && new.began_ms.saturating_sub(s.last_ms) < SHOCK_LASTS_MS;
        if let Some(one) = self.shocks.iter_mut().find(same) {
            one.last_ms = new.began_ms;
            (one.by[1], one.lost) = (new.by[1], one.lost.max(new.lost));
            if how_fast(new.off) > how_fast(one.off) {
                one.off = new.off;
            }
        } else if self.shocks.len() < 32 {
            self.shocks.push(new);
        }
    }

    /// The lines there are to write now.
    fn lines(&mut self, side: &str, physics: Option<String>, now_ms: u64) -> Vec<String> {
        let mut lines = Vec::new();
        if self.was.len() > 400 {
            self.was.retain(|_, was| now_ms.saturating_sub(was.1) <= GIVEN_FOR_MS);
        }
        let (over, going): (Vec<_>, Vec<_>) =
            self.shocks.drain(..).partition(|s| now_ms.saturating_sub(s.last_ms) >= SHOCK_LASTS_MS);
        self.shocks = going;
        for s in over {
            self.told += 1;
            if self.told > SHOCKS_AT_ONCE {
                continue;
            }
            let [x, y, z] = s.off;
            lines.push(format!(
                "online, a shock ({side}; a measure, nothing is sent): car {:#x} went {:.1} m/s, off by {:.1} ({x:.1} {y:.1} \
                 {z:.1}) for {} ms; what ran into it went {:.1} before and {:.1} after; its engine lost {:.0}; {:.0} m away",
                s.number, s.goes, how_fast(s.off), s.last_ms - s.began_ms, s.by[0], s.by[1], s.lost, s.away_m
            ));
        }
        self.said_ms = if self.said_ms == 0 { now_ms } else { self.said_ms };
        if now_ms.saturating_sub(self.said_ms) < SHOCKS_EVERY_MS {
            return lines;
        }
        let count = |of: &[u32]| of.iter().map(u32::to_string).collect::<Vec<_>>().join("/");
        if self.alone.iter().chain(&self.near).any(|n| *n > 0) || self.told > 0 || physics.is_some() {
            let mut line = format!(
                "online, shocks ({side}; a measure, nothing is sent): cars off from the speed given by up to {} m/s or more: \
                 {} with nobody near, {} against this vehicle; {} shocks",
                OFF_BY.map(|by| by.to_string()).join("/"), count(&self.alone), count(&self.near), self.told
            );
            line.extend(physics.map(|p| format!("; {p}")));
            lines.push(line);
        }
        *self = Self { was: std::mem::take(&mut self.was), shocks: std::mem::take(&mut self.shocks), mine: self.mine, said_ms: now_ms, ..Self::default() };
        lines
    }
}

fn say_lines(lines: Vec<String>) {
    lines.iter().for_each(|line| tracing::info!(target: "leonida_coop::meter", "{line}"));
}

// ---- A guest's side ----

/// One of the host's cars here was given its speed for this update.
fn note_speed_given(rvas: &RvaTable, veh: u64, goes: [f32; 3], now_ms: u64) {
    if !shocks_are_measured() {
        return;
    }
    let mut all = SHOCKS.lock().unwrap_or_else(|e| e.into_inner());
    all.get_or_insert_default().was.insert(entity_number(rvas, veh), (goes, now_ms));
}

/// What is left at the next update of the speed one of the host's cars was given. `mine`: the vehicle this player drives,
/// where it is and how it goes.
fn look_for_a_shock(
    base: u64,
    rvas: &RvaTable,
    slot: &CoopWorldSyncSlot,
    player: [f32; 3],
    mine: Option<(u64, [f32; 3], [f32; 3])>,
    now_ms: u64,
) {
    if !shocks_are_measured() || !near(slot.target_pos, player, SHOCKS_WITHIN_M) {
        return;
    }
    let mut all = SHOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let shocks = all.get_or_insert_default();
    let number = entity_number(rvas, slot.ent_ptr);
    let Some(given) = shocks.given(number, now_ms) else { return };
    let Some(is) = speed_of(base, rvas, slot.ent_ptr) else { return };
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas) else { return };
    let reach = |veh: u64| half_length(veh) + half_length(slot.ent_ptr) + TOUCH_GAP_M;
    let against = mine.filter(|(veh, my_at, _)| near(*my_at, at, reach(*veh)));
    let Some(off) = shocks.look(given, is, against.is_some()) else { return };
    let after = against.map_or(0.0, |(_, _, goes)| how_fast(goes));
    let before = shocks.mine.filter(|m| now_ms.saturating_sub(m.1) <= GIVEN_FOR_MS).map_or(after, |m| m.0);
    let lost = read_veh_engine_hp_direct(base, rvas, slot.ent_ptr).map_or(0.0, |is| (slot.last_veh_hp - is).max(0.0));
    let away_m = crate::coop::leonida_hosts_place().map_or(0.0, |host| on_the_map(host, player));
    shocks.note(Shock { number, began_ms: now_ms, last_ms: now_ms, off, goes: how_fast(given), by: [before, after], lost, away_m });
}

/// Once an update of a guest's, after the host's cars were looked at.
fn step_shocks_of_a_guest(mine: Option<(u64, [f32; 3], [f32; 3])>, now_ms: u64) {
    let mut all = SHOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(shocks) = all.as_mut() else { return };
    shocks.mine = mine.map(|(_, _, goes)| (how_fast(goes), now_ms));
    let lines = shocks.lines("a guest's game", None, now_ms);
    drop(all);
    say_lines(lines);
}

// ---- The host's side ----

/// Once an update of the host's: the cars of this game around the vehicles of the others, `theirs`.
fn look_for_a_friends_shock(base: u64, rvas: &RvaTable, theirs: &[u64], me: [f32; 3], now_ms: u64) {
    if !shocks_are_measured() {
        return;
    }
    let mut all = SHOCKS.lock().unwrap_or_else(|e| e.into_inner());
    for veh in theirs.iter().copied().filter(|v| trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, *v)) {
        let goes = speed_of(base, rvas, veh).map_or(0.0, how_fast);
        let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(veh, rvas).filter(|_| goes >= HARMS_M_S) else { continue };
        for (_, car) in trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, at, FRIENDS_REACH_M, theirs, 6) {
            let number = entity_number(rvas, car);
            let Some(is) = speed_of(base, rvas, car).filter(|_| number != 0 && !made_here(rvas, car)) else { continue };
            let shocks = all.get_or_insert_default();
            let was = shocks.given(number, now_ms);
            shocks.was.insert(number, (is, now_ms));
            let Some(was) = was else { continue };
            let off: [f32; 3] = std::array::from_fn(|i| is[i] - was[i]);
            if how_fast(off) >= JUMP_TOLD {
                let new = Shock {
                    number,
                    began_ms: now_ms,
                    last_ms: now_ms,
                    off,
                    goes: how_fast(was),
                    by: [goes, goes],
                    lost: 0.0,
                    away_m: on_the_map(at, me),
                };
                shocks.note(new);
            }
        }
    }
}

/// The host's lines. `physics`: what [`Views::in_the_physics`] finds, asked when it is time.
fn step_shocks_of_the_host(physics: impl FnOnce() -> Option<String>, now_ms: u64) {
    if !shocks_are_measured() {
        return;
    }
    let mut all = SHOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let shocks = all.get_or_insert_default();
    let due = shocks.said_ms != 0 && now_ms.saturating_sub(shocks.said_ms) >= SHOCKS_EVERY_MS;
    let lines = shocks.lines("the host's game", if due { physics() } else { None }, now_ms);
    drop(all);
    say_lines(lines);
}

impl Views {
    /// How far from the host its cars that go are in the title's physics, and from where on they are not.
    fn in_the_physics(&self, host: [f32; 3]) -> Option<String> {
        let cars: Vec<(&SeenThing, &SeenBefore)> = self
            .vehicles
            .iter()
            .filter(|t| t.sort == SeenSort::Car && t.moves)
            .filter_map(|t| Some((t, self.known.get(&t.number).filter(|k| k.at_ms != 0)?)))
            .collect();
        let away = |without: bool| {
            let of = cars.iter().filter(move |(_, k)| k.by_its_way == without);
            of.map(|(t, _)| on_the_map(t.at, host)).collect::<Vec<f32>>()
        };
        let (within, without) = (away(false), away(true));
        let most = within.iter().copied().fold(0.0, f32::max);
        let least = without.iter().copied().fold(f32::INFINITY, f32::min);
        (!cars.is_empty()).then(|| {
            format!(
                "of the cars that go, {} are in the physics ({most:.0} m from the host at most), {} are not ({least:.0} m at least)",
                within.len(),
                without.len()
            )
        })
    }
}

#[cfg(test)]
mod leonida_shocks_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn shock(number: u32, ms: u64, off: f32) -> Shock {
        Shock { number, began_ms: ms, last_ms: ms, off: [off, 0.0, 0.0], goes: 8.0, by: [14.0, 9.0], lost: off, away_m: 30.0 }
    }

    #[test]
    fn a_shock_is_known_from_what_the_road_does() {
        let mut all = Shocks::default();
        assert_eq!(all.look([10.0, 0.0, 0.0], [9.9, 0.1, -0.1], false), None);
        assert_eq!(all.look([10.0, 0.0, 0.0], [4.0, 0.0, 0.0], false), None, "nobody was near: it is counted, not told");
        assert_eq!(all.look([10.0, 0.0, 0.0], [9.7, 0.0, 0.0], true), None);
        assert_eq!(all.look([10.0, 0.0, 0.0], [13.0, 0.0, 0.0], true), Some([3.0, 0.0, 0.0]));
        assert_eq!((all.alone, all.near), ([0, 1, 0, 0, 0, 0, 0, 1], [0, 0, 1, 0, 0, 0, 1, 0]));
    }

    #[test]
    fn one_shock_is_one_line_with_its_worst_and_then_the_count() {
        let mut all = Shocks::default();
        assert!(all.lines("x", None, 1_000).is_empty());
        for (i, off) in [2.0, 6.0, 3.0].into_iter().enumerate() {
            all.note(shock(7, 2_000 + 50 * i as u64, off));
        }
        all.note(shock(8, 2_050, 1.2));
        assert!(all.lines("x", None, 2_300).is_empty(), "it may go on");
        let lines = all.lines("x", None, 2_600);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("car 0x7 went 8.0 m/s, off by 6.0 (6.0 0.0 0.0) for 100 ms"), "{}", lines[0]);
        assert!(lines.iter().all(|l| l.contains("nothing is sent")));
        // No more than a few by themselves, and all of them in the count.
        (0..20).for_each(|i| all.note(shock(100 + i, 5_000, 2.0)));
        assert_eq!(all.lines("x", None, 6_000).len(), SHOCKS_AT_ONCE - 2);
        let last = all.lines("x", Some("and so on".to_owned()), 31_500);
        assert!(last.len() == 1 && last[0].contains("22 shocks; and so on"), "{last:?}");
        assert!(all.lines("x", None, 70_000).is_empty(), "nothing happened");
    }

    #[test]
    fn a_speed_given_counts_for_the_next_update_and_once() {
        let mut all = Shocks::default();
        all.was.insert(3, ([1.0, 0.0, 0.0], 1_000));
        assert_eq!([all.given(3, 1_016), all.given(3, 1_032)], [Some([1.0, 0.0, 0.0]), None]);
        all.was.insert(3, ([1.0, 0.0, 0.0], 1_000));
        assert_eq!(all.given(3, 1_400), None, "a halt in between");
    }

    /// At the host's: a car of its own beside a friend's that goes from 2 m/s to 9 at one update; and the one behind does not.
    #[test]
    fn a_friends_vehicle_that_moves_a_car_is_written_down() {
        let t = title();
        t.player(HERE);
        *SHOCKS.lock().unwrap() = None;
        let at = |x: f32| [HERE[0] + x, HERE[1], HERE[2]];
        let [theirs, hit, behind] = [30.0, 35.0, 25.0].map(|x| t.make(Kind::Vehicle, at(x)));
        fake_title::set_speed_of(theirs, [15.0, 0.0, 0.0]);
        for (ms, goes) in [(1_000, 2.0), (1_016, 2.1), (1_032, 9.0), (1_048, 9.1)] {
            fake_title::set_speed_of(hit, [goes, 0.0, 0.0]);
            fake_title::set_speed_of(behind, [2.0, 0.0, 0.0]);
            look_for_a_friends_shock(BASE, &t.table, &[theirs], HERE, ms);
        }
        let all = SHOCKS.lock().unwrap().take().unwrap();
        assert_eq!(all.shocks.len(), 1);
        let one = all.shocks[0];
        assert!(one.number == fake_title::number(hit) && (one.off[0] - 6.9).abs() < 0.01 && one.by[0] == 15.0, "{one:?}");
        assert!((one.away_m - 30.0).abs() < 0.1);
    }
}
