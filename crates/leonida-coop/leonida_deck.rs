// Leonida's place for another player who stands on a boat: included into `hook.rs`. Written for
// Leonida.
//
// A player on foot is sent where they are in the world, with no word of what they stand on. A boat
// is never at the same place on two PCs: the one under way is behind on the PC that is told of it,
// and each floats on its own waves. Put at their place in the world, a player on deck stood in the
// air behind the boat or over it. So their place is taken against the boat as they saw it, and put
// back on the boat as it is here. Nothing more travels than before.

/// Where a boat is and how it goes at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DeckPose {
    at_ms: u64,
    pos: [f32; 3],
    axes: [[f32; 3]; 3],
    vel: [f32; 3],
}

impl DeckPose {
    /// A place in the world, seen from the boat: to its right, its bow, over it.
    fn seen_from(&self, at: [f32; 3]) -> [f32; 3] {
        let d = [at[0] - self.pos[0], at[1] - self.pos[1], at[2] - self.pos[2]];
        self.axes.map(|a| a[0] * d[0] + a[1] * d[1] + a[2] * d[2])
    }

    fn in_world(&self, on: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.pos[i] + (0..3).map(|a| self.axes[a][i] * on[a]).sum::<f32>()
        })
    }

    fn speed(&self) -> f32 {
        self.vel[0].hypot(self.vel[1])
    }
}

/// A boat of this step.
struct Deck {
    veh: u64,
    now: DeckPose,
    /// The hull and all that stands on it, seen from the boat.
    min: [f32; 3],
    max: [f32; 3],
    /// Steered or left by this PC's player: the others have it later than here.
    own: bool,
}

/// Where a player on deck belongs here.
#[derive(Debug)]
struct OnDeck {
    pos: [f32; 3],
    /// Their own walk on it, and what they do by that.
    walk: [f32; 3],
    flags: u16,
    boat_vel: [f32; 3],
    /// Too fast for a character to walk to a point of the world.
    under_way: bool,
}

/// How far back the boats' ways are kept: more than the longest [`crate::coop::deck_echo_ms`].
const DECK_PAST_MS: u64 = 1_500;
const MAX_DECKS: usize = 8;

/// The ways of the boats, oldest first: (vehicle, where it was).
static DECK_PAST: Mutex<Vec<(u64, Vec<DeckPose>)>> = Mutex::new(Vec::new());
static DECK_RIDERS: Mutex<Vec<Rider>> = Mutex::new(Vec::new());

/// Who stands where on what.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rider {
    peer_id: u32,
    veh: u64,
    /// Their place seen from the boat.
    on: [f32; 3],
    /// How many steps they have been there; on deck from [`STEADY`] on.
    steps: u8,
}

/// Half a second at one place of a boat is standing on it, whatever speed they are said to have.
const STEADY: u8 = 30;

/// Follows a player who is over a boat at `on`. `with_it`: they go as fast as it does. Someone on a
/// pontoon a boat passes under never stays at one place of it.
fn follow_rider(before: Option<Rider>, on: [f32; 3], with_it: bool) -> ([f32; 3], u8) {
    let Some(r) = before else {
        return (on, if with_it { STEADY } else { 0 });
    };
    let moved = (on[0] - r.on[0]).hypot(on[1] - r.on[1]);
    if with_it || r.steps >= STEADY {
        // The delay is only nearly known: ease over what it gets wrong.
        let k = if moved < 3.0 { 0.2 } else { 1.0 };
        (std::array::from_fn(|i| r.on[i] + (on[i] - r.on[i]) * k), STEADY)
    } else if moved <= 1.5 {
        (r.on, r.steps + 1)
    } else {
        (on, 0)
    }
}

fn is_on_deck(peer_id: u32) -> bool {
    DECK_RIDERS.try_lock().is_ok_and(|riders| riders.iter().any(|r| r.peer_id == peer_id && r.steps >= STEADY))
}

fn clear_deck_state() {
    if let Ok(mut past) = DECK_PAST.lock() {
        past.clear();
    }
    if let Ok(mut riders) = DECK_RIDERS.lock() {
        riders.clear();
    }
}

/// Adds where a boat is now to its way, and forgets what is too old.
fn note_deck(way: &mut Vec<DeckPose>, now: DeckPose) {
    way.retain(|p| p.at_ms <= now.at_ms && now.at_ms - p.at_ms <= DECK_PAST_MS);
    if way.last().is_none_or(|p| now.at_ms - p.at_ms >= 10) && way.len() < 256 {
        way.push(now);
    }
}

/// The boat as it was at `at_ms`, or as near to it as is known.
fn deck_at(way: &[DeckPose], at_ms: u64, now: DeckPose) -> DeckPose {
    way.iter()
        .min_by_key(|p| p.at_ms.abs_diff(at_ms))
        .copied()
        .unwrap_or(now)
}

/// The place on the boat of a player who is at `pos` in the world and goes at `vel`, and their own
/// walk on it if that is one (a boat's speed is not). `None` off the boat; one already on it may stand a little over the side, as the two
/// PCs never agree to the decimetre.
fn stands_on(
    deck: &Deck,
    seen: &DeckPose,
    pos: [f32; 3],
    vel: [f32; 3],
    already: bool,
) -> Option<([f32; 3], Option<[f32; 3]>)> {
    let mut on = seen.seen_from(pos);
    let side = if already { 2.0 } else { 0.5 };
    let within = |i: usize, low: f32, high: f32| on[i] >= deck.min[i] - low && on[i] <= deck.max[i] + high;
    let walk = [vel[0] - seen.vel[0], vel[1] - seen.vel[1], vel[2] - seen.vel[2]];
    if !(within(0, side, side) && within(1, side, side) && within(2, 0.0, 2.5)) {
        return None;
    }
    for i in 0..2 {
        on[i] = on[i].clamp(deck.min[i], deck.max[i]);
    }
    Some((on, (walk[0].hypot(walk[1]) <= 7.0).then_some(walk)))
}

/// What someone who walks at this speed on a deck does; sent by the speed over the ground, a player
/// standing on a fast boat sprints.
fn deck_flags(flags: u16, walk_mps: f32) -> u16 {
    use crate::coop::{ACT_RUN, ACT_SPRINT, ACT_WALK};
    let gait = match walk_mps {
        s if s >= 4.6 => ACT_SPRINT,
        s if s >= 2.2 => ACT_RUN,
        s if s >= 0.6 => ACT_WALK,
        _ => 0,
    };
    (flags & !(ACT_WALK | ACT_RUN | ACT_SPRINT)) | gait
}

/// The boats another player may be standing on: this player's own and those of the others.
fn decks_of_this_step(
    base: u64,
    rvas: &RvaTable,
    own: u64,
    peers: &[crate::coop::RemotePeerRenderState],
) -> Vec<Deck> {
    let mut decks: Vec<Deck> = Vec::new();
    let at_ms = hook_monotonic_ms();
    let theirs = peers.iter().flat_map(|p| [p.spawned_veh_ptr, p.parked_veh_ptr]);
    for veh in theirs.chain([own]) {
        if veh <= 0x10000
            || decks.len() >= MAX_DECKS
            || decks.iter().any(|d| d.veh == veh)
            || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
            || !is_boat(read_vehicle_type(veh, rvas))
        {
            continue;
        }
        let Some((right, fwd, up, pos)) = trainer::read_entity_basis_and_pos(veh, rvas) else {
            continue;
        };
        let vel = read_entity_velocity_direct(base, rvas, veh).unwrap_or([0.0; 3]);
        let (min, max) = read_entity_model_bounds(veh);
        let now = DeckPose { at_ms, pos, axes: [right, fwd, up], vel };
        decks.push(Deck { veh, now, min, max, own: veh == own });
    }
    if let Ok(mut past) = DECK_PAST.try_lock() {
        past.retain(|(veh, _)| decks.iter().any(|d| d.veh == *veh));
        for d in &decks {
            match past.iter_mut().find(|(veh, _)| *veh == d.veh) {
                Some((_, way)) => note_deck(way, d.now),
                None => past.push((d.veh, vec![d.now])),
            }
        }
    }
    decks
}

/// Where a player on foot belongs if they are on one of these boats. Their character is at `cur`,
/// `floating` if it swims; `late` when nothing was heard of them for a while.
fn place_on_a_deck(
    peer: &crate::coop::RemotePeerRenderState,
    decks: &[Deck],
    cur: [f32; 3],
    floating: bool,
    late: bool,
) -> Option<OnDeck> {
    let mut riders = DECK_RIDERS.try_lock().ok()?;
    let known = riders.iter().position(|r| r.peer_id == peer.peer_id);
    let before = known.map(|i| riders[i]);
    let swims = (peer.ext_action_flags & crate::coop::EXT_ACT_SWIM) != 0;
    let mut found = None;
    if !decks.is_empty() && !swims {
        // The boat they were on first: two may lie side by side.
        let mut order: Vec<&Deck> = decks.iter().collect();
        order.sort_by_key(|d| before.is_none_or(|r| r.veh != d.veh));
        for d in order {
            let here = before.filter(|r| r.veh == d.veh);
            let already = here.filter(|r| r.steps >= STEADY);
            let echo = if d.own { crate::coop::deck_echo_ms(peer.peer_id) } else { Some(0) };
            if let (Some(r), true) = (already, late || echo.is_none()) {
                // Not heard from: they stay where they stood on it.
                found = Some((d, r.on, r.steps, [0.0; 3]));
                break;
            }
            let ago = echo.unwrap_or(0);
            let seen = if ago == 0 {
                d.now
            } else {
                let past = DECK_PAST.try_lock().ok()?;
                let way = past.iter().find(|(veh, _)| *veh == d.veh).map_or(&[][..], |(_, w)| w);
                deck_at(way, d.now.at_ms.saturating_sub(ago), d.now)
            };
            if let Some((on, walk)) = stands_on(d, &seen, peer.interp_pos, peer.vel, already.is_some()) {
                let (on, steps) = follow_rider(here, on, walk.is_some());
                found = Some((d, on, steps, walk.unwrap_or([0.0; 3])));
                break;
            }
        }
    }
    let Some((d, on, steps, walk)) = found else {
        if let Some(i) = known {
            riders.remove(i);
        }
        return None;
    };
    let entry = Rider { peer_id: peer.peer_id, veh: d.veh, on, steps };
    match known {
        Some(i) => riders[i] = entry,
        None if riders.len() < 64 => riders.push(entry),
        None => {}
    }
    if steps < STEADY {
        return None;
    }
    let jumps = (peer.action_flags & crate::coop::ACT_JUMP) != 0 && !late;
    let mut pos = d.now.in_world(on);
    pos[2] = height_on_deck(pos[2], cur, d, floating || jumps);
    Some(OnDeck {
        pos,
        walk,
        flags: deck_flags(
            if late { peer.action_flags & !crate::coop::ACT_JUMP } else { peer.action_flags },
            walk[0].hypot(walk[1]),
        ),
        boat_vel: d.now.vel,
        under_way: d.now.speed() >= 1.5,
    })
}

/// The height to give a character on this deck: the one it stands at when it is on it already, as
/// the deck carries it over this PC's waves; `z`, its player's, when it is not.
fn height_on_deck(z: f32, cur: [f32; 3], deck: &Deck, off_it: bool) -> f32 {
    let on = deck.now.seen_from(cur);
    let aboard = (0..3).all(|i| on[i] >= deck.min[i] && on[i] <= deck.max[i] + if i == 2 { 2.5 } else { 0.0 });
    if aboard && !off_it && (z - cur[2]).abs() <= OWN_WATER_M { cur[2] } else { z }
}

/// Keeps a character at its place on a boat under way: the deck carries it, and it is put back when
/// it slips. It is not sent walking after a point of the world, which would take it over the bow.
#[allow(clippy::too_many_arguments)]
fn ride_a_deck(
    base: u64,
    rvas: &RvaTable,
    peer_id: u32,
    ped: u64,
    cur: [f32; 3],
    deck: &OnDeck,
    heading: f32,
    dt_s: f32,
) {
    let walked = COOP_PEER_LOCO_STATE.try_lock().is_ok_and(|mut loco| {
        loco.iter_mut().find(|e| e.peer_id == peer_id).is_some_and(|e| {
            let walked = e.was_moving || e.last_blend_tier != 0;
            e.was_moving = false;
            e.last_blend_tier = 0;
            e.stationary_stuck_ticks = 0;
            walked
        })
    });
    if walked && rvas.fn_clear_ped_tasks != 0 {
        // SAFETY: the title's own task clear, called on the game's thread as everywhere above.
        let clear: extern "system" fn(u64) =
            unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
        clear(ped);
    }
    let off = (deck.pos[0] - cur[0]).hypot(deck.pos[1] - cur[1]);
    if off > 0.35 || (deck.pos[2] - cur[2]).abs() > 0.65 {
        let vel = std::array::from_fn(|i| deck.boat_vel[i] + deck.walk[i]);
        let _ = move_coop_entity_smooth_3d(
            base, rvas, ped, rvas.ped_pool, deck.pos, heading, 0.0, 0.0, vel, dt_s,
        );
    }
}

#[cfg(test)]
mod leonida_deck_tests {
    use super::*;
    use crate::coop::{ACT_AIM, ACT_SPRINT, ACT_WALK};

    /// A boat 12 m long that goes north at `mps`, `at_ms` after it was at the origin, its bow up by
    /// `pitch` and `lift` higher than the middle of the water.
    fn boat(at_ms: u64, mps: f32, pitch: f32, lift: f32) -> DeckPose {
        let (s, c) = pitch.to_radians().sin_cos();
        DeckPose {
            at_ms,
            pos: [0.0, mps * at_ms as f32 / 1000.0, lift],
            axes: [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]],
            vel: [0.0, mps, 0.0],
        }
    }

    fn deck(now: DeckPose, own: bool) -> Deck {
        Deck { veh: 0x7_0000_0000, now, min: [-2.0, -6.0, -1.0], max: [2.0, 6.0, 2.5], own }
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.02)
    }

    #[test]
    fn a_place_on_a_boat_and_in_the_world_are_one() {
        let b = boat(700, 12.0, 8.0, 0.4);
        for on in [[0.0; 3], [1.0, -4.0, 1.6], [-2.0, 6.0, 0.0]] {
            assert!(near(b.seen_from(b.in_world(on)), on));
        }
    }

    #[test]
    fn a_passenger_on_deck_stays_on_a_fast_boat() {
        // The host steers at 15 m/s; the guest stands 4 m behind the middle of the boat they see,
        // which is the host's of 250 ms before.
        let mut way = Vec::new();
        for ms in (0..=1_000).step_by(16) {
            note_deck(&mut way, boat(ms, 15.0, 4.0, 0.3));
        }
        let now = boat(1_000, 15.0, 4.0, 0.3);
        let d = deck(now, true);
        let there = boat(750, 15.0, 4.0, 0.3).in_world([1.0, -4.0, 1.6]);
        assert!(near(now.seen_from(there), [1.0, -7.74, 1.86]), "over the water behind the boat");
        let seen = deck_at(&way, 1_000 - 250, now);
        let (on, walk) = stands_on(&d, &seen, there, seen.vel, false).expect("on deck");
        assert!((on[1] + 4.0).abs() < 0.2, "{on:?}");
        let walk = walk.expect("goes with the boat");
        assert!(walk[0].hypot(walk[1]) < 0.01);
        // At a stand on it, not at a sprint.
        assert_eq!(deck_flags(ACT_SPRINT | ACT_AIM, 0.0), ACT_AIM);
        assert_eq!(deck_flags(ACT_SPRINT, 1.4), ACT_WALK);
    }

    #[test]
    fn who_is_beside_or_over_a_boat_is_not_on_it() {
        let now = boat(0, 0.0, 0.0, 0.0);
        let d = deck(now, false);
        let on = |x: f32, z: f32, already| stands_on(&d, &now, [x, 0.0, z], [0.0; 3], already).is_some();
        assert!(on(0.0, 1.5, false) && on(-2.3, 1.5, false));
        assert!(!on(3.0, 1.5, false), "on the pontoon beside it");
        assert!(on(3.0, 1.5, true), "over the side, for who was on it");
        assert!(!on(5.0, 1.5, true) && !on(0.0, 8.0, false), "gone, and on a bridge");
        let nan = [f32::NAN, 0.0, 1.0];
        assert!(stands_on(&d, &now, nan, [0.0; 3], true).is_none());
        assert!(stands_on(&d, &now, [0.0; 3], nan, true).is_some_and(|(_, walk)| walk.is_none()));
    }

    /// Steps of a player over a boat at 15 m/s, their speed given as none: how many until on deck.
    fn steps_until_on_deck(place: impl Fn(f32) -> [f32; 3]) -> Option<usize> {
        let mut rider = None;
        (0..240).position(|i| {
            let now = boat(i * 16, 15.0, 0.0, 0.0);
            let seen = stands_on(&deck(now, true), &now, place(now.pos[1]), [0.0; 3], false);
            rider = seen.map(|(on, walk)| {
                assert!(walk.is_none(), "15 m/s is no walk");
                let (on, steps) = follow_rider(rider, on, false);
                Rider { peer_id: 1, veh: 2, on, steps }
            });
            rider.is_some_and(|r| r.steps >= STEADY)
        })
    }

    #[test]
    fn a_boat_that_passes_under_someone_does_not_take_them() {
        assert_eq!(steps_until_on_deck(|_| [0.0, 20.0, 1.5]), None);
        assert_eq!(steps_until_on_deck(|boat_y| [0.5, boat_y - 2.0, 1.5]), Some(30));
    }

    #[test]
    fn a_rider_s_place_is_eased_and_a_real_move_is_not() {
        let r = Rider { peer_id: 1, veh: 2, on: [0.0, 0.0, 1.5], steps: STEADY };
        assert_eq!(follow_rider(Some(r), [1.0, 0.0, 1.5], true).0, [0.2, 0.0, 1.5]);
        assert_eq!(follow_rider(Some(r), [0.0, 5.0, 1.5], true).0, [0.0, 5.0, 1.5]);
        assert_eq!(follow_rider(None, [1.0, 0.0, 1.5], true), ([1.0, 0.0, 1.5], STEADY));
    }

    #[test]
    fn a_character_on_deck_goes_up_and_down_with_this_pc_s_waves() {
        let d = deck(boat(0, 3.0, 0.0, 0.8), true);
        // Aboard at 2.2 m here, where its player says 1.4.
        assert_eq!(height_on_deck(1.4, [0.0, 1.0, 2.2], &d, false), 2.2);
        assert_eq!(height_on_deck(1.4, [0.0, 1.0, 2.2], &d, true), 1.4, "jumps, or swims");
        assert_eq!(height_on_deck(1.4, [4.0, 1.0, -0.2], &d, false), 1.4, "in the water beside");
    }

    #[test]
    fn the_way_of_a_boat_is_kept_a_moment_and_no_longer() {
        let mut way = Vec::new();
        for ms in 0..5_000 {
            note_deck(&mut way, boat(ms, 10.0, 0.0, 0.0));
        }
        assert!(way.len() <= 160 && way[0].at_ms >= 4_999 - DECK_PAST_MS, "{}", way.len());
        let now = boat(5_000, 10.0, 0.0, 0.0);
        assert!(deck_at(&way, 4_700, now).at_ms.abs_diff(4_700) <= 10);
        assert_eq!(deck_at(&[], 4_700, now), now);
    }
}
