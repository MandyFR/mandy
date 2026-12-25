// How what stands here for another player's vehicle turns: included into `hook.rs`. Written for Leonida.
//
// The engine turned it by a spring with a brake on it, and by a third of the speed theirs turns at: at two hundred degrees a
// second, a turn on the handbrake, it came after theirs by a tenth of a turn, went on turning when theirs had stopped, and
// as soon as it stood it was not turned any more, however far off it was. Now it turns as fast as theirs does, and a
// quarter of what is missing by the next update besides, as its place is made good; at a stand as well.
//
// How a vehicle on the ground leans is the ground's here and its springs': that is left to them up to a few degrees, as
// before.

/// `LEONIDA_ONLINE_TURNS=0`: turned as before.
pub(crate) fn turns_with_theirs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_TURNS")
}

/// How one is to turn until the next update.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TurnOf {
    /// How far off it is, in radians.
    off_rad: f32,
    /// Its turning speed, in radians a second around the axes of the world.
    speed: [f32; 3],
    /// It is to turn at a stand too.
    at_a_stand: bool,
}

/// The least that is made good, and the slowest turn that is one: degrees, and degrees a second.
const TURN_LEAST_DEG: f32 = 0.35;
const TURN_SLOWEST_DEG_S: f32 = 1.0;
/// It turns no faster than this, in radians a second (a turn a second).
const TURN_MOST: f32 = 6.28;

fn cross_of(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot_of(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `is` and `to`: right, ahead and up of the one here and of theirs, which turns at `goes_deg_s`; `speed`: how the one here
/// turns now. `leans`: how it leans is its own (it has wheels, or floats).
fn turn_of(is: [[f32; 3]; 3], to: [[f32; 3]; 3], speed: [f32; 3], goes_deg_s: f32, dt_s: f32, leans: bool) -> TurnOf {
    let (off_rad, mut before) = compute_pd_ang_vel_world(is[0], is[1], is[2], to[0], to[1], to[2], speed);
    if !turns_with_theirs() {
        if goes_deg_s.is_finite() && goes_deg_s.abs() > 0.5 {
            let more = (goes_deg_s.to_radians() * 0.35).clamp(-3.5, 3.5);
            before[2] = (before[2] + more).clamp(-6.0, 6.0);
        }
        return TurnOf { off_rad, speed: before, at_a_stand: false };
    }
    // What brings it there, as a turn around an axis, as long as it is far.
    let sum = (0..3).map(|i| cross_of(is[i], to[i])).fold([0.0; 3], |a, b| std::array::from_fn(|c| a[c] + 0.5 * b[c]));
    let long = dot_of(sum, sum).sqrt();
    let missing = if long > 1e-5 && off_rad.is_finite() { sum.map(|c| c * off_rad / long) } else { [0.0; 3] };
    let gain = (0.25 / dt_s.clamp(0.001, 0.1)).min(8.0);
    if !leans {
        // An aircraft banks: its heading turns around the vertical, wherever its own up is.
        let vertical = [0.0, 0.0, if goes_deg_s.is_finite() { goes_deg_s.to_radians() } else { 0.0 }];
        let speed = std::array::from_fn(|c| {
            let c = vertical[c] + missing[c] * gain;
            if c.is_finite() { c.clamp(-TURN_MOST, TURN_MOST) } else { 0.0 }
        });
        // (One that stands stands on its own wheels, up to what the engine let be.)
        let turned = missing[2].abs() > TURN_LEAST_DEG.to_radians() || goes_deg_s.abs() > TURN_SLOWEST_DEG_S;
        return TurnOf { off_rad, speed, at_a_stand: turned || off_rad > crate::coop::VEH_ORIENT_SNAP_DEADBAND_RAD };
    }
    let up = to[2];
    let (turn, lean) = (dot_of(missing, up), cross_of(up, cross_of(missing, up)));
    let goes = if goes_deg_s.is_finite() { goes_deg_s.to_radians() } else { 0.0 };
    let least = turn.abs() > TURN_LEAST_DEG.to_radians() || goes.abs() > TURN_SLOWEST_DEG_S.to_radians();
    let around = if least { (goes + turn * gain).clamp(-TURN_MOST, TURN_MOST) } else { 0.0 };
    let speed_up = dot_of(speed, up);
    let leaning: [f32; 3] = std::array::from_fn(|c| speed[c] - up[c] * speed_up);
    let far_over = dot_of(lean, lean).sqrt() > crate::coop::VEH_ORIENT_SNAP_DEADBAND_RAD;
    // (As the engine did.)
    let lean: [f32; 3] =
        if far_over { std::array::from_fn(|c| lean[c] * 5.5 - leaning[c] * 0.35) } else { leaning.map(|c| c * 0.85) };
    let speed = std::array::from_fn(|c| {
        let c = up[c] * around + lean[c];
        if c.is_finite() { c.clamp(-TURN_MOST, TURN_MOST) } else { 0.0 }
    });
    TurnOf { off_rad, speed, at_a_stand: least }
}

/// How often what the title says of a vehicle's turning was what its headings say: it is believed from
/// [`TURNING_PROVEN`] on. (In radians, the other way round, or not of this vehicle, it never gets there.) And of which
/// vehicle, by its number: what a car has proven says nothing of a boat.
static TURNING_AGREES: AtomicU32 = AtomicU32::new(0);
static TURNING_OF: AtomicU32 = AtomicU32::new(0);
/// (Within the first turn of a vehicle, in a slow game as well: one that is no such thing does not agree once.)
const TURNING_PROVEN: u32 = 8;
const TURNING_SURE: u32 = 200;
/// A turn slower than this, in degrees a second, proves nothing.
const TURN_TELLS_DEG_S: f32 = 15.0;

/// How fast this PC's own vehicle turns, in degrees a second: `measured` from its headings at two updates and the time
/// between those, which is not the time the title moved it on by: a fifth wrong, now more, now less. `title`: as the
/// title's own physics has it, if that can be read. `vehicle`: its number, and whether it is an aircraft, whose heading
/// turns by more than its turning around the vertical, as it banks and climbs: that one is measured.
fn own_turning((number, flies): (u32, bool), title: Option<f32>, measured: f32) -> f32 {
    if TURNING_OF.swap(number, Ordering::Relaxed) != number {
        TURNING_AGREES.store(0, Ordering::Relaxed);
    }
    let title = title.filter(|_| !flies);
    let Some(title) = title.filter(|t| t.is_finite() && turns_with_theirs()) else { return measured };
    let was = TURNING_AGREES.load(Ordering::Relaxed);
    let mut agrees = was;
    if measured.abs().max(title.abs()) > TURN_TELLS_DEG_S {
        let same = (title - measured).abs() < 5.0 + 0.4 * measured.abs();
        agrees = if same { (was + 1).min(TURNING_SURE) } else { was.saturating_sub(3) };
        TURNING_AGREES.store(agrees, Ordering::Relaxed);
    }
    if (was < TURNING_PROVEN) != (agrees < TURNING_PROVEN) {
        let is = if agrees < TURNING_PROVEN { "not believed" } else { "believed" };
        tracing::info!("online: the title's own turning speed is {is}: {title:.0} degrees a second, {measured:.0} as measured");
    }
    if agrees < TURNING_PROVEN { measured } else { title.clamp(-360.0, 360.0) }
}

#[cfg(test)]
pub(crate) fn leonida_own_turning(title: Option<f32>, measured: f32) -> f32 {
    own_turning((1, false), title, measured)
}

/// The same of a heading alone, in degrees: for the bench of two engines.
#[cfg(test)]
pub(crate) struct LeonidaTurn {
    pub(crate) off_rad: f32,
    pub(crate) deg_s: f32,
    pub(crate) at_a_stand_deg_s: Option<f32>,
}

#[cfg(test)]
pub(crate) fn leonida_turn_of(is: (f32, f32), to: (f32, f32), dt_s: f32) -> LeonidaTurn {
    let axes = |yaw: f32| {
        let (s, c) = yaw.to_radians().sin_cos();
        [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
    };
    let turn = turn_of(axes(is.0), axes(to.0), [0.0, 0.0, is.1.to_radians()], to.1, dt_s, true);
    let deg_s = turn.speed[2].clamp(-5.5, 5.5).to_degrees();
    LeonidaTurn { off_rad: turn.off_rad, deg_s, at_a_stand_deg_s: turn.at_a_stand.then_some(deg_s) }
}

#[cfg(test)]
mod leonida_turns_tests {
    use super::*;

    const FLAT: [f32; 3] = [0.0; 3];

    /// Right, ahead and up of who looks at `yaw` and leans to the side by `roll`, in degrees.
    fn axes(yaw: f32, roll: f32) -> [[f32; 3]; 3] {
        let ((s, c), (sr, cr)) = (yaw.to_radians().sin_cos(), roll.to_radians().sin_cos());
        [[c * cr, s * cr, -sr], [-s, c, 0.0], [c * sr, s * sr, cr]]
    }

    /// Theirs turns at `rate` for half a second and then stands; the one here is turned as said, 60 times a second: how far
    /// off it is at the worst, and a second after.
    fn follows(rate: f32) -> (f32, f32) {
        const S: f32 = 1.0 / 60.0;
        let (mut theirs, mut here, mut worst) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..90 {
            let goes = if i < 30 { rate } else { 0.0 };
            let turn = turn_of(axes(here, 0.0), axes(theirs, 0.0), FLAT, goes, S, true);
            here += turn.speed[2].to_degrees() * S;
            theirs += goes * S;
            worst = worst.max((theirs - here).abs());
        }
        (worst, (theirs - here).abs())
    }

    #[test]
    fn it_turns_with_theirs_and_stops_with_it() {
        for rate in [20.0, 90.0, 190.0, -260.0] {
            let (worst, after) = follows(rate);
            assert!(worst < 1.0 && after < 0.5, "{rate} deg/s: {worst} off, {after} at the end");
        }
    }

    #[test]
    fn at_a_stand_it_is_turned_the_right_way_too() {
        let turn = turn_of(axes(0.0, 0.0), axes(40.0, 0.0), FLAT, 0.0, 1.0 / 60.0, true);
        assert!(turn.at_a_stand && turn.speed[2] > 1.0, "{turn:?}");
        let turn = turn_of(axes(40.0, 0.0), axes(40.1, 0.0), FLAT, 0.0, 1.0 / 60.0, true);
        assert!(!turn.at_a_stand && turn.speed[2].abs() < 0.01, "it is there: {turn:?}");
    }

    #[test]
    fn how_a_car_leans_on_its_springs_is_left_to_it_and_an_aircraft_leans_as_theirs() {
        let lean = |leans, by| turn_of(axes(0.0, 0.0), axes(0.0, by), FLAT, 0.0, 1.0 / 60.0, leans).speed;
        assert_eq!(lean(true, 3.0), FLAT);
        assert!(lean(true, 30.0)[1].abs() > 0.5, "it lies on its side there: {:?}", lean(true, 30.0));
        assert!(lean(false, 3.0)[1].abs() > 0.2, "{:?}", lean(false, 3.0));
        // And turning does not make it lean.
        let turning = turn_of(axes(0.0, 0.0), axes(20.0, 3.0), FLAT, 100.0, 1.0 / 60.0, true).speed;
        let up = axes(20.0, 3.0)[2];
        let around = dot_of(turning, up);
        let besides = cross_of(turning, up);
        assert!(around > 2.0 && dot_of(besides, besides).sqrt() < 0.01, "{turning:?}");
    }

    #[test]
    fn an_aircraft_that_banks_turns_around_the_vertical_and_is_where_it_should_be() {
        // On its side by 50 degrees, half a turn in three seconds.
        const S: f32 = 1.0 / 60.0;
        let (mut here, mut theirs) = (axes(0.0, 50.0), 0.0f32);
        let mut worst = 0.0f32;
        for _ in 0..180 {
            let turn = turn_of(here, axes(theirs, 50.0), FLAT, 60.0, S, false);
            theirs += 60.0 * S;
            // (Turned by its speed, as the physics does: exactly around the axis.)
            let fast = dot_of(turn.speed, turn.speed).sqrt();
            let (axis, by) = (turn.speed.map(|c| c / fast.max(1e-6)), fast * S);
            here = here.map(|v| {
                let (aside, over) = (cross_of(axis, v), dot_of(axis, v) * (1.0 - by.cos()));
                std::array::from_fn(|c| v[c] * by.cos() + aside[c] * by.sin() + axis[c] * over)
            });
            let to = axes(theirs, 50.0);
            worst = worst.max((0..3).map(|i| dot_of(here[i], to[i]).clamp(-1.0, 1.0).acos().to_degrees()).fold(0.0, f32::max));
        }
        assert!(worst < 0.5, "{worst} degrees off");
    }

    #[test]
    fn the_titles_own_turning_is_believed_once_it_has_proven_right() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let own = |title, measured| own_turning((7, false), title, measured);
        let drives = |of: fn(f32) -> f32| {
            TURNING_AGREES.store(0, Ordering::Relaxed);
            // (A half turn, measured a fifth wrong, now more, now less.)
            (0..60).map(|i| if i % 2 == 0 { 160.0 } else { 220.0 }).map(|m| own(Some(of(190.0)), m)).last()
        };
        assert_eq!(drives(|r| r), Some(190.0));
        TURNING_AGREES.store(0, Ordering::Relaxed);
        let first: Vec<f32> = (0..9).map(|_| own(Some(190.0), 160.0)).collect();
        assert_eq!((first[0], first[8]), (160.0, 190.0), "before the first turn is over: {first:?}");
        assert_eq!(own(Some(3.0), 9.0), 3.0, "a slow turn proves nothing, and it is believed still");
        assert_eq!(own(None, 12.0), 12.0);
        // Not in another vehicle, until that one has proven it too; nor ever in an aircraft.
        assert_eq!(own_turning((8, false), Some(3.0), 9.0), 9.0, "a boat got into after the car");
        assert_eq!(drives(|r| r), Some(190.0));
        assert_eq!(own_turning((7, true), Some(100.0), 60.0), 60.0, "an aircraft that banks");
        assert_eq!(drives(f32::to_radians), Some(220.0), "in radians");
        assert_eq!(own(Some(-5.0), 9.0), 9.0);
        assert_eq!(drives(|r| -r), Some(220.0), "the other way round");
        TURNING_AGREES.store(0, Ordering::Relaxed);
    }
}
