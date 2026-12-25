// How the host's cars are harmed, as a guest has them. Included into `hook.rs`. Written for Leonida.
//
// A host says once how one of its cars is harmed, mostly with the first word on it ([`View::news`]): before this guest's
// game has made it. What was said of a car that was not there was thrown away, and so was what came during a scene: a car
// without its door was whole here for good. And one that had to be made again was whole again.
//
// So the last word on each is kept, by the host's number, for as long as the car is on the host's list, and a car that is
// there and is not as it says is made so.

/// More vehicles than any host has: nothing more is kept.
const HARM_WORDS_KEPT: usize = 1_000;
/// A word may come before the list its car is on.
const HARM_BEFORE_ITS_LIST_MS: u64 = 5_000;
/// A car's parts are not all there as soon as it is.
const HARM_AFTER_TICKS: u64 = 10;
/// Of a host that sends no lists, in a mission: a number may be another car's later.
const HARM_WITHOUT_LISTS_MS: u64 = 30_000;

struct HarmWord {
    is: crate::coop::VehDamageSnapshot,
    ms: u64,
    shown: bool,
}

static HARM_WORDS: Mutex<std::collections::BTreeMap<u32, HarmWord>> = Mutex::new(std::collections::BTreeMap::new());

fn harm_words() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u32, HarmWord>> {
    HARM_WORDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host's word on its car `number`.
fn hear_a_cars_harm(number: u32, mut is: crate::coop::VehDamageSnapshot, now_ms: u64) {
    const MENDED: u8 = crate::coop::VEH_DMG_FLAG_REPAIRED;
    let mut words = harm_words();
    if !crate::coop::leonida_named_by_the_host() {
        words.retain(|_, word| now_ms.saturating_sub(word.ms) < HARM_WITHOUT_LISTS_MS);
    }
    let was = words.get(&number);
    if was.is_none() && words.len() >= HARM_WORDS_KEPT {
        return;
    }
    // (It was mended and harmed again before this game looked: both.)
    if was.is_some_and(|word| !word.shown && word.is.damage_flags & MENDED != 0) {
        is.damage_flags |= MENDED;
    }
    words.insert(number, HarmWord { is, ms: now_ms, shown: false });
}

/// With each list of the host's: of cars that are on it no more nothing is kept.
fn keep_harm_of(cars: &std::collections::HashSet<u32>, now_ms: u64) {
    harm_words().retain(|number, word| cars.contains(number) || now_ms.saturating_sub(word.ms) < HARM_BEFORE_ITS_LIST_MS);
}

/// The session is over.
pub(crate) fn leonida_forget_harm() {
    harm_words().clear();
}

/// The host's cars that are there are as it said last. (What it says to be there of doors, tyres and lamps, each by itself:
/// `apply_remote_veh_damage_snapshot`.)
fn show_the_cars_harm(base: u64, rvas: &RvaTable, slots: &mut [CoopWorldSyncSlot], tick: u64) {
    let mut due = Vec::new();
    let is_there = |slot: &CoopWorldSyncSlot| {
        slot.is_veh && slot.ent_ptr > 0x10000 && tick.saturating_sub(slot.spawned_at_tick) >= HARM_AFTER_TICKS
    };
    {
        let mut words = harm_words();
        if words.is_empty() {
            return;
        }
        for (i, slot) in slots.iter().enumerate().filter(|(_, slot)| is_there(slot)) {
            let Some(word) = words.get_mut(&slot.net_id) else { continue };
            if !std::mem::replace(&mut word.shown, true) || word.is.steady_state() != slot.applied_dmg {
                due.push((i, word.is));
            }
        }
    }
    for (i, is) in due {
        let CoopWorldSyncSlot { ent_ptr, applied_dmg, repair_latched, .. } = &mut slots[i];
        apply_remote_veh_damage_snapshot(base, rvas, *ent_ptr, applied_dmg, repair_latched, is);
    }
}

#[cfg(test)]
mod leonida_harm_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;
    use crate::coop::{VEH_DMG_FLAG_REPAIRED, VehDamageSnapshot};

    /// The tyres that burst, each with whose it is.
    static BURST: Mutex<Vec<(u64, i32)>> = Mutex::new(Vec::new());

    extern "system" fn bursts(handle: *const trainer::ScriptHandle, tyre: i32, _: u8, _: f32) {
        // SAFETY: what the engine gives the title.
        BURST.lock().unwrap().push((unsafe { (*handle).0[0] }, tyre));
    }

    fn burst() -> Vec<(u64, i32)> {
        std::mem::take(&mut BURST.lock().unwrap())
    }

    const NUMBER: u32 = 7;
    const ONE_TYRE: VehDamageSnapshot = VehDamageSnapshot {
        doors_broken_mask: 0,
        doors_open_mask: 0,
        windows_broken_mask: 0,
        lights_state_mask: 0,
        tire_burst_mask: 0b0001,
        damage_flags: 0,
    };

    /// The title, and one of the host's cars that is not made yet.
    fn street() -> (super::fake_title::Title, Vec<CoopWorldSyncSlot>) {
        let mut t = title();
        t.table.fn_veh_set_tyre_burst = bursts as *const () as u64 - BASE;
        leonida_forget_harm();
        burst();
        (t, vec![leonida_streets_tests::slot(NUMBER, [0.0; 3])])
    }

    #[test]
    fn a_car_told_harmed_before_it_was_there_is_harmed_when_it_is_and_when_it_is_made_again() {
        let (t, mut slots) = street();
        let mut tick = 100;
        let mut later = |slots: &mut Vec<CoopWorldSyncSlot>, by: u64| {
            tick += by;
            show_the_cars_harm(BASE, &t.table, slots, tick);
            tick
        };
        hear_a_cars_harm(NUMBER, ONE_TYRE, 1_000);
        later(&mut slots, 60);
        assert!(burst().is_empty());
        for _ in 0..2 {
            let car = t.make(Kind::Vehicle, [0.0; 3]);
            (slots[0].ent_ptr, slots[0].spawned_at_tick) = (car, later(&mut Vec::new(), 1));
            slots[0].applied_dmg = VehDamageSnapshot::default();
            later(&mut slots, HARM_AFTER_TICKS - 1);
            assert!(burst().is_empty(), "its parts are not there yet");
            later(&mut slots, 1);
            // (And of its tyres that one: the mark that some burst had all four go.)
            assert_eq!(burst(), [(car, 0)]);
            later(&mut slots, 1);
            assert!(burst().is_empty(), "once");
        }
    }

    #[test]
    fn what_was_mended_and_harmed_again_between_two_updates_is_both() {
        let (_t, _) = street();
        let mended = VehDamageSnapshot { damage_flags: VEH_DMG_FLAG_REPAIRED, ..VehDamageSnapshot::default() };
        let marked = || harm_words()[&NUMBER].is.damage_flags & VEH_DMG_FLAG_REPAIRED != 0;
        hear_a_cars_harm(NUMBER, mended, 1_000);
        hear_a_cars_harm(NUMBER, ONE_TYRE, 1_001);
        assert!(marked());
        harm_words().get_mut(&NUMBER).unwrap().shown = true;
        hear_a_cars_harm(NUMBER, ONE_TYRE, 1_002);
        assert!(!marked());
    }

    #[test]
    fn nothing_is_kept_of_a_car_the_host_has_no_more() {
        let (_t, _) = street();
        let listed = std::collections::HashSet::from([NUMBER]);
        crate::coop::leonida_forget_named_for_tests();
        hear_a_cars_harm(NUMBER, ONE_TYRE, 1_000);
        hear_a_cars_harm(8, ONE_TYRE, 1_000);
        keep_harm_of(&listed, 1_000 + HARM_BEFORE_ITS_LIST_MS - 1);
        assert_eq!(harm_words().len(), 2, "its list may be on the way");
        keep_harm_of(&listed, 1_000 + HARM_BEFORE_ITS_LIST_MS);
        assert_eq!(harm_words().keys().copied().collect::<Vec<_>>(), [NUMBER]);
        // Without lists: by time.
        hear_a_cars_harm(9, ONE_TYRE, 1_000 + HARM_WITHOUT_LISTS_MS);
        assert_eq!(harm_words().keys().copied().collect::<Vec<_>>(), [9]);
        // And no more than there are.
        (0..2_000).for_each(|n| hear_a_cars_harm(n, ONE_TYRE, 40_000));
        assert_eq!(harm_words().len(), HARM_WORDS_KEPT);
        leonida_forget_harm();
    }
}
