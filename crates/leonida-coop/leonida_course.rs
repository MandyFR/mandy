// Where the others are now: the engine's side of `leonida-mp`'s `course.rs` and `time.rs`, included into `coop.rs` so it can
// read its session. Written for Leonida.
//
// Each player's places are carried on to this very moment, by what their own clock showed when they were taken. This PC
// asks the others for the time, and answers them; nothing waits for that.

use menyoo_mp_proto::course::{Course, IN_VEHICLE, ON_FOOT, PeerClock, Reach, Shown};
use menyoo_mp_proto::time::TimePacket;

/// What this PC knows of a player's way.
#[derive(Clone, Debug, Default)]
struct Ways {
    foot: Course,
    vehicle: Course,
    clock: PeerClock,
    drawn: DrawnWay,
    /// The last moment they gave, of their clock and of this PC's.
    said: Option<(u32, u32)>,
    /// When they were last asked for the time.
    asked_ms: u64,
}

/// Asked so often until this many answers came, and then once in so long.
const FIRST_ANSWERS: usize = 5;
const ASK_FIRST_MS: u64 = 200;
const ASK_MS: u64 = 1_000;
/// Farther than this from one place to the next, nothing goes from the one to the other.
const ELSEWHERE_M: f32 = 50.0;

/// `LEONIDA_ONLINE_AHEAD=0`: the others are drawn late, as they were, by as much as their packets need.
/// `LEONIDA_ONLINE_TURNS=0`: how one turns is not foreseen, as before.
/// `LEONIDA_ONLINE_HALTS=0`: who plays on a PC that stands still for a moment stands in the middle of the street, as before.
fn reach_of(vehicle: bool) -> &'static Reach {
    static REACHES: std::sync::OnceLock<[Reach; 2]> = std::sync::OnceLock::new();
    &REACHES.get_or_init(|| {
        let off = |name: &str, what: &str| {
            let off = std::env::var(name).is_ok_and(|v| v.trim() == "0");
            if off {
                tracing::info!("online: {what} ({name}=0)");
            }
            off
        };
        let late = off("LEONIDA_ONLINE_AHEAD", "the others are drawn late");
        let stands = off("LEONIDA_ONLINE_HALTS", "the others stand while their games do");
        [ON_FOOT, IN_VEHICLE].map(|reach| Reach {
            ahead_ms: if late { 0.0 } else { reach.ahead_ms },
            hardest_turn: if late || crate::hook::turns_with_theirs() { reach.hardest_turn } else { 0.0 },
            slows_ms: if stands { 0.0 } else { reach.slows_ms },
            ..reach
        })
    })[usize::from(vehicle)]
}

/// The host's cars and people are said ten times a second, and turn less than a player.
const IN_THE_STREETS: Reach = Reach {
    ahead_ms: 340.0,
    pull: 6.0,
    fade_ms: 180.0,
    hardest: 70.0,
    jolt_m: 0.06,
    jump_m: 9.0,
    hardest_turn: 0.0,
    // (A host says nothing for its cars while its game stands still.)
    slows_ms: 0.0,
};

/// The way of one of the host's cars or people.
#[derive(Clone, Debug)]
pub struct StreetWay(Course);

impl StreetWay {
    pub const fn new() -> Self {
        Self(Course::new())
    }

    /// Where it was `age_ms` ago.
    pub fn hear(&mut self, now_ms: u32, age_ms: u32, pos: [f32; 3], vel: [f32; 3], yaw_deg: f32) {
        let stamp_ms = now_ms.wrapping_sub(age_ms);
        // (How it turns is not said.)
        let yaw_rate_deg_s = self.0.newest().map_or(0.0, |last| {
            let ms = stamp_ms.wrapping_sub(last.stamp_ms) as i32;
            let rate = shortest_angle_delta_deg(last.yaw_deg, yaw_deg) * 1000.0 / ms.max(1) as f32;
            let drives = dist3(vel, [0.0; 3]) > 2.0 && (40..=400).contains(&ms);
            if drives && rate.abs() < 90.0 {
                rate
            } else {
                0.0
            }
        });
        if self
            .0
            .newest()
            .is_some_and(|last| dist3(last.pos, pos) > ELSEWHERE_M)
        {
            self.0.forget();
        }
        let place = PoseSnapshot {
            stamp_ms,
            pos,
            vel,
            yaw_deg,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            yaw_rate_deg_s,
        };
        self.0.hear(place, now_ms, Self::reach());
    }

    /// Where it is.
    pub fn look(&mut self, now_ms: u32) -> Option<EvaluatedPose> {
        self.0
            .look(now_ms, Self::reach(), 0.0)
            .map(|shown| shown.pose)
    }

    fn reach() -> &'static Reach {
        static REACH: std::sync::OnceLock<Reach> = std::sync::OnceLock::new();
        REACH.get_or_init(|| Reach {
            ahead_ms: if reach_of(true).ahead_ms > 0.0 { IN_THE_STREETS.ahead_ms } else { 0.0 },
            ..IN_THE_STREETS
        })
    }
}

impl Default for StreetWay {
    fn default() -> Self {
        Self::new()
    }
}

/// Slower than this one that stands does not turn, in degrees a second.
const TURNS_ON_THE_SPOT_DEG_S: f32 = 3.0;

/// How old the places of the host's streets are that this update hands on.
static STREETS_AGE_MS: AtomicU32 = AtomicU32::new(0);

pub fn streets_age_ms() -> u32 {
    STREETS_AGE_MS.load(Ordering::Relaxed)
}

/// Places of the host's streets came, taken at `stamp` of the host's clock: when that was, by this PC's.
fn note_streets(rt: &mut CoopRuntime, host: u32, stamp: Option<u32>, came_ms: u64) -> u32 {
    let rtt_ms = rt.last_rtt_ms;
    let Some(peer) = rt.peers.iter_mut().find(|p| p.peer_id == host) else {
        return came_ms as u32;
    };
    let clocks = (
        &peer.ways.clock,
        &mut peer.ways.said,
        &mut peer.clock_mapper,
    );
    let at_ms = match stamp {
        Some(stamp) => moment_of(clocks, stamp, came_ms as u32, rtt_ms),
        None => (came_ms as u32).wrapping_sub(rtt_ms.unwrap_or(0).min(1_000) / 2),
    };
    let age_ms = (coop_now_ms() as u32).wrapping_sub(at_ms) as i32;
    STREETS_AGE_MS.store(age_ms.clamp(0, 2_000) as u32, Ordering::Relaxed);
    at_ms
}

/// The most a word there and back is believed to take before the players' clocks are known, a fifth of a second later. The
/// first measured in a session may be of its beginning, over a second: the line was then taken for that slow, and the
/// player drawn a third of a second late for the first three.
const GUESSED_RTT_MS: u32 = 240;

/// The moment `stamp` of a player's clock is in this PC's, of a packet that came at `came_ms`. Until they said what their
/// clock shows, or when they never do (an older game): by the packets that took the least time, and half of `rtt_ms`.
///
/// What is known of the way changes, and with it what every moment is taken for: a place must not seem older than the one
/// before it for that, or it is taken for one that came late, and they stand until the next.
fn moment_of(
    (clock, said, guess): (&PeerClock, &mut Option<(u32, u32)>, &mut SenderClockMapper),
    stamp: u32,
    came_ms: u32,
    rtt_ms: Option<u32>,
) -> u32 {
    let guessed = guess.map_timestamp(stamp, came_ms);
    let at = match clock.ours(stamp) {
        Some(at) if stamp != 0 => at,
        _ => guessed.wrapping_sub(rtt_ms.unwrap_or(0).min(GUESSED_RTT_MS) / 2),
    };
    // Nothing comes before it left, nor from long ago.
    let took = came_ms.wrapping_sub(at) as i32;
    let mut at = came_ms.wrapping_sub(took.clamp(0, 2_000) as u32);
    let before = said.map(|(stamp_before, at)| (stamp.wrapping_sub(stamp_before) as i32, at));
    if let Some((since @ 1..=1_000, before)) = before {
        // (Three quarters of the time between the two at least.)
        let least = before.wrapping_add((since as u32 * 3 / 4).max(1));
        if at.wrapping_sub(least) as i32 <= 0 && came_ms.wrapping_sub(least) as i32 >= 0 {
            at = least;
        }
    }
    if before.is_none_or(|(since, _)| since > 0) {
        *said = Some((stamp, at));
    }
    at
}

/// The places in a packet, on foot and of the vehicle they are in.
struct Places {
    at_ms: u32,
    came_ms: u32,
    foot: [f32; 3],
    vehicle: Option<[f32; 3]>,
}

/// A player gave their place, and their vehicle's.
fn hear_places(ways: &mut Ways, at: &Places, pkt: &CoopPacket) {
    let hear = |course: &mut Course, place: PoseSnapshot, vehicle: bool| {
        if course
            .newest()
            .is_some_and(|last| dist3(last.pos, place.pos) > ELSEWHERE_M)
        {
            course.forget();
        }
        course.hear(place, at.came_ms, reach_of(vehicle));
        // (The word of a game that stands still is no place they were at.)
        course.newest().is_some_and(|last| last.stamp_ms == at.at_ms)
    };
    let foot = PoseSnapshot {
        stamp_ms: at.at_ms,
        pos: at.foot,
        vel: pkt.vel,
        yaw_deg: pkt.heading_deg,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        yaw_rate_deg_s: 0.0,
    };
    if hear(&mut ways.foot, foot, false) && at.vehicle.is_none() {
        ways.drawn.truly(at.at_ms, foot.pos, foot.vel, false);
    }
    if let Some(pos) = at.vehicle {
        let vehicle = PoseSnapshot {
            pos,
            yaw_deg: pkt.veh_heading_deg,
            pitch_deg: pkt.veh_pitch_deg,
            roll_deg: pkt.veh_roll_deg,
            yaw_rate_deg_s: pkt.veh_yaw_rate_deg_s,
            ..foot
        };
        if hear(&mut ways.vehicle, vehicle, true) {
            ways.drawn.truly(at.at_ms, vehicle.pos, vehicle.vel, true);
        }
    }
}

/// Where a player is drawn: their vehicle, or themselves on foot, and how fast they go.
type Drawn = (Option<EvaluatedPose>, Option<EvaluatedPose>, [f32; 3]);

/// Brings what is drawn of a player to now. One who stands is held where they are drawn (the engine's rule), so that
/// nothing trembles.
fn draw_now(peer: &mut RemotePeer, now_ms: u64) -> Drawn {
    let vehicle = peer.in_vehicle;
    let (reach, now) = (reach_of(vehicle), now_ms as u32);
    let held = if vehicle {
        peer.interp_veh_pos
    } else {
        peer.interp_pos
    };
    let course = if vehicle {
        &mut peer.ways.vehicle
    } else {
        &mut peer.ways.foot
    };
    let seen = course.look(now, reach, 0.0);
    for _ in 0..course.take_jumps() {
        crate::meter::jump(peer.peer_id);
    }
    let Some(Shown {
        mut pose,
        mut mends,
        turns: turning,
    }) = seen
    else {
        return (None, None, peer.last_vel);
    };
    let (off, speed) = (dist3(held, pose.pos), dist3(pose.vel, [0.0; 3]));
    let turned = |from: f32, to: f32| shortest_angle_delta_deg(from, to).abs();
    if !vehicle {
        let was = peer.ped_settled;
        let turns = turned(peer.interp_heading_deg, pose.yaw_deg);
        peer.ped_settled = update_stationary_ped_settle(was, off, speed, turns);
        if peer.ped_settled {
            (pose.pos, pose.vel) = (held, [0.0; 3]);
            pose.yaw_deg = peer.interp_heading_deg;
        } else if was {
            // From where they were held, not at once to where they should have been.
            (pose.pos, _) = peer.ways.foot.goes_from(held, reach);
        }
        peer.interp_pos = pose.pos;
        peer.interp_heading_deg = pose.yaw_deg.rem_euclid(360.0);
        return (None, Some(pose), pose.vel);
    }
    let was = peer.veh_parked_settled;
    let turns = turned(peer.interp_veh_heading_deg, pose.yaw_deg)
        .max(turned(peer.interp_veh_pitch_deg, pose.pitch_deg))
        .max(turned(peer.interp_veh_roll_deg, pose.roll_deg));
    peer.veh_parked_settled = update_stationary_vehicle_settle(was, off, speed, turns);
    if let Some(turning) = turning {
        // As it turns as shown, and not as they said last; who turns on the spot, by their word, does not stand. (A heading
        // that is a quarter of a degree to and fro says nothing of the kind.)
        peer.veh_yaw_rate_deg_s = turning;
        peer.veh_parked_settled &= peer.ways.vehicle.turned_at().abs() < TURNS_ON_THE_SPOT_DEG_S;
    }
    if peer.veh_parked_settled {
        peer.veh_yaw_rate_deg_s = 0.0;
        (pose.pos, pose.vel, mends) = (held, [0.0; 3], [0.0; 3]);
        pose.yaw_deg = peer.interp_veh_heading_deg;
        pose.pitch_deg = peer.interp_veh_pitch_deg;
        pose.roll_deg = peer.interp_veh_roll_deg;
        pose.rot_quat = peer.interp_veh_quat;
    } else if was {
        (pose.pos, mends) = peer.ways.vehicle.goes_from(held, reach);
    }
    peer.interp_veh_pos = pose.pos;
    peer.interp_veh_quat = pose.rot_quat;
    (
        peer.interp_veh_heading_deg,
        peer.interp_veh_pitch_deg,
        peer.interp_veh_roll_deg,
    ) = (pose.yaw_deg, pose.pitch_deg, pose.roll_deg);
    let goes = pose.vel;
    pose.vel = std::array::from_fn(|i| goes[i] + mends[i]);
    (Some(pose), None, goes)
}

/// Asks the players for the time: often as they come, then once a second. In a session with a door only: who is in one
/// has this version, and answers.
fn ask_the_time(rt: &mut CoopRuntime, now_ms: u64) {
    if rt.door.is_none() {
        return;
    }
    let mut asks = Vec::new();
    for p in &mut rt.peers {
        let every = if p.ways.clock.answers() < FIRST_ANSWERS {
            ASK_FIRST_MS
        } else {
            ASK_MS
        };
        if p.ways.asked_ms == 0 || now_ms.saturating_sub(p.ways.asked_ms) >= every {
            p.ways.asked_ms = now_ms;
            asks.push(p.peer_id);
        }
    }
    for to in asks {
        let ask = TimePacket {
            peer_id: rt.local_peer_id,
            to,
            asked_ms: now_ms as u32,
            answer: None,
        };
        send_raw_to_peer_locked(rt, to, None, &ask.encode());
    }
}

/// A question for the time, or an answer to one of this PC's; a direct host passes on what is for another.
fn hear_the_time(rt: &mut CoopRuntime, heard: &TimePacket, came_ms: u64) {
    if heard.to != rt.local_peer_id {
        if is_direct_host(rt) && rt.peers.iter().any(|p| p.peer_id == heard.to) {
            send_raw_to_peer_locked(rt, heard.to, None, &heard.encode());
        }
        return;
    }
    match heard.answer {
        None => {
            let answer = Some((came_ms as u32, coop_now_ms() as u32));
            let back = TimePacket {
                peer_id: rt.local_peer_id,
                to: heard.peer_id,
                asked_ms: heard.asked_ms,
                answer,
            };
            send_raw_to_peer_locked(rt, heard.peer_id, None, &back.encode());
        }
        Some((came, left)) => {
            if let Some(p) = rt.peers.iter_mut().find(|p| p.peer_id == heard.peer_id) {
                p.ways
                    .clock
                    .hear(heard.asked_ms, came, left, came_ms as u32);
            }
        }
    }
}

/// Whether who is within fifty metres is told this player's place at every frame, as far as the line goes: with four others
/// at most. How long a word takes says nothing of how many may be sent, and 60 places a second are 13 kB. It was so below
/// 25 ms alone, and a line of 24 to 26 ms had 60 a second or 30, from one second to the next. From 120 ms on the engine
/// sends less by itself.
fn near_at_every_frame(rtt_ms: u32, others: usize) -> bool {
    rtt_ms < 120 && others <= 4
}

/// `LEONIDA_ONLINE_OFTEN=0`: a player's place is said more seldom from 50 m on, and ten times a second at rest, as before.
fn tells_often() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("LEONIDA_ONLINE_OFTEN").is_ok_and(|v| v.trim() == "0");
        if off {
            tracing::info!("online: this player's place is said as often as before (LEONIDA_ONLINE_OFTEN=0)");
        }
        !off
    })
}

/// Who is nearer than this is told at every picture ([`near_at_every_frame`]): wherever this player is drawn at theirs.
fn always_told_within_m() -> f32 {
    if tells_often() { 300.0 } else { 50.0 }
}

/// How often a place is said while nothing of it changes: whoever sets off is known to do so by the next word.
fn at_rest_every_ms() -> u64 {
    if tells_often() { 33 } else { 100 }
}

/// Whether a packet is due after `every_ms`, `since_ms` after the last one, in a game whose frame took `frame_s`: a frame
/// before its time rather than one after. A PC with 28 frames a second and a packet every 33 or 40 ms sent one every other
/// frame, 20 a second.
fn is_due(since_ms: u64, every_ms: u64, frame_s: f32) -> bool {
    since_ms as f32 + frame_s * 400.0 >= every_ms as f32
}

#[cfg(test)]
mod leonida_course_tests {
    use super::*;

    #[test]
    fn a_slow_game_sends_at_every_frame_and_a_quick_one_does_not() {
        for (frame_ms, every, sends) in [
            (36, 33, 1),
            (36, 40, 1),
            (31, 40, 1),
            (17, 16, 1),
            (17, 25, 2),
            (17, 33, 2),
            (17, 40, 2),
            (36, 100, 3),
            (67, 33, 1),
        ] {
            let due = (1..)
                .find(|n| is_due(n * frame_ms, every, frame_ms as f32 / 1000.0))
                .unwrap();
            assert_eq!(due, sends, "{frame_ms} ms a frame, every {every} ms");
        }
    }

    #[test]
    fn a_place_is_never_from_the_future_nor_from_long_ago() {
        let (mut clock, mut guess) = (PeerClock::default(), SenderClockMapper::new());
        let mut said = None;
        for (stamp, came) in [
            (1_000, 5_000),
            (1_040, 5_030),
            (900, 5_050),
            (4_000_000, 5_060),
            (0, 5_070),
        ] {
            let clocks = (&clock, &mut said, &mut guess);
            let at = moment_of(clocks, stamp, came, Some(40));
            assert!(
                at <= came && came - at <= 2_000,
                "{stamp}: {at}, came {came}"
            );
        }
        assert!(clock.hear(10_000, 3_020, 3_025, 10_045));
        let clocks = (&clock, &mut None, &mut guess);
        assert_eq!(moment_of(clocks, 3_100, 10_150, None), 10_100);
    }

    #[test]
    fn a_slow_beginning_is_no_slow_line() {
        let (clock, mut said, mut guess) = (PeerClock::default(), None, SenderClockMapper::new());
        let at = moment_of((&clock, &mut said, &mut guess), 1_000, 6_000, Some(4_000));
        assert!((5_880..=6_000).contains(&at), "{at}");
    }

    #[test]
    fn what_is_learnt_of_the_way_makes_no_place_older_than_the_one_before() {
        let (clock, mut guess, mut said) = (PeerClock::default(), SenderClockMapper::new(), None);
        let mut at = |stamp: u32, rtt: Option<u32>| {
            moment_of((&clock, &mut said, &mut guess), stamp, stamp + 5_000, rtt)
        };
        // 300 ms there and back, which is known from the second packet on.
        let (first, second) = (at(1_000, None), at(1_036, Some(300)));
        assert!(second > first, "{first}, then {second}");
        let mut last = second;
        for stamp in (1_072..2_500).step_by(36) {
            let now = at(stamp, Some(300));
            assert!(now - last >= 27, "at {stamp}");
            last = now;
        }
        let right = 2_500 - (2_500 - 1_072) % 36 + 4_850;
        assert!(
            last.abs_diff(right) <= 36,
            "half of the way is taken off by then: {last}, not {right}"
        );
    }
}
