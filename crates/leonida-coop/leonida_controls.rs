// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: the wheel and the pedals of the vehicle
// that stands here for another player's. Written for Leonida.
//
// The title keeps a vehicle's controls as values that whoever works them writes at each update, with a word on how; once
// an update it makes the values out of what was written, and one nobody wrote goes back to nothing. The engine wrote the
// wheel and the foot with the word the title's own scripts have for a *bias*: the value is added to the one there is, and
// the sum is what there is at the next update. So a foot on the throttle for a moment was a foot flat on the floor soon
// after, and from then on for good: the nothing told of a player who had let go was added to it, and changed nothing. Each
// player saw the other's car, at a stand, spin its wheels at full throttle, and its front wheels at full lock.
//
// Here each is written as what it is, over whatever the title would have a driver of its own do.

// The lamps at the back are part of it. The title lights them itself, wherever it draws a vehicle's lamps, for as long as its
// brake is down at all: the very control that is written here. What the engine had for them is something else. The mark it
// read says that all of a vehicle's lamps are to be made anew at their next update, which then takes it off; and the function
// it called has that done, and puts something of its own on each lamp or takes it off. So a friend was said to brake when their
// lamps were made anew, for whatever reason, and all lamps of their car here were each time that they did brake; and of each
// car of the host's streets that mark was told among its harm.

/// `LEONIDA_ONLINE_BRAKE_LAMPS=0`: with the mark and the function as before.
fn brake_lamps_are_the_titles() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_BRAKE_LAMPS")
}

/// The brake of one of the host's cars that brakes: down at all, it lights the lamps.
const LIGHTS_THE_LAMPS: f32 = 0.02;

/// One of the host's cars, that goes along its way here: whether its driver brakes there is seen by the lamps at its back
/// (`leonida_slows.rs`). `drives`: somebody has its wheel. Who sits at it here has nothing to do and may do anything with the
/// foot: while it goes, that is said at each update either way. Its way is its host's all the same: it is given its speed anew at
/// each update.
fn show_its_brakes(base: u64, rvas: &RvaTable, veh: u64, net_id: u32, drives: bool, goes: [f32; 3]) {
    if !crate::coop::leonida_street_brakes_are_shown() || !brake_lamps_are_the_titles() || rvas.fn_veh_ctrl_set_channel == 0 {
        return;
    }
    let brakes = drives && crate::coop::leonida_street_brakes(net_id);
    if !brakes && dist3m(goes, [0.0; 3]) < 0.35 {
        return;
    }
    let Some(controls) = controls_of(base, rvas, veh) else { return };
    // SAFETY: as in `work_the_controls`.
    let write: extern "system" fn(u64, u64, *const CtrlChanVal, u32, u32) =
        unsafe { std::mem::transmute((base + rvas.fn_veh_ctrl_set_channel) as usize) };
    let val = if brakes { LIGHTS_THE_LAMPS } else { 0.0 };
    write(controls, VEH_CTRL_CHAN_BRAKE, &CtrlChanVal { val, flags: 0, _pad: [0; 2] }, IN_PLACE, 0);
}

/// How a control is written: it takes the place of what others write at this update.
const IN_PLACE: u32 = 1;
/// As the engine did: added to what there is.
const AS_BEFORE: u32 = 0x1002;

/// `LEONIDA_ONLINE_CONTROLS=0`: the wheel and the foot are written as before.
fn how_controls_are_written() -> u32 {
    static ON: OnceLock<bool> = OnceLock::new();
    if stays_on(&ON, "LEONIDA_ONLINE_CONTROLS") { IN_PLACE } else { AS_BEFORE }
}

const VEH_CTRL_CHAN_BRAKE: u64 = 0x0e83_633c_0000_0000;
const VEH_CTRL_CHAN_HANDBRAKE: u64 = 0x281e_61a5_0000_0000;

/// What a player's vehicle is told to do by who drives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Controls {
    steer: f32,
    /// Less than nothing: backwards.
    throttle: f32,
    brake: f32,
    handbrake: bool,
}

impl Controls {
    /// As a player's packet has them. `at_rest`: it stands where they have it, and does not leave for an engine that turns.
    fn said(steer: f32, throttle_brake: i8, flags: u16, at_rest: bool) -> Self {
        let (throttle, brake) = crate::coop::unpack_veh_throttle_brake(throttle_brake, flags);
        Self {
            steer: if steer.is_finite() { steer.clamp(-1.0, 1.0) } else { 0.0 },
            throttle,
            // (The engine takes lit brake lamps for a foot on the brake: they are lit for the handbrake as well.)
            brake: if throttle_brake == 0 { 0.0 } else { brake },
            handbrake: at_rest || flags & crate::coop::VEH_FLAG_HANDBRAKE != 0,
        }
    }
}

impl Controls {
    /// With the brake down they give this throttle too, from 0 to 1: the wheels turn on the spot and smoke, and are not held
    /// by a handbrake that is this PC's own.
    fn with_foot(self, foot: f32, flags: u16) -> Self {
        if self.brake <= 0.0 || self.throttle != 0.0 || foot <= 0.0 || how_controls_are_written() == AS_BEFORE {
            return self;
        }
        Self { throttle: foot, handbrake: flags & crate::coop::VEH_FLAG_HANDBRAKE != 0, ..self }
    }
}

/// The throttle that is not in the state packet, for the brake is, in eighths (`leonida_looks.rs`).
fn foot_under_the_brake(throttle: f32, throttle_brake: i8, flags: u16) -> u8 {
    let brakes = throttle_brake < 0 && flags & crate::coop::VEH_FLAG_REVERSE_GEAR == 0;
    if brakes && throttle > 0.05 { (throttle.min(1.0) * 8.0).round() as u8 } else { 0 }
}

/// The controls of a road vehicle, by the title's own look-up.
fn controls_of(base: u64, rvas: &RvaTable, veh: u64) -> Option<u64> {
    let number = entity_number(rvas, veh);
    if rvas.fn_get_veh_perf_mod_comp == 0 || number == 0 || !vehicle_supports_tire_grip(veh, rvas) {
        return None;
    }
    // SAFETY: the title's own look-up by an entity's number, which answers 0 for none, on its thread.
    let of: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_veh_perf_mod_comp) as usize) };
    Some(of(number)).filter(|controls| *controls > 0x10000)
}

/// Works the controls of a vehicle for this update: each update says all of them, or the title lets go of them.
fn work_the_controls(base: u64, rvas: &RvaTable, veh: u64, to: &Controls) {
    let Some(controls) = controls_of(base, rvas, veh).filter(|_| rvas.fn_veh_ctrl_set_channel != 0) else { return };
    // SAFETY: the title's own function: `(controls, which, value, how, for how long)`, 0 for this update alone.
    let write: extern "system" fn(u64, u64, *const CtrlChanVal, u32, u32) =
        unsafe { std::mem::transmute((base + rvas.fn_veh_ctrl_set_channel) as usize) };
    let how = how_controls_are_written();
    for (which, val, how) in [
        (VEH_CTRL_CHAN_STEERING, to.steer, how),
        (VEH_CTRL_CHAN_THROTTLE, to.throttle, how),
        (VEH_CTRL_CHAN_BRAKE, to.brake, IN_PLACE),
        (VEH_CTRL_CHAN_HANDBRAKE, f32::from(u8::from(to.handbrake)), IN_PLACE),
    ] {
        write(controls, which, &CtrlChanVal { val, flags: 0, _pad: [0; 2] }, how, 0);
    }
}

/// When each vehicle was last spoken of.
static REVS_SAID: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
const REVS_SAID_EVERY_MS: u64 = 10_000;

/// One line, now and then, on a vehicle that stands here with its foot down, and what its player said.
fn note_revs_at_rest(base: u64, rvas: &RvaTable, veh: u64, said: &Controls, speed: f32, in_vehicle: bool, at_rest: bool) {
    if speed >= 0.5 || rvas.fn_veh_ctrl_get_throttle == 0 {
        return;
    }
    let Some(controls) = controls_of(base, rvas, veh) else { return };
    // SAFETY: the title's own function, as the engine calls it for this player's vehicle.
    let throttle: extern "system" fn(u64) -> f32 =
        unsafe { std::mem::transmute((base + rvas.fn_veh_ctrl_get_throttle) as usize) };
    let has = throttle(controls);
    if has.abs() <= 0.05 {
        return;
    }
    let now_ms = hook_monotonic_ms();
    let mut all = REVS_SAID.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|s| now_ms.saturating_sub(s.1) < REVS_SAID_EVERY_MS);
    if all.iter().any(|s| s.0 == veh) {
        return;
    }
    all.push((veh, now_ms));
    tracing::info!(
        "online: another player's vehicle stands with its throttle at {has:.2}: they said {:.2}, brake {:.2}, handbrake {}; in it {in_vehicle}, \
         at rest {at_rest}, {speed:.2} m/s",
        said.throttle,
        said.brake,
        said.handbrake,
    );
}

#[cfg(test)]
mod leonida_controls_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    /// The title's controls, as it keeps them: what is there, and what was written since the last update, with how.
    #[derive(Default)]
    struct Kept {
        there: [f32; 4],
        written: [Option<(f32, u32)>; 4],
    }

    static KEPT: Mutex<Kept> = Mutex::new(Kept { there: [0.0; 4], written: [None; 4] });
    static MODEL: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];
    const CHANNELS: [u64; 4] = [VEH_CTRL_CHAN_STEERING, VEH_CTRL_CHAN_THROTTLE, VEH_CTRL_CHAN_BRAKE, VEH_CTRL_CHAN_HANDBRAKE];
    /// The title's word for a value that is added to the one there is.
    const BIAS: u32 = 2;

    extern "system" fn controls_of_any(_number: u32) -> u64 {
        0x5_0000
    }

    extern "system" fn write(_: u64, channel: u64, to: *const CtrlChanVal, how: u32, _: u32) {
        let i = CHANNELS.iter().position(|c| *c == channel).expect("a control the title has");
        // SAFETY: what the engine gives the title.
        let val = unsafe { (*to).val };
        let mut kept = KEPT.lock().unwrap();
        let was = kept.written[i];
        kept.written[i] = match was {
            _ if how & BIAS != 0 => Some((was.map_or(kept.there[i], |w| w.0) + val, was.map_or(BIAS, |w| w.1))),
            // What stands for good is not written over by one that does not.
            Some((_, IN_PLACE)) if how & IN_PLACE == 0 => was,
            _ => Some((val, how)),
        };
    }

    extern "system" fn foot(_: u64) -> f32 {
        KEPT.lock().unwrap().there[1]
    }

    /// The title makes its values out of what was written, once an update.
    fn update() -> [f32; 4] {
        let mut kept = KEPT.lock().unwrap();
        let written = std::mem::take(&mut kept.written);
        kept.there = written.map(|w| w.map_or(0.0, |(val, _)| val.clamp(-1.0, 1.0)));
        kept.there
    }

    fn car(t: &mut fake_title::Title) -> u64 {
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_perf_mod_comp = of(controls_of_any as *const ());
        t.table.fn_veh_ctrl_set_channel = of(write as *const ());
        t.table.fn_veh_ctrl_get_throttle = of(foot as *const ());
        t.table.model_info_veh_type = 8;
        *KEPT.lock().unwrap() = Kept::default();
        let car = t.make(Kind::Vehicle, [100.0, 100.0, 20.0]);
        assert!(trainer::safe_write::<u64>((car + 0x20) as usize, &raw const MODEL as u64), "a car's model");
        car
    }

    /// What the engine does with a player's packet at one update of the title.
    fn told(t: &fake_title::Title, car: u64, steer: f32, foot: i8, flags: u16, at_rest: bool) -> [f32; 4] {
        apply_remote_veh_controls_and_flags(BASE, &t.table, 7, car, steer, foot, crate::coop::VEH_FLAG_ENGINE_ON | flags, at_rest, 0.4, false, 1);
        update()
    }

    #[test]
    fn a_foot_let_go_is_let_go_here_too() {
        let mut t = title();
        let car = car(&mut t);
        // A light foot for a second, and the wheel a little to the left.
        for _ in 0..60 {
            let [steer, foot, ..] = told(&t, car, 0.1, 25, 0, false);
            assert!((steer - 0.1).abs() < 0.01 && (foot - 0.2).abs() < 0.01, "as told, and no more at each update: {steer}, {foot}");
        }
        // They let go and roll, the copy a little off its place still.
        assert_eq!(told(&t, car, 0.0, 0, 0, false)[..3], [0.0; 3], "at once");
        // At a stand.
        assert_eq!(told(&t, car, 0.0, 0, 0, true), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn who_gets_out_with_the_foot_down_or_dies_leaves_no_foot_on_it() {
        let mut t = title();
        let car = car(&mut t);
        for _ in 0..60 {
            told(&t, car, 0.0, 127, 0, false);
        }
        // Nobody works them any more: the title lets go of what is not written.
        assert_eq!(update(), [0.0; 4]);
        // A dead driver's vehicle rolls on by itself, whatever its own driver would do.
        write(0, VEH_CTRL_CHAN_THROTTLE, &CtrlChanVal { val: 1.0, flags: 0, _pad: [0; 2] }, 0, 0);
        work_the_controls(BASE, &t.table, car, &Controls::default());
        assert_eq!(update(), [0.0; 4]);
    }

    /// What a player does at the wheel, by way of their game's own reading and a packet, is what the car that stands for theirs
    /// has: the wheel to the same side and as far, for it is read and written as one and the same value; and the brake, by
    /// which the title lights the lamps at the back. That their lamps are to be made anew says nothing of the brake, and those
    /// of the car here are not made anew for it.
    #[test]
    fn the_wheel_and_the_brake_are_here_as_at_their_players() {
        static LAMPS: [AtomicU64; 0x100] = [const { AtomicU64::new(0) }; 0x100];
        static MADE_ANEW: AtomicU32 = AtomicU32::new(0);
        const IS_TO_BE_MADE_ANEW: u64 = 2;
        extern "system" fn lamps_of(_: u32) -> u64 {
            LAMPS.as_ptr() as u64
        }
        extern "system" fn makes_anew(_: u64, _: u8) {
            MADE_ANEW.fetch_add(1, Ordering::SeqCst);
        }
        extern "system" fn wheel(_: u64) -> f32 {
            KEPT.lock().unwrap().there[0]
        }
        extern "system" fn brake(_: u64) -> f32 {
            KEPT.lock().unwrap().there[2]
        }
        let mut t = title();
        let car = car(&mut t);
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_lights_comp = of(lamps_of as *const ());
        t.table.fn_veh_set_brake_lights = of(makes_anew as *const ());
        t.table.fn_veh_ctrl_get_steering = of(wheel as *const ());
        t.table.fn_veh_ctrl_get_brake = of(brake as *const ());
        MADE_ANEW.store(0, Ordering::SeqCst);
        for (steer, down) in [(0.62, 0.0), (-0.62, 0.0), (0.0, 0.8), (-0.2, 0.3), (0.0, 0.0), (0.05, 1.0)] {
            for mark in [0, IS_TO_BE_MADE_ANEW] {
                LAMPS[0x584 / 8].store(mark << (8 * (0x584 % 8)), Ordering::SeqCst);
                KEPT.lock().unwrap().there = [steer, 0.0, down, 0.0];
                let (veh_steer_rad, veh_throttle_brake, veh_flags) = read_local_veh_controls_and_flags(BASE, &t.table, car);
                let harm = read_veh_damage_snapshot(BASE, &t.table, car, true);
                assert_eq!(harm.lights_state_mask & crate::coop::VEH_LIGHT_ON_BRAKES, 0, "that is no harm");
                let kind = menyoo_mp_proto::PKT_STATE;
                let said = crate::coop::CoopPacket { kind, peer_id: 7, veh_steer_rad, veh_throttle_brake, veh_flags, ..Default::default() };
                let Some(menyoo_mp_proto::MycpPacket::State(heard)) = menyoo_mp_proto::MycpPacket::decode(&said.encode()) else {
                    panic!("a player's packet")
                };
                let [has_steer, _, has_brake, _] = told(&t, car, heard.veh_steer_rad, heard.veh_throttle_brake, heard.veh_flags, false);
                assert!((has_steer - steer).abs() < 0.01 && (has_brake - down).abs() < 0.01, "{steer} {down}: {has_steer} {has_brake}");
                assert_eq!(heard.veh_flags & crate::coop::VEH_FLAG_BRAKE_LIGHTS != 0, down > 0.0, "{down}, the mark {mark}");
            }
        }
        assert_eq!(MADE_ANEW.load(Ordering::SeqCst), 0, "all lamps of it were made anew");
    }

    /// A car of the host's that brakes there has its brake down here, a little, for as long as it does; and the title's own
    /// driver is not heard while it goes.
    #[test]
    fn who_brakes_in_the_hosts_street_is_seen_to() {
        const CAR: u32 = 0x51A1_B4AE;
        let mut t = title();
        let car = car(&mut t);
        let mut at = 100.0f32;
        let mut speed = 14.0f32;
        let mut seen = Vec::new();
        for i in 0..150u32 {
            // Goes on for a second, brakes with 5 m/s² to a stand, and stands there.
            speed = if i < 30 { 14.0 } else { (speed - 5.0 * 0.033).max(0.0) };
            at += speed * 0.033;
            crate::coop::leonida_street_word_for_tests(CAR, [0.0, at, 20.0], [0.0, speed, 0.0], 50_000 + 33 * i);
            write(0, VEH_CTRL_CHAN_BRAKE, &CtrlChanVal { val: 1.0, flags: 0, _pad: [0; 2] }, 0, 0);
            show_its_brakes(BASE, &t.table, car, CAR, true, [0.0, speed, 0.0]);
            seen.push(update()[2]);
        }
        assert!(seen[1..29].iter().all(|b| *b == 0.0), "whatever its driver here does: {seen:?}");
        let on = seen.iter().position(|b| *b > 0.0).unwrap();
        assert!((31..40).contains(&on) && seen[on..].iter().all(|b| *b == LIGHTS_THE_LAMPS), "from {on} on: {seen:?}");
        // Nobody at the wheel any more, and it stands: its brake is its own.
        show_its_brakes(BASE, &t.table, car, CAR, false, [0.0; 3]);
        assert_eq!(update()[2], 0.0);
    }

    /// Were the title to take the least brake for a full one, a car of the host's would be on its way all the same: it loses
    /// what a full brake takes in the moment between two updates, and is given its speed anew.
    #[test]
    fn no_brake_holds_up_a_car_that_is_brought_along_its_way() {
        for (dt_s, speed) in [(1.0 / 60.0, 14.0f32), (1.0 / 30.0, 14.0), (1.0 / 20.0, 30.0)] {
            let (mut at, mut should) = (0.0f32, 0.0f32);
            let mut worst = 0.0f32;
            for _ in 0..(5.0 / dt_s) as usize {
                let goes = along_the_path([0.0, should - at, 0.0], [0.0, speed, 0.0], dt_s, false)[1];
                // (One g, for all of that moment.)
                at += goes * dt_s - 0.5 * 9.81 * dt_s * dt_s;
                should += speed * dt_s;
                worst = worst.max((should - at).abs());
            }
            assert!(worst < 0.04, "{worst} m behind at {speed} m/s, {dt_s} s a picture");
        }
    }

    /// Not a test: what a hundred of them take at each update, in the tests' build.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_hundred_brakes_take() {
        let mut t = title();
        let car = car(&mut t);
        for id in 0..100 {
            crate::coop::leonida_street_word_for_tests(id, [0.0; 3], [0.0, 14.0, 0.0], 50_000);
        }
        let began = Instant::now();
        for _ in 0..1_000 {
            for id in 0..100 {
                show_its_brakes(BASE, &t.table, car, id, true, [0.0, 14.0, 0.0]);
            }
        }
        println!("{:.1} us an update for a hundred cars", began.elapsed().as_secs_f64() * 1_000.0);
    }

    #[test]
    fn the_handbrake_is_no_foot_on_the_brake() {
        let mut t = title();
        let car = car(&mut t);
        let lit = crate::coop::VEH_FLAG_HANDBRAKE | crate::coop::VEH_FLAG_BRAKE_LIGHTS;
        assert_eq!(told(&t, car, 0.0, 0, lit, false), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn revs_and_a_burnout_are_seen_and_the_titles_own_driver_is_not_heard() {
        let mut t = title();
        let car = car(&mut t);
        let handbrake = crate::coop::VEH_FLAG_HANDBRAKE;
        for at_rest in [false, true] {
            write(0, VEH_CTRL_CHAN_THROTTLE, &CtrlChanVal { val: 0.0, flags: 0, _pad: [0; 2] }, 0, 0);
            let [_, foot, _, held] = told(&t, car, 0.0, 127, handbrake, at_rest);
            assert_eq!((foot, held), (1.0, 1.0), "at rest {at_rest}");
        }
        // Backwards, and on the brakes.
        assert!(told(&t, car, 0.0, -64, crate::coop::VEH_FLAG_REVERSE_GEAR, false)[1] < -0.4);
        let [_, foot, brake, _] = told(&t, car, 0.0, -127, 0, false);
        assert_eq!((foot, brake), (0.0, 1.0));
    }

    #[test]
    fn brake_and_throttle_together_are_both_seen() {
        use crate::coop::{VEH_FLAG_HANDBRAKE, pack_veh_throttle_brake};
        // What their game says of it.
        let (said, flags) = pack_veh_throttle_brake(0.9, 1.0, 0);
        assert_eq!((said, foot_under_the_brake(0.9, said, flags)), (-127, 7));
        for (throttle, brake) in [(0.9, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
            let (said, flags) = pack_veh_throttle_brake(throttle, brake, 0);
            assert_eq!(foot_under_the_brake(throttle, said, flags), 0, "{throttle} {brake}");
        }
        // And what is done with it here, where the vehicle stands.
        let is = Controls::said(0.0, said, flags, true).with_foot(0.875, flags);
        assert_eq!((is.throttle, is.brake, is.handbrake), (0.875, 1.0, false));
        let held = flags | VEH_FLAG_HANDBRAKE;
        assert!(Controls::said(0.0, said, held, true).with_foot(0.875, held).handbrake, "theirs is on");
        // A foot said a moment ago does not stay on once the brake is let go.
        assert_eq!(Controls::said(0.0, 0, 0, true).with_foot(0.875, 0), Controls { handbrake: true, ..Controls::default() });
    }
}
