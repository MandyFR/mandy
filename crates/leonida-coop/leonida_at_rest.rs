// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: the copy of a vehicle that stands still.
// Written for Leonida.

/// The copy of another player's road vehicle that has come to rest: foot off, handbrake on. Only the handbrake: the foot
/// brake would light its lamps, which are told by their own word.
fn hold_at_rest(base: u64, rvas: &RvaTable, ent_id: u32) {
    // SAFETY: the title's own look-up by an entity's number, which answers 0 for none, on its thread.
    let controls_of: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_veh_perf_mod_comp) as usize) };
    let controls = controls_of(ent_id);
    if controls <= 0x10000 {
        return;
    }
    if rvas.fn_veh_ctrl_set_channel != 0 {
        // SAFETY: the title's own function, as `apply_remote_veh_controls_and_flags` calls it.
        let set_channel: extern "system" fn(u64, u64, *const CtrlChanVal, u32, u32) =
            unsafe { std::mem::transmute((base + rvas.fn_veh_ctrl_set_channel) as usize) };
        let nothing = CtrlChanVal { val: 0.0, flags: 0, _pad: [0; 2] };
        set_channel(controls, VEH_CTRL_CHAN_THROTTLE, &nothing, 0x1002, 0);
    }
    if rvas.fn_veh_ctrl_set_handbrake != 0 {
        // SAFETY: as above.
        let set_handbrake: extern "system" fn(u64, u8) =
            unsafe { std::mem::transmute((base + rvas.fn_veh_ctrl_set_handbrake) as usize) };
        set_handbrake(controls, 1);
    }
}

#[cfg(test)]
mod leonida_at_rest_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    static FOOT: Mutex<f32> = Mutex::new(0.0);
    static HANDBRAKE: AtomicBool = AtomicBool::new(false);
    static MODEL: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];

    extern "system" fn controls_of(_number: u32) -> u64 {
        0x5_0000
    }

    extern "system" fn set_channel(_: u64, channel: u64, to: *const CtrlChanVal, _: u32, _: u32) {
        if channel == VEH_CTRL_CHAN_THROTTLE {
            // SAFETY: what the engine gives the title.
            *FOOT.lock().unwrap() = unsafe { (*to).val };
        }
    }

    extern "system" fn set_handbrake(_: u64, on: u8) {
        HANDBRAKE.store(on != 0, Ordering::SeqCst);
    }

    #[test]
    fn a_vehicle_that_comes_to_rest_with_the_foot_down_does_not_spin_its_wheels() {
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_perf_mod_comp = of(controls_of as *const ());
        t.table.fn_veh_ctrl_set_channel = of(set_channel as *const ());
        t.table.fn_veh_ctrl_set_handbrake = of(set_handbrake as *const ());
        t.table.model_info_veh_type = 8;
        let car = t.make(Kind::Vehicle, [100.0, 100.0, 20.0]);
        assert!(trainer::safe_write::<u64>((car + 0x20) as usize, &raw const MODEL as u64), "a car's model");
        let told = |foot: i8, at_rest: bool, speed: f32| {
            let engine = crate::coop::VEH_FLAG_ENGINE_ON;
            apply_remote_veh_controls_and_flags(BASE, &t.table, 7, car, 0.0, foot, engine, at_rest, speed, false, 1);
            (*FOOT.lock().unwrap(), HANDBRAKE.load(Ordering::SeqCst))
        };
        let (foot, handbrake) = told(127, false, 0.4);
        assert!(foot > 0.9 && !handbrake, "it starts: {foot}");
        assert_eq!(told(127, true, 0.0), (0.0, true), "at rest, whatever was said last");
        assert_eq!(told(0, true, 0.0), (0.0, true));
        let (foot, handbrake) = told(127, false, 0.4);
        assert!(foot > 0.9 && !handbrake, "and starts again: {foot}");
    }
}
