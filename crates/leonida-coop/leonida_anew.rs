// A vehicle that blew up and is whole again at its player's: included into `hook.rs`. Written for Leonida.
//
// The title's repair - its scripts', its garages', a trainer's: they all end in one function - asks three of its systems to
// put the lamps, the doors and the damage right, some pictures later. What stands here for a friend's vehicle is repaired by
// it too, and that does for a door, a tyre or a smoking engine. Of one that burned out nobody could say from the function
// alone that it is whole after that, the paint and the glass included; and one that stays burnt is driven around as a wreck
// from then on. So that one is repaired, and gives way besides to a new one of the same model, which the engine asks the
// title for as it does when a stand-in's real model has come: the two change places between two pictures.

/// `LEONIDA_ONLINE_ANEW=0`: it is repaired and no more, as before.
fn wrecks_are_made_anew() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_ANEW")
}

/// The copies that are to give way to a new one: where the title has each, and its number, which no other gets.
static TO_BE_ANEW: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());
/// Whether there are any: asked for every player at every update.
static ANY_TO_BE_ANEW: AtomicBool = AtomicBool::new(false);
/// As many as there may be: a player has one that they drive and one that they left.
const ANEW_MOST: usize = 16;

fn with_those_to_be_anew(f: impl FnOnce(&mut Vec<(u64, u32)>)) {
    let mut all = TO_BE_ANEW.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut all);
    ANY_TO_BE_ANEW.store(!all.is_empty(), Ordering::Release);
}

/// What stands here for another player's vehicle cannot be made whole by the title's repair, or not surely.
fn is_made_anew(rvas: &RvaTable, veh: u64) {
    let one = (veh, entity_number(rvas, veh));
    if one.1 == 0 || !wrecks_are_made_anew() {
        return;
    }
    with_those_to_be_anew(|all| {
        // (Those that gave way, or that the title took away, are gone from here with their place.)
        all.retain(|a| a.0 != veh && entity_number(rvas, a.0) == a.1);
        all.truncate(ANEW_MOST - 1);
        all.push(one);
    });
}

/// Whether the one at `veh` is to give way. Where it is not yet known which vehicle a player has, it is taken over by nobody.
fn is_to_be_anew(rvas: &RvaTable, veh: u64) -> bool {
    ANY_TO_BE_ANEW.load(Ordering::Acquire) && veh > 0x10000 && {
        let one = (veh, entity_number(rvas, veh));
        TO_BE_ANEW.lock().unwrap_or_else(|e| e.into_inner()).contains(&one)
    }
}

/// It is a wreck again, before another took its place.
fn is_a_wreck_again(veh: u64) {
    if ANY_TO_BE_ANEW.load(Ordering::Acquire) {
        with_those_to_be_anew(|all| all.retain(|a| a.0 != veh));
    }
}

/// The session is over.
fn forget_those_to_be_anew() {
    with_those_to_be_anew(Vec::clear);
}
