// What the title keeps off a vehicle stays off it: included into `hook.rs`. Written for Leonida.
//
// The part with a vehicle's items has a list of those that do not go on it, a bit for each, which it takes from its kit
// (`0x3d452c0`); an item on that list may be asked for, and is never put on (`0x31a5d0`). The engine took each item off the
// list before it asked for it: a friend's, and the paints it chose itself. Nothing does that any more. The list is read,
// what is on it is not asked for, and of the paints the next best one is taken.
//
// The same goes for the title's own list of what the player has unlocked (`0xa922f90`), which the engine wrote to for its
// bank: neither its calls nor its place are among the addresses any more.

/// Whether the title keeps this item off the vehicle whose part with its items `mc` is (`[mc + 0x3d0..0x454]`). Not known:
/// no, and the title looks at it itself.
fn the_title_keeps_off(base: u64, rvas: &RvaTable, mc: u64, item_hash: u32) -> bool {
    if mc <= 0x10000 || item_hash == 0 || rvas.g_veh_shop_item_store == 0 || rvas.item_info_base == 0 {
        return false;
    }
    let mut reader = trainer::FastSafeReader::new();
    let mut at = |of: u64| reader.read::<u64>((base + of) as usize).filter(|p| *p > 0x10000);
    let (Some(store), Some(items)) = (at(rvas.g_veh_shop_item_store), at(rvas.item_info_base)) else {
        return false;
    };
    let Some(item) = lookup_veh_store_entry_by_hash(&mut reader, store, items, item_hash) else {
        return false;
    };
    let bit = reader.read::<u16>((item + 0x6c) as usize).and_then(veh_mod_comp_blocked_bit_slot);
    bit.is_some_and(|(word, mask)| trainer::safe_read::<u32>((mc + word) as usize).is_some_and(|bits| bits & mask != 0))
}

/// [`pick_nearest_paint_swatch`], among those the title lets on the vehicle with this number.
fn pick_paint_that_goes_on(
    base: u64,
    rvas: &RvaTable,
    ent_id: u32,
    swatches: &[(u32, u8, u8, u8)],
    target: [u8; 3],
) -> Option<(u32, [u8; 3], u32)> {
    let mc = if rvas.fn_get_veh_mod_comp != 0 {
        // SAFETY: the title's own look-up by an entity's number, which answers 0 for none.
        let part_of: extern "system" fn(u32) -> u64 =
            unsafe { std::mem::transmute((base + rvas.fn_get_veh_mod_comp) as usize) };
        part_of(ent_id)
    } else {
        0
    };
    let mut left = std::borrow::Cow::Borrowed(swatches);
    loop {
        let pick = pick_nearest_paint_swatch(&left, target)?;
        if !the_title_keeps_off(base, rvas, mc, pick.0) {
            return Some(pick);
        }
        left.to_mut().retain(|swatch| swatch.0 != pick.0);
    }
}

#[cfg(test)]
mod leonida_kept_off_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;

    /// Two reds and a part the title keeps off, and one of each that it lets on.
    const RED: u32 = 0x4ED;
    const DARK_RED: u32 = 0x4EE;
    const BUMPER: u32 = 0x5B0;
    const RACK: u32 = 0x5B1;
    /// The items of the tests, each with its bit.
    const ITEMS: [(u32, u16); 4] = [(RED, 37), (DARK_RED, 38), (BUMPER, 1055), (RACK, 3)];

    static STORE: AtomicU64 = AtomicU64::new(0);
    static ALL_ITEMS: AtomicU64 = AtomicU64::new(0);
    static PART: AtomicU64 = AtomicU64::new(0);
    static PUT_ON: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    extern "system" fn part_of(_number: u32) -> u64 {
        PART.load(Ordering::SeqCst)
    }

    extern "system" fn put_on(_: *const trainer::ScriptHandle, item: u32) {
        PUT_ON.lock().unwrap().push(item);
    }

    extern "system" fn handle_of(entity: u64, to: *mut trainer::ScriptHandle, _: u32) {
        // SAFETY: what the engine gives the title.
        unsafe { *to = trainer::ScriptHandle([entity, 0]) };
    }

    fn put<T: Copy>(at: u64, what: T) {
        assert!(trainer::safe_write::<T>(at as usize, what));
    }

    fn list(part: u64) -> [u32; 33] {
        trainer::safe_read::<[u32; 33]>((part + 0x3D0) as usize).unwrap()
    }

    /// A title with those items, and a car whose kit keeps the first and the third off.
    fn garage() -> (Title, u64, u64) {
        let mut t = title();
        let block = |words: usize| Box::leak(vec![0u64; words].into_boxed_slice()).as_ptr() as u64;
        let (items, store, of, part) = (block(128), block(8), block(4), block(0xA0));
        for (i, (key, bit)) in ITEMS.into_iter().enumerate() {
            let off = 0x80 * (i as u32 + 1);
            let item = items + u64::from(off);
            put(item + 0x19, 1u8);
            put(item + 0x20, key);
            put(item + 0x6C, bit);
            put(of + 4 * i as u64, off);
            if key == RED || key == BUMPER {
                let word = part + 0x3D0 + 4 * u64::from(bit / 32);
                put(word, trainer::safe_read::<u32>(word as usize).unwrap() | 1 << (bit % 32));
            }
        }
        put(store + 0x14, ITEMS.len() as u32);
        put(store + 0x18, of);
        // (Room for sixteen that wait.)
        let waits = block(20);
        put(waits + 8, 16u32);
        put(part + 0x288, waits);
        STORE.store(store, Ordering::SeqCst);
        ALL_ITEMS.store(items, Ordering::SeqCst);
        PART.store(part, Ordering::SeqCst);
        PUT_ON.lock().unwrap().clear();
        t.table.g_veh_shop_item_store = STORE.as_ptr() as u64 - BASE;
        t.table.item_info_base = ALL_ITEMS.as_ptr() as u64 - BASE;
        t.table.fn_get_veh_mod_comp = part_of as *const () as u64 - BASE;
        t.table.fn_veh_add_mod_item_native = put_on as *const () as u64 - BASE;
        t.table.fn_get_script_handle_for_entity = handle_of as *const () as u64 - BASE;
        let car = t.make(Kind::Vehicle, [100.0, 100.0, 20.0]);
        fake_title::set_model(car, 0xCA2);
        // (A number as the title gives a vehicle one.)
        put(car + t.table.ped_entity_id, 0x04_0001u32);
        known_paints(car, Some(vec![(RED, 200, 0, 0), (DARK_RED, 150, 0, 0)]));
        (t, car, part)
    }

    fn known_paints(car: u64, paints: Option<Vec<(u32, u8, u8, u8)>>) {
        let model = read_ped_model_hash64(car).unwrap_or(0);
        let mut all = VEH_PAINT_ITEM_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let all = all.get_or_insert_with(std::collections::HashMap::new);
        match paints {
            Some(paints) => drop(all.insert((model, 0), (1, paints))),
            None => drop(all.remove(&(model, 0))),
        }
    }

    fn was_put_on() -> Vec<u32> {
        std::mem::take(&mut *PUT_ON.lock().unwrap())
    }

    /// Whoever wants a colour, the title's list stays as it is, and the nearest paint that is not on it is taken.
    #[test]
    fn a_paint_the_title_keeps_off_is_never_put_on() {
        let (t, car, part) = garage();
        let before = list(part);
        assert!([RED, BUMPER].iter().all(|item| the_title_keeps_off(BASE, &t.table, part, *item)));
        assert!(![DARK_RED, RACK, 0x999].iter().any(|item| the_title_keeps_off(BASE, &t.table, part, *item)));
        apply_vehicle_body_paint_rgb(BASE, &t.table, car, 0, [200, 0, 0], 0, true);
        assert_eq!(was_put_on(), [DARK_RED], "this player's own, or a copy of one of the F4 menu's");
        let _ = apply_coop_proxy_paint_rgb_fast_ex(BASE, &t.table, car, 0, [200, 0, 0], false);
        assert_eq!(was_put_on(), [DARK_RED], "a friend's");
        // With no other, none.
        known_paints(car, Some(vec![(RED, 200, 0, 0)]));
        apply_vehicle_body_paint_rgb(BASE, &t.table, car, 0, [200, 0, 0], 0, true);
        let _ = apply_coop_proxy_paint_rgb_fast_ex(BASE, &t.table, car, 0, [200, 0, 0], false);
        assert_eq!(was_put_on(), []);
        assert_eq!(list(part), before);
        known_paints(car, None);
    }

    /// Of the parts a friend's game says are on their vehicle, those the title keeps off are not asked for.
    #[test]
    fn a_part_the_title_keeps_off_does_not_come_with_a_friends_vehicle() {
        let (t, car, part) = garage();
        let before = list(part);
        let one = |mod_hash| crate::coop::VehModItem { mod_hash, ..Default::default() };
        let mut bag = crate::coop::BagKind::VehicleAppearance {
            veh_model_hash: 0,
            primary_rgb: [0; 3],
            secondary_rgb: [0; 3],
            pearl_rgb: [0; 3],
            wheel_rgb: [0; 3],
            neon_rgb: [0; 3],
            neon_flags: 0,
            plate: Default::default(),
            mod_kit: 0,
            mods: Default::default(),
            custom_paint_flags: 0,
        };
        if let crate::coop::BagKind::VehicleAppearance { mods, .. } = &mut bag {
            mods.extend([one(BUMPER), one(RACK)]);
        }
        COOP_VEH_BAG_ATTEMPTS.lock().unwrap().clear();
        COOP_APPLIED_VEH_BAGS.lock().unwrap().clear();
        for tick in 1..40u64 {
            apply_remote_veh_appearance_bag(BASE, &t.table, 77, car, &bag, tick * 20, 5.0);
        }
        assert_eq!(was_put_on(), [RACK]);
        assert_eq!(list(part), before);
        COOP_APPLIED_VEH_BAGS.lock().unwrap().clear();
        known_paints(car, None);
    }

    /// The cars around in other colours: in those their model is made in, by the title's own call, and no paint is put on.
    #[test]
    fn the_cars_around_get_no_paint_of_a_shop() {
        static COLOURS: AtomicU32 = AtomicU32::new(0);
        extern "system" fn colours_of(_: u64, _: u8) {
            COLOURS.fetch_add(1, Ordering::SeqCst);
        }
        extern "system" fn nothing(_: u64) -> u64 {
            0
        }
        let (mut t, car, _) = garage();
        t.player([102.0, 100.0, 20.0]);
        t.table.fn_veh_set_color_combo = colours_of as *const () as u64 - BASE;
        t.table.fn_get_veh_shader_effect = nothing as *const () as u64 - BASE;
        t.table.fn_commit_veh_color = nothing as *const () as u64 - BASE;
        // (A car, and one of the traffic.)
        t.table.model_info_veh_type = 0x10;
        fake_title::set_kind(car, 4);
        COLOURS.store(0, Ordering::SeqCst);
        execute_timed_randomizer_effect(BASE, &t.table, 5, 1);
        assert_eq!((COLOURS.load(Ordering::SeqCst), was_put_on()), (1, vec![]));
        // And what would stay in the save does not run at all: parts, a weapon and clothes by chance.
        (0..5).for_each(|effect| execute_timed_randomizer_effect(BASE, &t.table, effect, 2));
        assert_eq!(was_put_on(), []);
        known_paints(car, None);
    }

    /// Nor does the engine know where the title keeps what the player has unlocked.
    #[test]
    fn nothing_that_unlocks_is_among_the_addresses() {
        assert!(!include_str!("rvas-1.0.2.1.json").contains("unlock_mgr"));
    }
}
