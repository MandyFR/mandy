// The weapon a character was given, in its hand: included into `hook.rs`. Written for Leonida.
//
// The title takes some updates to give a character a weapon, and has it in their hand only when it is asked to once they
// have it. The engine writes down who waits for theirs ([`queue_pending_npc_equip`]), and nobody looked at that list: an
// armed passer-by of the host's stood at a guest's with empty hands, for what the host had said of them counted as done;
// and each of a friend's rounds waited four updates more for a weapon their character had had in its hand for long.

/// Once an update of a session: who has theirs by now has it in the hand, and waits no more. One who does not get it is
/// given up after as many looks as the engine wrote down.
fn step_in_hand(base: u64, rvas: &RvaTable) {
    if !HAS_PENDING_NPC_EQUIP.load(Ordering::Acquire) {
        return;
    }
    let mut waiting = std::mem::take(&mut *PENDING_NPC_EQUIPS.lock().unwrap_or_else(|e| e.into_inner()));
    // (What a friend's character holds is looked after for as long as it is not what its player holds: `sync_coop_peer_weapon`.
    // They may hold another one of theirs by now.)
    let friends = COOP_ACTIVE_PEER_PROXIES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let last_word = |ped: u64| {
        let slots = COOP_WORLD_SYNC_ENTS.try_lock().ok()?;
        slots.iter().find(|s| !s.is_veh && s.ent_ptr == ped).map(|s| s.last_weapon_hash)
    };
    waiting.retain_mut(|(ped, weapon, looks)| {
        *looks = looks.saturating_sub(1);
        let whole = match when(base, rvas, *ped) {
            When::Now(whole) => whole,
            When::Later => return *looks != 0,
            When::Never => return false,
        };
        if is_ped_dead_safe(base, rvas, *ped) || last_word(*ped).is_some_and(|holds| holds != *weapon) {
            return false;
        }
        if !has_ped_got_weapon_native(base, rvas, *ped, *weapon) {
            return *looks != 0;
        }
        if !friends.contains(ped) && rvas.fn_equip_ped_weapon != 0 {
            // SAFETY: the title's own call, as `arm_ped_with_weapon` makes it, for a character it is done making.
            let equip: extern "system" fn(u64, u32, u8, i32, u8, u8, u32) =
                unsafe { std::mem::transmute((base + rvas.fn_equip_ped_weapon) as usize) };
            equip(whole.entity(), *weapon, 1, 0, 0, 1, 0);
        }
        false
    });
    let mut all = PENDING_NPC_EQUIPS.lock().unwrap_or_else(|e| e.into_inner());
    all.append(&mut waiting);
    HAS_PENDING_NPC_EQUIP.store(!all.is_empty(), Ordering::Release);
}

/// The session is over.
fn nobody_waits_for_a_weapon() {
    PENDING_NPC_EQUIPS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    HAS_PENDING_NPC_EQUIP.store(false, Ordering::Release);
}

#[cfg(test)]
mod leonida_in_hand_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;

    const PISTOL: u32 = 0x1111;
    const RIFLE: u32 = 0x2222;
    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    /// Whom the tests' title has given a weapon, and what was put in whose hand.
    static HAS: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());
    static IN_HAND: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

    extern "system" fn has(ped: u64, weapon: u32) -> u64 {
        if HAS.lock().unwrap().contains(&(ped, weapon)) { 0x5_0000 } else { 0 }
    }

    extern "system" fn puts_in_hand(ped: u64, weapon: u32, _: u8, _: i32, _: u8, _: u8, _: u32) {
        IN_HAND.lock().unwrap().push((ped, weapon));
    }

    fn armed_street() -> Title {
        let mut t = title();
        t.table.fn_has_ped_got_weapon = has as *const () as u64 - BASE;
        t.table.fn_equip_ped_weapon = puts_in_hand as *const () as u64 - BASE;
        for list in [&HAS, &IN_HAND] {
            list.lock().unwrap().clear();
        }
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        PENDING_NPC_EQUIPS.lock().unwrap().clear();
        HAS_PENDING_NPC_EQUIP.store(false, Ordering::SeqCst);
        t
    }

    fn in_hand() -> Vec<(u64, u32)> {
        std::mem::take(&mut *IN_HAND.lock().unwrap())
    }

    #[test]
    fn who_was_given_a_weapon_has_it_in_hand_once_it_is_theirs() {
        let t = armed_street();
        let [cop, being_made, friend, changed] = [1.0, 2.0, 3.0, 4.0].map(|m| t.make(Kind::Ped, [HERE[0] + m, HERE[1], HERE[2]]));
        let look = || {
            step_in_hand(BASE, &t.table);
            in_hand()
        };
        [cop, being_made, friend, changed].iter().for_each(|ped| queue_pending_npc_equip(*ped, PISTOL));
        fake_title::has_state(being_made, 0, 12);
        COOP_ACTIVE_PEER_PROXIES.lock().unwrap().push(friend);
        let slot = CoopWorldSyncSlot { is_veh: false, ent_ptr: changed, last_weapon_hash: RIFLE, ..leonida_streets_tests::slot(7, HERE) };
        COOP_WORLD_SYNC_ENTS.lock().unwrap().push(slot);
        assert!(look().is_empty() && is_ped_pending_weapon_equip(cop), "the title is not done giving it");
        assert!(!is_ped_pending_weapon_equip(changed), "the host says since that they hold another");
        HAS.lock().unwrap().extend([cop, being_made, friend, changed].map(|ped| (ped, PISTOL)));
        assert_eq!(look(), [(cop, PISTOL)]);
        assert!(!is_ped_pending_weapon_equip(cop) && !is_ped_pending_weapon_equip(friend), "their rounds wait no more");
        assert!(look().is_empty(), "once");
        fake_title::has_state(being_made, 12, 12);
        assert_eq!(look(), [(being_made, PISTOL)]);
        // One who never gets it is given up, and nothing is left to do.
        queue_pending_npc_equip(cop, RIFLE);
        assert!((0..29).all(|_| look().is_empty() && is_ped_pending_weapon_equip(cop)));
        look();
        assert!(!is_ped_pending_weapon_equip(cop) && !HAS_PENDING_NPC_EQUIP.load(Ordering::SeqCst));
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        COOP_ACTIVE_PEER_PROXIES.lock().unwrap().clear();
    }

    /// In a process of its own ([`the_sessions_update_looks_at_who_waits`]): the engine has the tests' title there.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_the_sessions_update_looks_at_who_waits() {
        let t = armed_street();
        t.player(HERE);
        let cop = t.make(Kind::Ped, [HERE[0] + 9.0, HERE[1], HERE[2]]);
        leonida_attach(BASE, t.table.clone());
        crate::coop::leonida_begin(None, false);
        let host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        crate::coop::join_lobby(&host.local_addr().unwrap().to_string(), "Me").expect("join");
        queue_pending_npc_equip(cop, PISTOL);
        leonida_tick();
        assert!(in_hand().is_empty());
        HAS.lock().unwrap().push((cop, PISTOL));
        leonida_tick();
        assert_eq!(in_hand(), [(cop, PISTOL)]);
        crate::coop::leave_lobby_and_queue_despawns();
    }

    #[test]
    fn the_sessions_update_looks_at_who_waits() {
        super::leonida_give_back_tests::alone_in_a_process("hook::leonida_in_hand_tests::alone_the_sessions_update_looks_at_who_waits");
    }
}
