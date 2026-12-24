// Who carries whom: included into `hook.rs`. Written for Leonida.
//
// A player who took somebody of the streets over their shoulder walked about with empty arms at the other's, where that one
// stood where they had stood, or was put after them in jerks: nothing said that one had the other.
//
// The title has an order for it ([`HoldCalls::take`]): who is carried is given a task, by whom and at which place on them.
// How they are held is asked of the title first ([`HoldCalls::way`]), and no order is given for whom it has no way. It says
// of anybody who carries them ([`HoldCalls::carrier`]), and lets go of them ([`HoldCalls::let_go`]). So each player's game
// says whom its player has ([`own_hold`]), and in the others' the character that stands for that player takes the one that
// stands for that person, or, at the host's, the true one ([`hold_as_theirs`]). Where the title does not do it, the body is
// let loose and held on their shoulder by hand, an update after the other.
//
// It is told who is held, not that somebody was picked up: whoever comes later sees it, and nobody is left hanging. When a
// player holds nobody, leaves, or says nothing for three seconds, whom they had is put down where their character stands.

use crate::coop::Held;

const WAY_OF: PrologueKey<34> = PrologueKey::new("carry_way_of", 0x69f2_7efe_3e75_4b3e);
/// The title's list of the ways somebody or something is carried.
const WAYS: &str = "carry_ways";
const TAKE: PrologueKey<34> = PrologueKey::new("task_carriable", 0x0026_8b93_5a4b_d598);
const CARRIER_OF: PrologueKey<34> = PrologueKey::new("carrier_of", 0x1468_597a_7050_2cd7);
const LET_GO: PrologueKey<34> = PrologueKey::new("detach_carriable", 0xa3af_6fc6_3e73_bf88);
/// The task of who is carried; and in it the place on who carries them.
const CARRIED_TASK: u32 = 0x15C;
const PLACE_IN_TASK: u64 = 0x1F0;
/// As the title's scripts give it to have somebody in the arms at once.
const AT_ONCE: u32 = 0x200;
/// How the title itself lets go of somebody.
const PUT_DOWN: u32 = 0x30;

/// The order may take this long; after that they are held by hand.
const TAKES_WITHIN_MS: u64 = 1_200;
/// By hand: this high over the middle of who carries them, and so far behind it.
const ON_THE_SHOULDER_M: (f32, f32) = (0.55, 0.12);
/// A body held by hand is let loose anew this often.
const LIMP_EVERY_MS: u64 = 3_500;
/// Who is put down alive lies for so long, and gets up by themselves.
const LAID_DOWN_MS: (i32, i32) = (400, 1_500);
/// Somebody farther than this from who is to carry them is not brought: a word that is old, or wrong.
const HOLD_REACH_M: f32 = 12.0;
/// Two players have the same one: whoever took them as the other had them already lets go once the other has said so again,
/// which is twice a second. Of two who took them at once the one with the larger number does, a while later: that is more
/// than their words take, by which the other of them may be letting go already.
const HAD_THEM_FIRST_MS: u64 = 600;
const BOTH_HAVE_THEM_MS: u64 = 1_800;
/// Whom nobody here can take over is laid down so far in front of this player.
const LAID_AHEAD_M: f32 = 0.7;

/// `(whom, the way, who, where on them or 0, marks)`.
type TakeUp = extern "system" fn(*const trainer::ScriptHandle, u32, *const trainer::ScriptHandle, u32, u32);

#[derive(Clone, Copy)]
struct HoldCalls {
    /// `(the list, the way it found or 0, whom)`.
    way_of: extern "system" fn(u64, *mut u32, u64),
    /// Where the list's address is kept.
    ways: usize,
    take: TakeUp,
    carrier: extern "system" fn(u64) -> u64,
    let_go: extern "system" fn(u64, u32, u32, u64, u64),
}

impl HoldCalls {
    fn find(base: u64, rvas: &RvaTable) -> Option<Self> {
        let at = |key: &PrologueKey<34>| {
            let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            if !known {
                tracing::warn!("online: {}: other code there; who is carried is not shown", key.name);
            }
            known.then_some(at)
        };
        let ways = (base + Some(rvas.leonida_rva(WAYS)).filter(|rva| *rva != 0)?) as usize;
        let (way_of, take, carrier, let_go) = (at(&WAY_OF)?, at(&TAKE)?, at(&CARRIER_OF)?, at(&LET_GO)?);
        // SAFETY: the title's own functions, their first bytes just compared; or functions of the tests.
        Some(unsafe {
            Self {
                way_of: std::mem::transmute::<usize, extern "system" fn(u64, *mut u32, u64)>(way_of),
                ways,
                take: std::mem::transmute::<usize, TakeUp>(take),
                carrier: std::mem::transmute::<usize, extern "system" fn(u64) -> u64>(carrier),
                let_go: std::mem::transmute::<usize, extern "system" fn(u64, u32, u32, u64, u64)>(let_go),
            }
        })
    }

    /// The title's usual way to carry somebody, if it has one.
    fn way(&self, ped: u64) -> Option<u32> {
        let ways = trainer::safe_read::<u64>(self.ways).filter(|at| *at > 0x10000)?;
        let mut way = 0;
        (self.way_of)(ways, &mut way, ped);
        (way != 0).then_some(way)
    }

    #[cfg(not(test))]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        static FOUND: std::sync::OnceLock<Option<HoldCalls>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(|| Self::find(base, rvas))
    }

    #[cfg(test)]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        Self::find(base, rvas)
    }
}

/// Somebody who is held here as at another player's.
#[derive(Clone, Copy, Debug)]
struct HeldHere {
    /// Whose player holds them, that player's character, and whom.
    peer: u32,
    by: u64,
    net_id: u32,
    ped: u64,
    number: u32,
    asked_ms: u64,
    /// Held by hand since, and let loose last.
    by_hand_ms: Option<u64>,
}

static HELD_HERE: Mutex<Vec<HeldHere>> = Mutex::new(Vec::new());
/// Whom this player holds, by address and by number.
static HELD_BY_ME: Mutex<Option<(u64, u32)>> = Mutex::new(None);

/// Since when each player has whom they have, by what is known here: the player's number, whom, and when.
static HAD_SINCE: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());

/// Whether this player, who has `own`, lets go of them, for another player has them too.
fn is_anothers(own: Option<Held>, now_ms: u64) -> bool {
    let me = crate::coop::local_peer_id();
    let mut have: Vec<(u32, u32)> = crate::coop::leonida_who_holds().iter().map(|(peer, held)| (*peer, held.net_id)).collect();
    have.extend(own.map(|held| (me, held.net_id)));
    let mut all = HAD_SINCE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|s| have.contains(&(s.0, s.1)));
    for (who, whom) in have {
        if !all.iter().any(|s| (s.0, s.1) == (who, whom)) {
            all.push((who, whom, now_ms));
        }
    }
    let Some(&(_, whom, mine_ms)) = all.iter().find(|s| s.0 == me) else { return false };
    all.iter().filter(|s| s.0 != me && s.1 == whom).any(|&(other, _, theirs_ms)| {
        let both_for_ms = now_ms.saturating_sub(mine_ms.max(theirs_ms));
        if theirs_ms < mine_ms { both_for_ms >= HAD_THEM_FIRST_MS } else { other < me && both_for_ms >= BOTH_HAVE_THEM_MS }
    })
}

fn held_here() -> std::sync::MutexGuard<'static, Vec<HeldHere>> {
    HELD_HERE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether somebody is in a player's arms here, this one's or another's: they are where that player is, and neither walked
/// nor laid anywhere else, and what jolts them is no harm.
fn is_held(ped: u64) -> bool {
    let mine = HELD_BY_ME.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|m| m.0 == ped);
    mine || held_here().iter().any(|h| h.ped == ped)
}

/// Somebody who was dead already when this player came near: not made here, unless they are in somebody's arms.
fn is_left_out_dead(slot: &CoopWorldSyncSlot) -> bool {
    !slot.is_veh && slot.pending_dead && !slot.is_mission
}

/// Whom this player holds, of the host's people here, and where on them.
fn own_hold(base: u64, rvas: &RvaTable, calls: HoldCalls, here: &Here) -> Option<(OneHere, Held)> {
    let me = here.find(Fighter::Player(0))?;
    let near_me = here.people.iter().filter(|o| near(o.at, me.at, 4.0));
    let whom = near_me.filter(|o| has_a_body(rvas, o.ped)).find(|o| (calls.carrier)(o.ped) == me.ped)?;
    let Fighter::Street(net_id) = whom.is else { return None };
    let place = task_at(base, rvas, whom.ped, CARRIED_TASK)
        .and_then(|task| trainer::safe_read::<u32>((task + PLACE_IN_TASK) as usize))
        .and_then(|place| u8::try_from(place).ok());
    Some((*whom, Held { net_id, place: place.unwrap_or(0) }))
}

/// Has them put down where they are: by the title's own way, or simply let go of. Who is alive lies there for a moment.
fn put_down(base: u64, rvas: &RvaTable, calls: HoldCalls, held: &HeldHere) {
    if !still_stands(base, rvas, held.ped, held.number) || !has_a_body(rvas, held.ped) {
        return;
    }
    if (calls.carrier)(held.ped) > 0x10000 {
        (calls.let_go)(held.ped, PUT_DOWN, 0, 0, 0);
    }
    if !is_ped_dead_safe(base, rvas, held.ped) {
        trigger_ped_nm_ragdoll(base, rvas, held.ped, LAID_DOWN_MS.0, LAID_DOWN_MS.1);
    }
}

/// The others' characters hold whom the others hold. `given`: whom this player has just let another one have.
fn hold_as_theirs(base: u64, rvas: &RvaTable, calls: HoldCalls, here: &Here, given: Option<u64>, now_ms: u64) {
    let told = crate::coop::leonida_who_holds();
    let mine = HELD_BY_ME.lock().unwrap_or_else(|e| e.into_inner()).map(|m| m.0);
    let mut all = held_here();
    // Who is held no more, or by somebody else's character by now (one is made anew now and then).
    all.retain(|h| {
        let by = here.find(Fighter::Player(h.peer)).is_some_and(|by| by.ped == h.by);
        let stays = by
            && still_stands(base, rvas, h.ped, h.number)
            && mine != Some(h.ped)
            && told.iter().any(|(peer, held)| (*peer, held.net_id) == (h.peer, h.net_id));
        if !stays {
            put_down(base, rvas, calls, h);
        }
        stays
    });
    for (peer, held) in told {
        if all.iter().any(|h| h.peer == peer || h.net_id == held.net_id) {
            continue;
        }
        let (Some(by), Some(whom)) = (here.find(Fighter::Player(peer)), here.find(Fighter::Street(held.net_id))) else { continue };
        let within = given == Some(whom.ped) || near(by.at, whom.at, HOLD_REACH_M);
        let taken = mine == Some(whom.ped) || !within || !has_a_body(rvas, whom.ped);
        if taken || is_mission_entity(base, rvas, whom.ped) || read_ped_vehicle_ptr(base, rvas, whom.ped).is_some() {
            continue;
        }
        let handles = get_entity_script_handle(base, rvas, whom.ped).zip(get_entity_script_handle(base, rvas, by.ped));
        let Some((whom_h, by_h)) = handles else { continue };
        let way = calls.way(whom.ped);
        if let Some(way) = way {
            (calls.take)(&whom_h, way, &by_h, u32::from(held.place), AT_ONCE);
        }
        all.push(HeldHere {
            peer,
            by: by.ped,
            net_id: held.net_id,
            ped: whom.ped,
            number: whom.number,
            // (No way: by hand from now on.)
            asked_ms: way.map_or(now_ms.saturating_sub(TAKES_WITHIN_MS), |_| now_ms),
            by_hand_ms: None,
        });
    }
    for h in all.iter_mut() {
        // (The title's call follows the body: one that is being taken away has none.)
        if !has_a_body(rvas, h.ped) {
            continue;
        }
        if (calls.carrier)(h.ped) == h.by {
            h.by_hand_ms = None;
        } else if now_ms.saturating_sub(h.asked_ms) >= TAKES_WITHIN_MS {
            hold_by_hand(base, rvas, h, now_ms);
        }
    }
}

fn hold_by_hand(base: u64, rvas: &RvaTable, h: &mut HeldHere, now_ms: u64) {
    if h.by_hand_ms.is_none_or(|ms| now_ms.saturating_sub(ms) >= LIMP_EVERY_MS) {
        if h.by_hand_ms.is_none() {
            tracing::info!("online: player {:08x}'s character holds somebody by hand: the title does not do it", h.peer);
        }
        h.by_hand_ms = Some(now_ms);
        may_go_loose(base, rvas, h.ped, true);
        trigger_ped_nm_ragdoll(base, rvas, h.ped, 4_000, 6_000);
    }
    let by = trainer::read_entity_basis_and_pos(h.by, rvas);
    if let (Some((_, ahead, up, at)), Some((_, _, _, is))) = (by, trainer::read_entity_basis_and_pos(h.ped, rvas)) {
        let (high, behind) = ON_THE_SHOULDER_M;
        moves_to(base, rvas, h.ped, is, std::array::from_fn(|i| at[i] + up[i] * high - ahead[i] * behind));
    }
}

/// Once an update of a session.
fn step_holds(base: u64, rvas: &RvaTable, here: &Here, now_ms: u64) {
    let Some(calls) = HoldCalls::of(base, rvas) else { return };
    let mut own = own_hold(base, rvas, calls, here);
    // One that two players carry was in the arms of both for as long as they were carried, and in two places.
    let lets_go = is_anothers(own.as_ref().map(|(_, held)| *held), now_ms);
    let given = own.take_if(|_| lets_go).map(|(whom, _)| whom);
    if let Some(whom) = given {
        tracing::info!("online: this player lets go of somebody whom another player carries");
        (calls.let_go)(whom.ped, PUT_DOWN, 0, 0, 0);
    }
    *HELD_BY_ME.lock().unwrap_or_else(|e| e.into_inner()) = own.map(|(whom, _)| (whom.ped, whom.number));
    crate::coop::leonida_say_holds(own.map(|(_, held)| held));
    hold_as_theirs(base, rvas, calls, here, given.map(|whom| whom.ped), now_ms);
    // (From these arms into the other's; where that player's character is not here, down in front of this one.)
    let me = here.find(Fighter::Player(0)).and_then(|me| trainer::read_entity_basis_and_pos(me.ped, rvas));
    if let Some((whom, (_, ahead, _, at))) = given.filter(|whom| !is_held(whom.ped)).zip(me) {
        moves_to(base, rvas, whom.ped, whom.at, std::array::from_fn(|i| at[i] + ahead[i] * LAID_AHEAD_M));
        if !is_ped_dead_safe(base, rvas, whom.ped) {
            trigger_ped_nm_ragdoll(base, rvas, whom.ped, LAID_DOWN_MS.0, LAID_DOWN_MS.1);
        }
    }
}

/// The session is over: whom the others' characters held is let go of, before those go.
fn let_go_of_all(base: u64, rvas: &RvaTable) {
    let all = std::mem::take(&mut *held_here());
    if let Some(calls) = HoldCalls::of(base, rvas).filter(|_| !all.is_empty()) {
        all.iter().for_each(|h| put_down(base, rvas, calls, h));
    }
    *HELD_BY_ME.lock().unwrap_or_else(|e| e.into_inner()) = None;
    HAD_SINCE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod leonida_holds_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const FRIEND: u32 = 7;

    fn at(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    /// In the tests' title: who is carried by whom, and with which numbers it was asked; and whether it does what it is told.
    static CARRIED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
    static ASKED: Mutex<Vec<(u32, u32, u32)>> = Mutex::new(Vec::new());
    static OBEYS: AtomicBool = AtomicBool::new(true);
    /// The way the title has to carry anybody; 0: none.
    static WAY: AtomicU32 = AtomicU32::new(0);
    const USUAL: u32 = 0x5A;

    extern "system" fn way_of(ways: u64, way: *mut u32, _: u64) {
        assert_eq!(ways, 0x1234_5678);
        // SAFETY: the engine's own number, to be written.
        unsafe { *way = WAY.load(Ordering::SeqCst) };
    }

    extern "system" fn take(whom: *const trainer::ScriptHandle, way: u32, by: *const trainer::ScriptHandle, place: u32, marks: u32) {
        // SAFETY: what the engine gives the title: a handle's first word is the entity here.
        let (whom, by) = unsafe { ((*whom).0[0], (*by).0[0]) };
        ASKED.lock().unwrap().push((way, place, marks));
        if OBEYS.load(Ordering::SeqCst) {
            CARRIED.lock().unwrap().push((whom, by));
        }
    }

    /// Of whom it was asked who carries them.
    static LOOKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

    extern "system" fn carrier(whom: u64) -> u64 {
        LOOKED.lock().unwrap().push(whom);
        CARRIED.lock().unwrap().iter().find(|c| c.0 == whom).map_or(0, |c| c.1)
    }

    extern "system" fn let_go(whom: u64, how: u32, _: u32, _: u64, _: u64) {
        assert_eq!(how, PUT_DOWN);
        CARRIED.lock().unwrap().retain(|c| c.0 != whom);
    }

    /// The tests' title, which can have somebody carried; a player, a friend's character, and somebody of the streets.
    fn street() -> (Title, [u64; 3]) {
        let mut t = title();
        for (name, call) in [
            ("carry_way_of", way_of as *const ()),
            ("task_carriable", take as *const ()),
            ("carrier_of", carrier as *const ()),
            ("detach_carriable", let_go as *const ()),
        ] {
            t.table.leonida_set_rva(name, call as u64 - BASE);
        }
        let ways: &'static u64 = Box::leak(Box::new(0x1234_5678));
        t.table.leonida_set_rva(WAYS, std::ptr::from_ref(ways) as u64 - BASE);
        WAY.store(USUAL, Ordering::SeqCst);
        t.has_bodies();
        CARRIED.lock().unwrap().clear();
        ASKED.lock().unwrap().clear();
        OBEYS.store(true, Ordering::SeqCst);
        held_here().clear();
        HAD_SINCE.lock().unwrap().clear();
        crate::coop::leonida_forget_holds_for_tests();
        let all = [t.player(HERE), t.make(Kind::Ped, at(4.0)), t.make(Kind::Ped, at(5.0))];
        all.iter().for_each(|ped| fake_title::set_body(*ped, MOVES));
        (t, all)
    }

    fn here([me, friend, somebody]: [u64; 3], friend_there: bool) -> Here {
        let one = |is, ped| OneHere { is, ped, number: fake_title::number(ped), at: fake_title::place(ped) };
        let mut players = vec![one(Fighter::Player(0), me)];
        if friend_there {
            players.push(one(Fighter::Player(FRIEND), friend));
        }
        Here { players, people: vec![one(Fighter::Street(77), somebody)] }
    }

    #[test]
    fn a_friend_holds_whom_they_hold_and_puts_them_down() {
        let (t, who) = street();
        let [_, friend, somebody] = who;
        let step = |there, ms| step_holds(BASE, &t.table, &here(who, there), ms);
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 3 }));
        step(true, 1_000);
        assert_eq!((carrier(somebody), ASKED.lock().unwrap().clone()), (friend, vec![(USUAL, 3, AT_ONCE)]));
        assert!(is_held(somebody) && !is_held(friend));
        step(true, 5_000);
        assert_eq!(ASKED.lock().unwrap().len(), 1, "once");
        // Put down: they lie there for a moment.
        crate::coop::leonida_heard_holds(FRIEND, None);
        step(true, 6_000);
        assert!(carrier(somebody) == 0 && !is_held(somebody));
        assert!(body_tumbles(BASE, &t.table, fake_title::number(somebody)));
        // Their player leaves with somebody in their arms.
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step(true, 7_000);
        assert!(is_held(somebody));
        step(false, 7_100);
        assert!(carrier(somebody) == 0 && !is_held(somebody));
        // And at the end of a session.
        step(true, 8_000);
        assert!(is_held(somebody));
        let_go_of_all(BASE, &t.table);
        assert!(carrier(somebody) == 0 && !is_held(somebody));
        crate::coop::leonida_forget_holds_for_tests();
    }

    /// The title does not do as it is told: they are on the friend's shoulder all the same, wherever that one goes.
    #[test]
    fn whom_the_title_does_not_take_is_held_by_hand() {
        let (t, who) = street();
        let [_, friend, somebody] = who;
        OBEYS.store(false, Ordering::SeqCst);
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        for i in 0..40u64 {
            fake_title::set_place(friend, at(4.0 + i as f32 * 0.1));
            step_holds(BASE, &t.table, &here(who, true), 1_000 + i * 50);
        }
        assert_eq!(ASKED.lock().unwrap().len(), 1);
        let off = |i: usize| fake_title::place(somebody)[i] - fake_title::place(friend)[i];
        assert!(off(0).hypot(off(1)) < 0.2 && (off(2) - ON_THE_SHOULDER_M.0).abs() < 0.05, "{:?}", fake_title::place(somebody));
        crate::coop::leonida_forget_holds_for_tests();
        held_here().clear();
    }

    /// Whom a friend holds is being taken away by the title: nothing is asked of it about them, nor are they moved.
    #[test]
    fn nothing_is_asked_about_one_who_has_no_body_any_more() {
        let (t, who) = street();
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, true), 5_000);
        let body = (who[2] + t.table.entity_ph_inst) as usize;
        let was = trainer::safe_read::<u64>(body).unwrap();
        let asked = |body_is: u64, ms: u64| {
            assert!(trainer::safe_write::<u64>(body, body_is));
            LOOKED.lock().unwrap().clear();
            let _ = t.did();
            hold_as_theirs(BASE, &t.table, HoldCalls::of(BASE, &t.table).unwrap(), &here(who, true), None, ms);
            (LOOKED.lock().unwrap().len(), t.did().len())
        };
        assert_eq!(asked(was, 5_050), (1, 0));
        assert_eq!(asked(0x7FFF_0000_0000, 9_000), (0, 0));
        assert_eq!(asked(was, 9_050), (1, 0));
        crate::coop::leonida_forget_holds_for_tests();
        held_here().clear();
    }

    /// The title has no way to carry them: it is not told to, and they are held by hand at once.
    #[test]
    fn the_title_is_given_no_order_for_whom_it_has_no_way_to_carry() {
        let (t, who) = street();
        WAY.store(0, Ordering::SeqCst);
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, true), 5_000);
        assert!(ASKED.lock().unwrap().is_empty() && is_held(who[2]));
        assert!(held_here()[0].by_hand_ms.is_some());
        crate::coop::leonida_forget_holds_for_tests();
        held_here().clear();
    }

    #[test]
    fn whom_this_player_holds_is_told_and_nobody_takes_them_away() {
        let (t, who) = street();
        let [me, _, somebody] = who;
        fake_title::set_place(somebody, at(0.5));
        let step = |ms| step_holds(BASE, &t.table, &here(who, true), ms);
        step(1_000);
        assert_eq!(crate::coop::leonida_own_hold(), None);
        CARRIED.lock().unwrap().push((somebody, me));
        // Another says that they have them too.
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step(1_050);
        assert_eq!(crate::coop::leonida_own_hold(), Some(Held { net_id: 77, place: 0 }));
        assert!(carrier(somebody) == me && is_held(somebody) && ASKED.lock().unwrap().is_empty());
        CARRIED.lock().unwrap().clear();
        crate::coop::leonida_forget_holds_for_tests();
        step(1_100);
        assert!(crate::coop::leonida_own_hold().is_none() && !is_held(somebody));
    }

    /// This player and a friend have the same one over their shoulder: whoever had them first keeps them, and of two who took
    /// them at once the smaller number. The other's character has them from the same update on: they fall from nowhere.
    #[test]
    fn one_whom_two_players_took_is_carried_by_one() {
        // Who took them first, by what is heard here; this player's number is the larger one, or not; who has them then.
        for (friend_first, larger, keeps) in [(true, true, false), (true, false, false), (false, true, false), (false, false, true)] {
            let (t, who) = street();
            let [me, friend, somebody] = who;
            fake_title::set_place(somebody, at(0.5));
            // (The friend's character stands farther off than somebody is fetched from.)
            fake_title::set_place(friend, at(30.0));
            crate::coop::leonida_test_number(if larger { FRIEND + 1 } else { FRIEND - 1 });
            let step = |ms| {
                step_holds(BASE, &t.table, &here(who, true), ms);
                carrier(somebody)
            };
            let hears = || crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
            let takes = || CARRIED.lock().unwrap().push((somebody, me));
            if friend_first { hears() } else { takes() }
            step(1_000);
            if friend_first { takes() } else { hears() }
            let most_ms = if friend_first { HAD_THEM_FIRST_MS } else { BOTH_HAVE_THEM_MS };
            assert_eq!([step(1_050), step(1_049 + most_ms)], [me; 2], "the other may be letting go already");
            let _ = t.did();
            assert_eq!(step(1_050 + most_ms), if keeps { me } else { friend }, "{friend_first} {larger}");
            assert!(!t.did().iter().any(|d| matches!(d, fake_title::Did::Loose(..))) && is_held(somebody));
            assert_eq!(crate::coop::leonida_own_hold().is_some(), keeps, "the others are told");
            assert_eq!(step(9_000), if keeps { me } else { friend });
            crate::coop::leonida_test_number(0);
        }
    }

    /// The friend's character is not here: they lie in front of this player.
    #[test]
    fn one_let_go_of_falls_from_no_height() {
        let (t, who) = street();
        fake_title::set_place(who[2], [HERE[0], HERE[1], HERE[2] + 0.6]);
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, false), 1_000);
        CARRIED.lock().unwrap().push((who[2], who[0]));
        for ms in [1_050, 1_050 + HAD_THEM_FIRST_MS] {
            step_holds(BASE, &t.table, &here(who, false), ms);
        }
        assert_eq!((carrier(who[2]), fake_title::place(who[2])[2]), (0, HERE[2]));
        assert!(body_tumbles(BASE, &t.table, fake_title::number(who[2])));
        crate::coop::leonida_forget_holds_for_tests();
    }

    /// Whom a friend has just put down is this player's to take: the friend's word of it is on its way.
    #[test]
    fn one_just_put_down_can_be_taken_by_another() {
        let (t, who) = street();
        fake_title::set_place(who[2], at(0.5));
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, false), 1_000);
        CARRIED.lock().unwrap().push((who[2], who[0]));
        step_holds(BASE, &t.table, &here(who, false), 1_050);
        crate::coop::leonida_heard_holds(FRIEND, None);
        (0..60).for_each(|i| step_holds(BASE, &t.table, &here(who, false), 1_100 + i * 100));
        assert_eq!(carrier(who[2]), who[0]);
        CARRIED.lock().unwrap().clear();
        crate::coop::leonida_forget_holds_for_tests();
    }

    /// A guest's copy goes loose in their arms: the true one is not thrown out of their character's.
    #[test]
    fn who_is_carried_is_not_knocked_down_out_of_the_arms() {
        let (t, who) = street();
        let down = crate::coop::Down { net_id: 77, loose: true, dead: false, vel: [0.0; 3] };
        let tumbles = || body_tumbles(BASE, &t.table, fake_title::number(who[2]));
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, true), 5_000);
        leonida_forget_fights();
        go_down_by_a_guest(BASE, &t.table, &here(who, true), vec![(FRIEND, down)], 5_100);
        assert!(is_held(who[2]) && !tumbles());
        // In nobody's arms they are.
        held_here().clear();
        leonida_forget_fights();
        go_down_by_a_guest(BASE, &t.table, &here(who, true), vec![(FRIEND, down)], 5_200);
        assert!(tumbles());
        crate::coop::leonida_forget_holds_for_tests();
        leonida_forget_fights();
    }

    /// The list of who stands for the host's streets is in use for a moment: nobody was put down by that.
    #[test]
    fn a_list_in_use_puts_nobody_down() {
        let (t, who) = street();
        let [me, friend, somebody] = who;
        fake_title::set_place(somebody, at(0.5));
        CARRIED.lock().unwrap().push((somebody, me));
        step_holds(BASE, &t.table, &here(who, true), 1_000);
        let held = crate::coop::leonida_own_hold();
        assert!(held.is_some());
        step_people(BASE, &t.table, me, &[(FRIEND, friend, false)], None, None, 0.05, 1_050);
        assert_eq!(crate::coop::leonida_own_hold(), held);
        // Read again, with nobody in it: they are not here any more.
        step_people(BASE, &t.table, me, &[(FRIEND, friend, false)], None, Some(&mut []), 0.05, 1_100);
        assert_eq!(crate::coop::leonida_own_hold(), None);
        CARRIED.lock().unwrap().clear();
        crate::coop::leonida_forget_holds_for_tests();
    }

    #[test]
    fn the_dead_of_before_are_left_out_and_nobody_else() {
        let one = |is_veh, pending_dead, is_mission| CoopWorldSyncSlot { is_veh, pending_dead, is_mission, ..leonida_streets_tests::slot(77, HERE) };
        assert!(is_left_out_dead(&one(false, true, false)));
        for other in [one(true, true, false), one(false, false, false), one(false, true, true)] {
            assert!(!is_left_out_dead(&other));
        }
    }

    /// Somebody at the other end of the street is not brought to them.
    #[test]
    fn a_word_that_cannot_be_is_not_followed() {
        let (t, who) = street();
        fake_title::set_place(who[2], at(60.0));
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, true), 1_000);
        assert!(!is_held(who[2]) && ASKED.lock().unwrap().is_empty());
        crate::coop::leonida_forget_holds_for_tests();
    }

    /// In a process of its own ([`an_update_without_the_session_puts_nobody_down`]): the engine has the tests' title there.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_an_update_without_the_session_puts_nobody_down() {
        let (t, who) = street();
        let [_, friend, somebody] = who;
        let host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        leonida_attach(BASE, t.table.clone());
        crate::coop::leonida_begin(None, false);
        crate::coop::join_lobby(&host.local_addr().unwrap().to_string(), "Me").expect("join");
        leonida_tick();
        crate::coop::leonida_heard_holds(FRIEND, Some(Held { net_id: 77, place: 0 }));
        step_holds(BASE, &t.table, &here(who, true), hook_monotonic_ms());
        assert_eq!(carrier(somebody), friend);
        // Another thread has the session.
        crate::coop::leonida_test_gives(None);
        leonida_tick();
        assert_eq!((carrier(somebody), is_held(somebody)), (friend, true));
        // Read, with nobody in it, they are put down.
        leonida_tick();
        assert_eq!((carrier(somebody), is_held(somebody)), (0, false));
        crate::coop::leave_lobby_and_queue_despawns();
    }

    #[test]
    fn an_update_without_the_session_puts_nobody_down() {
        let test = "hook::leonida_holds_tests::alone_an_update_without_the_session_puts_nobody_down";
        super::leonida_give_back_tests::alone_in_a_process(test);
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_the_calls_to_carry_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        for key in [&WAY_OF, &TAKE, &CARRIER_OF, &LET_GO] {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
        // The order asks for a way itself when it is given none: of this list, by this call.
        let ask = table.leonida_rva(TAKE.name) + 0xC4;
        let code = place_hook_tests::bytes_in_file::<23>(&file, ask).unwrap();
        let there = |at: usize| (ask + at as u64 + 4).wrapping_add_signed(i64::from(i32::from_le_bytes(code[at..at + 4].try_into().unwrap())));
        assert_eq!((&code[..3], code[18]), (&[0x48, 0x8B, 0x0D][..], 0xE8));
        assert_eq!((there(3), there(19)), (table.leonida_rva(WAYS), table.leonida_rva(WAY_OF.name)));
    }
}
