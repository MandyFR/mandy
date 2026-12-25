// How whole the engine, the tank and the body of another player's vehicle are: included into `hook.rs`; what is said of them
// is in `leonida_lives_net.rs`. Written for Leonida.
//
// What stands here for a friend's vehicle takes no harm (`leonida_owner.rs`), and so it looked new until the moment it
// burned: theirs smoked from under the bonnet for a minute, and this one did not. The title keeps three lives of a vehicle,
// each from 1 to nothing, and has its smoke by them; its scripts read and set them, and so do these.

use menyoo_mp_proto::lives::{self, Lives};

/// `LEONIDA_ONLINE_LIVES=0`: the others' vehicles look whole until they burn, as before.
fn lives_are_told() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_LIVES")
}

/// The title's functions, below its script commands: `(handle) -> life` and `(handle, life)`, of the engine, the tank and
/// the body.
type LifeOf = extern "system" fn(*const trainer::ScriptHandle) -> f32;
type SetLife = extern "system" fn(*const trainer::ScriptHandle, f32);
const LIFE_OF: [&str; 3] = ["vehicle_engine_life", "vehicle_tank_life", "vehicle_body_life"];
const SET_LIFE: [&str; 3] = ["set_vehicle_engine_life", "set_vehicle_tank_life", "set_vehicle_body_life"];

/// How often they are looked at, on both sides.
const LIVES_LOOKED_AT_MS: u64 = 250;
/// Nearer than this to what it should be, of 200, a life is right.
const LIFE_NEAR: u8 = 5;
/// An engine or a tank with less may set the vehicle alight here, which its owner's word is to do: no less than that.
const LIFE_LEAST: u8 = 12;
/// One that is not taken is not tried for ever: the title takes dents off a body's life, and there may be none here.
const LIFE_TRIES: u8 = 4;

/// What a vehicle here was given last: which, its number, what, and how often.
type Given = (u64, u32, [u8; 3], u8);
static LIVES_GIVEN: Mutex<Vec<Given>> = Mutex::new(Vec::new());
static LIVES_LOOKED_MS: AtomicU64 = AtomicU64::new(0);

/// The three of a vehicle of this game's, in the packet's measure.
fn lives_here(base: u64, rvas: &RvaTable, veh: u64) -> Option<[u8; 3]> {
    let rva = LIFE_OF.map(|name| rvas.leonida_rva(name));
    if rva.contains(&0) {
        return None;
    }
    let handle = script_handle_of(base, rvas, veh)?;
    Some(rva.map(|rva| {
        // SAFETY: the title's own functions, on its thread, with the handle of a vehicle that is there.
        let life_of: LifeOf = unsafe { std::mem::transmute((base + rva) as usize) };
        lives::said(Some(life_of(&handle)))
    }))
}

/// Gives a vehicle the lives in `to` that it `has` not. The title does it by an ordinary harm, or its opposite, which one
/// that is kept from harm may refuse: that is let go of for as long as it is asked.
fn give_lives(base: u64, rvas: &RvaTable, veh: u64, has: [u8; 3], to: [u8; 3], proofs: u32) {
    let Some(handle) = script_handle_of(base, rvas, veh) else { return };
    keep_from(base, rvas, veh, 0);
    for i in (0..3).filter(|i| is_off(has[*i], to[*i])) {
        let rva = rvas.leonida_rva(SET_LIFE[i]);
        if let Some(life) = lives::meant(to[i]).filter(|_| rva != 0) {
            // SAFETY: as above.
            let set: SetLife = unsafe { std::mem::transmute((base + rva) as usize) };
            set(&handle, life);
        }
    }
    keep_from(base, rvas, veh, proofs);
}

/// Whether a life is another than it should be. One that is not known, here or there, is left alone.
fn is_off(has: u8, to: u8) -> bool {
    has <= lives::WHOLE && to <= lives::WHOLE && has.abs_diff(to) > LIFE_NEAR
}

/// Four times a second: this player's vehicle is told of, and the others' have what theirs have.
fn step_lives(base: u64, rvas: &RvaTable, now: &HarmNow) {
    if !lives_are_told() || !harm_is_the_owners() || now.now_ms.saturating_sub(LIVES_LOOKED_MS.load(Ordering::Relaxed)) < LIVES_LOOKED_AT_MS {
        return;
    }
    LIVES_LOOKED_MS.store(now.now_ms, Ordering::Relaxed);
    let whole = |veh: u64| veh > 0x10000 && is_all_there(base, rvas, veh, entity_number(rvas, veh));
    let own = Some(now.tells).filter(|veh| whole(*veh)).and_then(|veh| lives_here(base, rvas, veh));
    crate::coop::leonida_say_lives(own.map(Lives::of));
    let known: Vec<Theirs> = theirs().iter().filter(|t| t.blown_up_ms.is_none()).cloned().collect();
    let mut given = LIVES_GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    given.retain(|g| known.iter().any(|t| (t.veh, t.number) == (g.0, g.1)));
    for t in known {
        // (Their word is of the vehicle they have now; one that waits for somebody to take it is as it was made.)
        let theirs = now.vehicles.iter().any(|v| (v.peer, v.veh, v.told) == (t.owner, t.veh, true));
        let Some(said) = crate::coop::leonida_lives_of(t.owner).filter(|_| theirs && whole(t.veh)) else { continue };
        let least = |life: u8| if life < LIFE_LEAST { LIFE_LEAST } else { life };
        let to = [least(said.engine), least(said.tank), said.body];
        let Some(has) = lives_here(base, rvas, t.veh) else { continue };
        let at = given.iter().position(|g| (g.0, g.1) == (t.veh, t.number));
        if !(0..3).any(|i| is_off(has[i], to[i])) {
            // (It has them: whatever takes them again is made good again.)
            at.map(|at| given.swap_remove(at));
            continue;
        }
        let at = at.unwrap_or_else(|| {
            given.push((t.veh, t.number, to, 0));
            given.len() - 1
        });
        let (.., last, tries) = &mut given[at];
        if *last != to {
            (*last, *tries) = (to, 0);
        }
        if *tries >= LIFE_TRIES {
            continue;
        }
        *tries += 1;
        if *tries == LIFE_TRIES {
            tracing::info!("online: another player's vehicle does not take its lives here: engine, tank and body at {has:?} of 200, theirs {to:?}");
        }
        let burns = t.shown.damage_flags & crate::coop::VEH_DMG_FLAG_ON_FIRE != 0;
        give_lives(base, rvas, t.veh, has, to, if burns { PROOFS_OF_ONE_THAT_BURNS } else { PROOFS });
    }
}

/// The session is over.
fn forget_lives() {
    LIVES_GIVEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
    LIVES_LOOKED_MS.store(0, Ordering::Relaxed);
    crate::coop::leonida_forget_lives();
}

#[cfg(test)]
mod leonida_lives_tests {
    use super::fake_title::{self, BASE, Kind, proofs, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const FRIEND: u32 = 7;

    /// What the tests' title keeps: the lives of each vehicle, and what it was asked and has not done yet.
    static KEPT: Mutex<Vec<(u64, [f32; 3])>> = Mutex::new(Vec::new());
    static ASKED: Mutex<Vec<(u64, usize, f32)>> = Mutex::new(Vec::new());
    static TIMES: AtomicU64 = AtomicU64::new(0);
    /// A title that hears and does nothing.
    static DEAF: AtomicBool = AtomicBool::new(false);

    fn of_handle(handle: *const trainer::ScriptHandle) -> u64 {
        // SAFETY: what the engine gives the title.
        unsafe { (*handle).0[0] }
    }

    fn kept(veh: u64) -> [f32; 3] {
        KEPT.lock().unwrap().iter().find(|k| k.0 == veh).map_or([1.0; 3], |k| k.1)
    }

    fn keep(veh: u64, lives: [f32; 3]) {
        let mut all = KEPT.lock().unwrap();
        all.retain(|k| k.0 != veh);
        all.push((veh, lives));
    }

    extern "system" fn life<const I: usize>(of: *const trainer::ScriptHandle) -> f32 {
        kept(of_handle(of))[I]
    }

    /// As the title: refused by one that is kept from harm, and done later.
    extern "system" fn set<const I: usize>(of: *const trainer::ScriptHandle, to: f32) {
        TIMES.fetch_add(1, Ordering::SeqCst);
        if proofs(of_handle(of)) & PROOFS == 0 && !DEAF.load(Ordering::SeqCst) {
            ASKED.lock().unwrap().push((of_handle(of), I, to));
        }
    }

    extern "system" fn handle_of(entity: u64, to: *mut trainer::ScriptHandle, _: u32) {
        // SAFETY: as above.
        unsafe { *to = trainer::ScriptHandle([entity, 1]) };
    }

    struct Scene {
        t: fake_title::Title,
        me: u64,
        car: u64,
        own: u64,
        now_ms: u64,
        tells: bool,
    }

    impl Scene {
        fn new() -> Self {
            let mut t = title();
            let of = |f: *const ()| f as u64 - BASE;
            t.table.fn_get_script_handle_for_entity = of(handle_of as *const ());
            let (lives, sets) = ([life::<0> as *const (), life::<1> as *const (), life::<2> as *const ()], [set::<0> as *const (), set::<1> as *const (), set::<2> as *const ()]);
            for i in 0..3 {
                t.table.leonida_set_rva(LIFE_OF[i], of(lives[i]));
                t.table.leonida_set_rva(SET_LIFE[i], of(sets[i]));
            }
            KEPT.lock().unwrap().clear();
            ASKED.lock().unwrap().clear();
            TIMES.store(0, Ordering::SeqCst);
            DEAF.store(false, Ordering::SeqCst);
            forget_harm(BASE, &t.table);
            let me = t.player(HERE);
            let [car, own] = [5.0, 9.0].map(|x| t.make(Kind::Vehicle, [HERE[0] + x, HERE[1], HERE[2]]));
            note_made(&t.table, car);
            Self { t, me, car, own, now_ms: hook_monotonic_ms(), tells: false }
        }

        /// So long in the game, an update every 16 ms.
        fn plays(&mut self, ms: u64) {
            for _ in 0..ms / 16 {
                self.now_ms += 16;
                let vehicles = [TheirVehicle { peer: FRIEND, veh: self.car, net_id: 9, driven: true, told: true, at: HERE, ..Default::default() }];
                let tells = if self.tells { self.own } else { 0 };
                let now = HarmNow { local_ped: self.me, local_veh: tells, drives: self.tells, vehicles: &vehicles, tells, now_ms: self.now_ms };
                step_harm(BASE, &self.t.table, &now);
                step_lives(BASE, &self.t.table, &now);
                for (veh, i, to) in std::mem::take(&mut *ASKED.lock().unwrap()) {
                    let mut lives = kept(veh);
                    lives[i] = to;
                    keep(veh, lives);
                }
            }
        }
    }

    fn says(engine: u8, tank: u8, body: u8) {
        crate::coop::leonida_heard_lives(FRIEND, Lives { engine, tank, body });
    }

    #[test]
    fn a_friends_engine_is_as_worn_here_as_it_is_there() {
        let mut s = Scene::new();
        s.plays(600);
        assert_eq!((kept(s.car), TIMES.load(Ordering::SeqCst)), ([1.0; 3], 0), "nothing was said of it");
        says(60, 200, 150);
        s.plays(600);
        assert_eq!(kept(s.car), [0.3, 1.0, 0.75]);
        assert_eq!(proofs(s.car) & PROOFS, PROOFS, "and it is kept from harm as before");
        // What this game takes of it is given back; and it is mended when theirs is.
        keep(s.car, [0.1, 0.4, 0.75]);
        s.plays(600);
        assert_eq!(kept(s.car), [0.3, 1.0, 0.75]);
        says(200, 200, 200);
        s.plays(600);
        assert_eq!(kept(s.car), [1.0; 3]);
        // Once it has them, nothing more is asked of the title.
        let times = TIMES.load(Ordering::SeqCst);
        s.plays(5_000);
        assert_eq!(TIMES.load(Ordering::SeqCst), times);
    }

    #[test]
    fn one_that_is_about_to_burn_is_not_set_alight_here_by_that() {
        let mut s = Scene::new();
        says(0, 3, 0);
        s.plays(600);
        let [engine, tank, body] = kept(s.car);
        assert!(engine >= 0.05 && tank >= 0.05 && body == 0.0, "{engine} {tank} {body}");
    }

    #[test]
    fn a_title_that_does_not_take_them_is_not_asked_for_ever() {
        let mut s = Scene::new();
        DEAF.store(true, Ordering::SeqCst);
        says(60, 200, 255);
        s.plays(20_000);
        assert_eq!(TIMES.load(Ordering::SeqCst), u64::from(LIFE_TRIES));
        // Another word is another matter. (What it has not, or its game does not say, is never asked for.)
        says(40, 200, 255);
        s.plays(20_000);
        assert_eq!(TIMES.load(Ordering::SeqCst), 2 * u64::from(LIFE_TRIES));
    }

    #[test]
    fn this_players_own_are_told_and_theirs_are_not_taken_for_them() {
        let mut s = Scene::new();
        s.plays(300);
        assert_eq!(crate::coop::leonida_own_lives(), None, "on foot, and none was left");
        s.tells = true;
        // (2: the title's answer for a part there is none of.)
        keep(s.own, [0.5, 2.0, 0.995]);
        says(20, 20, 20);
        s.plays(600);
        assert_eq!(crate::coop::leonida_own_lives(), Some(Lives { engine: 100, tank: lives::NOT_KNOWN, body: 199 }));
        assert_eq!(kept(s.own), [0.5, 2.0, 0.995], "nobody's word changes this player's own");
        forget_harm(BASE, &s.t.table);
        assert_eq!((crate::coop::leonida_own_lives(), crate::coop::leonida_lives_of(FRIEND)), (None, None));
    }

    /// `LEONIDA_TITLE_EXE`, only read: each of the six is the one of its part.
    #[test]
    #[ignore = "reads the title's executable"]
    fn the_title_has_the_six_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        // The title's keys of the three parts: each function loads its own first of all.
        for (i, part) in [0xC647_B0E0u32, 0x1A5B_72CC, 0x7570_E9F7].into_iter().enumerate() {
            for name in [LIFE_OF[i], SET_LIFE[i]] {
                let code = place_hook_tests::bytes_in_file::<56>(&file, table.leonida_rva(name)).expect(name);
                let loads = [&[0xBA][..], &part.to_le_bytes()].concat();
                assert!(code.windows(5).any(|w| w == loads), "{name}");
            }
        }
    }
}
