// The host's people stay on their feet at a guest's as long as they do at the host's: included into `hook.rs`. Written for
// Leonida.
//
// Whose body goes loose at the host's goes loose at the guests' (`leonida_blows.rs`). The other way round nothing was done:
// what stands for them was thrown down by whatever this game had touch it - a car of the street that is shown a tenth of a
// second off from who crosses before it, somebody put half a step on, a door - and lay there for seconds, while the true one
// walked on; it was then put seven metres on at once, and one that lost its life that way went and was made anew. The same
// was so for the players' characters until they were kept on their feet (`leonida_fall.rs`), by the title's own means, which
// are used here.
//
// Not where this player can have a hand in it: with a weapon out, a moment after a round or a blow, before the wheels of what
// they drive, and within reach of their arms anybody may go down as ever, for that is found here and told to the host
// ([`tell_deeds`]). `LEONIDA_ONLINE_STREET_FEET=0`: whenever this game has it so, as before.

/// Within reach of this player, who is on foot.
const ARMS_REACH_M: f32 = 3.0;
/// To each side of the way their vehicle goes for so long, and around it.
const BEFORE_THE_WHEELS_M: f32 = 4.5;
const BEFORE_THE_WHEELS_S: f32 = 0.8;
/// The title, or another part of the session, may have them go loose again: looked at this often.
const FEET_LOOKED_AT_MS: u64 = 250;

/// This player has a weapon in their hand, or draws back their arm.
static WEAPON_OUT: AtomicBool = AtomicBool::new(false);

/// Who is looked after: the number, whether they may go loose, and when that was seen to last.
static FEET: Mutex<std::collections::BTreeMap<u64, (u32, bool, u64)>> = Mutex::new(std::collections::BTreeMap::new());

fn street_feet_are_kept() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_STREET_FEET")
}

fn note_weapon_out(rvas: &RvaTable, weapon: u32, in_hand: bool) {
    let out = in_hand && weapon != 0 && weapon != rvas.weapon_unarmed_human;
    WEAPON_OUT.store(out, Ordering::Relaxed);
}

/// Whether this player, who is at `me` and whose vehicle goes at `drives`, may be what throws down who is at `at`.
fn may_be_their_doing(at: [f32; 3], me: [f32; 3], drives: Option<[f32; 3]>) -> bool {
    let Some(goes) = drives else { return near(at, me, ARMS_REACH_M) };
    let (way, by) = (goes.map(|v| v * BEFORE_THE_WHEELS_S), std::array::from_fn::<f32, 3, _>(|i| at[i] - me[i]));
    let long = (0..3).map(|i| way[i] * way[i]).sum::<f32>();
    let part = ((0..3).map(|i| by[i] * way[i]).sum::<f32>() / long.max(0.01)).clamp(0.0, 1.0);
    near(by, way.map(|v| v * part), BEFORE_THE_WHEELS_M)
}

/// Once an update at a guest's, after the host's word on who went down was heard.
fn keep_the_street_on_its_feet(
    base: u64,
    rvas: &RvaTable,
    here: &Here,
    slots: &[CoopWorldSyncSlot],
    drives: Option<[f32; 3]>,
    now_ms: u64,
) {
    if !street_feet_are_kept() || !feet_are_kept() {
        return;
    }
    let Some(me) = here.find(Fighter::Player(0)).map(|me| me.at) else { return };
    let anybody = WEAPON_OUT.load(Ordering::Relaxed) || deeds().did_lately(now_ms);
    let dead: std::collections::BTreeSet<u64> = slots.iter().filter(|s| !s.is_veh && (s.last_dead || s.pending_dead)).map(|s| s.ent_ptr).collect();
    let lie: Vec<u64> = who_lies().iter().map(|f| f.ped).collect();
    let mut feet = FEET.lock().unwrap_or_else(|e| e.into_inner());
    // Who is no longer looked after may go loose again, before they are forgotten: a shot from here reaches farther than that,
    // and nobody would let go of them when they come back.
    feet.retain(|ped, (number, may, _)| {
        let stays = here.people.iter().any(|o| (o.ped, o.number) == (*ped, *number));
        if !stays && !*may && person_is_all_there(base, rvas, *ped, *number) {
            may_go_loose(base, rvas, *ped, true);
        }
        stays
    });
    for one in &here.people {
        let may = anybody
            || dead.contains(&one.ped)
            || lie.contains(&one.ped)
            || was_struck(one.ped, now_ms)
            || is_held(one.ped)
            || may_be_their_doing(one.at, me, drives);
        let known = feet.get(&one.ped).copied();
        // (Who may, may already, until it was taken from them here.)
        let due = known.map_or(!may, |(_, was, ms)| was != may || !may && now_ms.saturating_sub(ms) >= FEET_LOOKED_AT_MS);
        if !due || !person_is_all_there(base, rvas, one.ped, one.number) {
            continue;
        }
        may_go_loose(base, rvas, one.ped, may);
        feet.insert(one.ped, (one.number, may, now_ms));
    }
}

/// The session is over.
pub(crate) fn leonida_forget_feet() {
    FEET.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WEAPON_OUT.store(false, Ordering::Relaxed);
}

#[cfg(test)]
mod leonida_feet_tests {
    use super::fake_title::{self, BASE};
    use super::leonida_blows_tests::{FRIEND, slot, street};
    use super::*;

    const ME: [f32; 3] = [100.0, 100.0, 20.0];

    /// Whether the title may have the one five metres from this player go loose by itself, half a second on.
    #[test]
    fn who_stands_at_the_hosts_is_not_thrown_down_here_alone() {
        let (t, [me, friend, somebody]) = street();
        leonida_forget_feet();
        *deeds() = Deeds::NONE;
        fake_title::set_model(somebody, 7);
        let mut slots = [slot(somebody)];
        let state = |ped: u64| body_state(BASE, &t.table, fake_title::number(ped)).unwrap();
        let mut now_ms = 50_000;
        let mut step = |slots: &[CoopWorldSyncSlot], drives| {
            now_ms += 500;
            let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(slots));
            keep_the_street_on_its_feet(BASE, &t.table, &here, slots, drives, now_ms);
            state(somebody)
        };
        assert_eq!(step(&slots, None), HELD);
        // The title, or whoever lets them go, has it otherwise for a moment.
        fake_title::set_body(somebody, MOVES);
        assert_eq!(step(&slots, None), HELD);
        // This player drives at them, and by; has a weapon out; and puts it away.
        assert_eq!([step(&slots, Some([10.0, 0.0, 0.0])), step(&slots, Some([-10.0, 0.0, 0.0]))], [MOVES, HELD]);
        note_weapon_out(&t.table, 5, true);
        assert_eq!(step(&slots, None), MOVES);
        note_weapon_out(&t.table, 5, false);
        assert_eq!(step(&slots, None), HELD);
        // The host says that they went down: they may, and are not kept on their feet while they lie.
        let fallen = Fallen { net_id: 77, ped: somebody, number: fake_title::number(somebody), word_ms: now_ms, loose_ms: None, up_ms: None, dead: false };
        who_lies().push(fallen);
        let mut step = |slots: &[CoopWorldSyncSlot]| {
            now_ms += 500;
            let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(slots));
            keep_the_street_on_its_feet(BASE, &t.table, &here, slots, None, now_ms);
            state(somebody)
        };
        assert_eq!(step(&slots), MOVES);
        who_lies().clear();
        assert_eq!(step(&slots), HELD);
        // Who dies there falls here.
        slots[0].last_dead = true;
        assert_eq!(step(&slots), MOVES);
        slots[0].last_dead = false;
        // Held, they go out of sight, a rifle comes out, and they come back.
        assert_eq!(step(&slots), HELD);
        let stood = fake_title::place(somebody);
        fake_title::set_place(somebody, [stood[0] + 200.0, stood[1], stood[2]]);
        assert_eq!(step(&slots), MOVES);
        note_weapon_out(&t.table, 5, true);
        fake_title::set_place(somebody, stood);
        assert_eq!(step(&slots), MOVES);
        note_weapon_out(&t.table, 5, false);
        // As it was.
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_STREET_FEET"));
        assert_eq!(step(&slots), MOVES);
        SAY_NO.with_borrow_mut(Vec::clear);
        leonida_forget_feet();
        leonida_forget_fights();
    }

    #[test]
    fn what_this_player_can_do_is_theirs() {
        let is = |x: f32, y: f32, drives| may_be_their_doing([ME[0] + x, ME[1] + y, ME[2]], ME, drives);
        assert!(is(2.0, 0.0, None) && !is(4.0, 0.0, None));
        let north = Some([0.0, 20.0, 0.0]);
        assert!(is(0.0, 18.0, north) && is(4.0, 10.0, north) && !is(8.0, 10.0, north) && !is(0.0, -8.0, north) && !is(0.0, 30.0, north));
        assert!(is(3.0, 0.0, Some([0.0; 3])));
    }
}
