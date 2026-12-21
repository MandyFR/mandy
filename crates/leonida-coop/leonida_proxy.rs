// Leonida's rules for the vehicle another player is seen in, and their log: included into
// `hook.rs`. Written for Leonida.
//
// Each rule here is one place that answers for all the engine's steps: two steps that disagree
// undo each other's work several times a second, which shows as a vehicle that blinks.

/// Up to this far another player's vehicle is held at its full model; from the second distance on
/// the title picks the model again. Between the two it keeps what it has.
const PROXY_FULL_MODEL_M: f32 = 80.0;
const PROXY_OWN_MODEL_M: f32 = 100.0;

/// Whether to hold (`true`) or give back (`false`) the full model at this distance.
fn proxy_full_model(dist_m: f32) -> Option<bool> {
    if dist_m <= PROXY_FULL_MODEL_M {
        Some(true)
    } else if dist_m > PROXY_OWN_MODEL_M {
        Some(false)
    } else {
        None
    }
}

/// Whether another player's vehicle is an aircraft on its way: it has to follow them even before
/// their character sits in it, where a car waits. Asks the model's type (5 a helicopter), not the
/// vehicle's class, whose 5 is a sports classic and whose helicopters are 15.
fn proxy_is_flying(veh: u64, rvas: &RvaTable, vel: [f32; 3]) -> bool {
    read_vehicle_type(veh, rvas).is_some_and(is_vehicle_aircraft_type_byte)
        && (vel[0].hypot(vel[1]) > 3.0 || vel[2].abs() > 1.5)
}

// The log. `LEONIDA_LOG=info,leonida_coop::proxy=debug` in a diagnostics build shows these lines
// and none of the engine's own: they name no player and no address.
const PROXY_LOG: &str = "leonida_coop::proxy";

/// A character or vehicle that stands for another player appears, goes, or changes: which and why.
fn note_proxy(peer_id: u32, what: &str, entity: u64, why: &str, dist_m: f32) {
    tracing::debug!(
        target: PROXY_LOG,
        "player {peer_id:08x}: {what} ({why}), entity {entity:#x}, {dist_m:.0} m away"
    );
}

/// How a vehicle was put back where its player says, besides by its speed.
#[derive(Clone, Copy)]
enum ProxyMove {
    /// Placed at its position, a small way off.
    Placed,
    /// Taken there at once, more than 12 m off.
    Jumped,
}

#[derive(Default)]
struct ProxyMoves {
    veh: u64,
    placed: u32,
    jumped: u32,
    worst_m: f32,
}

static PROXY_MOVES: Mutex<Vec<ProxyMoves>> = Mutex::new(Vec::new());

fn proxy_log_on() -> bool {
    tracing::enabled!(target: "leonida_coop::proxy", tracing::Level::DEBUG)
}

fn note_proxy_move(veh: u64, how: ProxyMove, off_sq: f32) {
    if !proxy_log_on() {
        return;
    }
    let Ok(mut all) = PROXY_MOVES.try_lock() else {
        return;
    };
    let i = all.iter().position(|m| m.veh == veh).unwrap_or_else(|| {
        if all.len() >= 32 {
            all.remove(0);
        }
        all.push(ProxyMoves { veh, ..ProxyMoves::default() });
        all.len() - 1
    });
    match how {
        ProxyMove::Placed => all[i].placed += 1,
        ProxyMove::Jumped => all[i].jumped += 1,
    }
    all[i].worst_m = all[i].worst_m.max(off_sq.sqrt());
}

/// Says once a second how often this vehicle had to be put back, if it had.
fn report_proxy_moves(peer_id: u32, veh: u64, seated: bool, dist_m: f32, tick: u64) {
    if tick % 60 != 0 || !proxy_log_on() {
        return;
    }
    let Some(m) = PROXY_MOVES
        .try_lock()
        .ok()
        .and_then(|mut all| all.iter().position(|m| m.veh == veh).map(|i| all.remove(i)))
    else {
        return;
    };
    tracing::debug!(
        target: PROXY_LOG,
        "player {peer_id:08x}: vehicle put back in 60 steps: {} placed, {} jumped, {:.1} m off at worst, \
         player seated {seated}, entity {veh:#x}, {dist_m:.0} m away",
        m.placed, m.jumped, m.worst_m
    );
}

#[cfg(test)]
mod leonida_proxy_tests {
    use super::*;

    /// A vehicle of this type and class, laid out as the title's: its model at 0x20.
    fn vehicle(model_type: u8, class: u8) -> (Vec<u64>, Box<[u8; 0x200]>, RvaTable) {
        let mut model = Box::new([0u8; 0x200]);
        model[0x1dc] = model_type;
        let mut veh = vec![0u64; 0x40];
        veh[4] = model.as_ptr() as u64;
        veh[0xfa / 8] = u64::from(class) << ((0xfa % 8) * 8);
        let rvas = RvaTable {
            model_info_veh_type: 0x1dc,
            veh_class_byte: 0xfa,
            ..RvaTable::default()
        };
        (veh, model, rvas)
    }

    #[test]
    fn a_helicopter_on_its_way_follows_its_player_and_a_car_waits() {
        const CRUISE: [f32; 3] = [20.0, 0.0, 0.0];
        for (model_type, class, flies) in [
            (5, 15, true),  // a helicopter
            (1, 16, true),  // a plane
            (0, 1, false),  // a saloon
            (0, 5, false),  // a sports classic: the class that is a helicopter's type
            (9, 14, false), // a boat
        ] {
            let (veh, _model, rvas) = vehicle(model_type, class);
            let at = veh.as_ptr() as u64;
            assert_eq!(proxy_is_flying(at, &rvas, CRUISE), flies, "type {model_type}");
            assert!(!proxy_is_flying(at, &rvas, [0.5, 0.0, 0.2]), "at a stand");
        }
        let (veh, _model, rvas) = vehicle(5, 15);
        assert!(proxy_is_flying(veh.as_ptr() as u64, &rvas, [0.0, 0.0, 4.0]), "climbing");
    }

    #[test]
    fn no_distance_both_holds_and_gives_back_the_full_model() {
        assert_eq!(proxy_full_model(10.0), Some(true));
        assert_eq!(proxy_full_model(80.0), Some(true));
        assert_eq!(proxy_full_model(90.0), None);
        assert_eq!(proxy_full_model(100.5), Some(false));
        assert_eq!(proxy_full_model(250.0), Some(false));
        assert_eq!(proxy_full_model(f32::NAN), None);
    }
}
