// The cash the player carries, as the title counts it, and more of it: for a gift of another player's. Included into
// `hook.rs`. Written for Leonida.
//
// A character who carries nothing has no cash in their inventory whose number could be written over: the title makes it,
// by the engine's own requests to it. Nothing else of the engine's is used: neither its limits nor its bank.

/// The most cash the title lets a character carry.
pub const LEONIDA_CASH_MOST: i64 = 20_000;

/// The inventory of the character played, and the cash in their pocket by the title's own count. `None`: not known now. On
/// the title's thread.
pub fn leonida_pocket() -> Option<(usize, i64)> {
    let (base, rvas) = leonida_attached()?;
    pocket(base, &rvas).map(|(inventory, cash)| (inventory as usize, cash))
}

fn pocket(base: u64, rvas: &RvaTable) -> Option<(u64, i64)> {
    if rvas.fn_inv_get_currency_balance == 0 || rvas.currency_cash_hash == 0 || rvas.cash_pocket_slot == 0 {
        return None;
    }
    let inventory = read_local_ped_inventory_primary(base, rvas)?;
    // SAFETY: the title's count of a currency in one place of an inventory, as the engine asks for it, on its thread.
    let count: extern "system" fn(u64, u32, u32) -> i64 =
        unsafe { std::mem::transmute((base + rvas.fn_inv_get_currency_balance) as usize) };
    Some((inventory, count(inventory, rvas.currency_cash_hash, rvas.cash_pocket_slot)))
}

/// Asks the title for `dollars` more in the pocket of the character played, up to [`LEONIDA_CASH_MOST`]; false when it did
/// not take the request. They are there some updates later ([`leonida_pocket`]). On the title's thread.
pub fn leonida_ask_cash(dollars: u32) -> bool {
    leonida_attached().is_some_and(|(base, rvas)| ask_cash(base, &rvas, dollars))
}

fn ask_cash(base: u64, rvas: &RvaTable, dollars: u32) -> bool {
    let Some((inventory, carried)) = pocket(base, rvas) else { return false };
    let more = i64::from(dollars).min(LEONIDA_CASH_MOST - carried.max(0));
    if more <= 0 {
        return false;
    }
    try_add_cash_to_slot(base, rvas, &[inventory], rvas.cash_pocket_slot, more)
        // (Only for a pocket with nothing in it, as in the engine.)
        .or_else(|| (carried <= 0).then(|| try_add_cash_via_native_tx(base, rvas, &[inventory], more)).flatten())
        .is_some()
}

#[cfg(test)]
mod leonida_money_tests {
    use super::fake_title::{BASE, title};
    use super::*;

    /// What the fake title's pocket holds, how much it says there is room for, and what was asked of it.
    static HOLDS: AtomicI64 = AtomicI64::new(0);
    static ROOM: AtomicI64 = AtomicI64::new(-1);
    static ASKED: Mutex<Vec<i64>> = Mutex::new(Vec::new());
    const INVENTORY: u64 = 0x77_0000;
    const POCKET: u32 = 9;

    extern "system" fn inventory_of(_number: u32) -> u64 {
        INVENTORY
    }
    extern "system" fn count(inventory: u64, _cash: u32, place: u32) -> i64 {
        assert_eq!((inventory, place), (INVENTORY, POCKET));
        HOLDS.load(Ordering::SeqCst)
    }
    extern "system" fn place_named(name: u32) -> u64 {
        if name == POCKET { 0x88_0000 } else { 0 }
    }
    extern "system" fn places(_: u64, item: u32, _: i64, out: *mut InlineCashSlotVec, _: u64, _: u64) -> u8 {
        let room = ROOM.load(Ordering::SeqCst);
        if item == 0 || room == 0 {
            return 0;
        }
        // SAFETY: what the engine gives the title: room for four places of 0x38 bytes.
        unsafe {
            let place = (*out).ptr;
            place.write_bytes(1, 16);
            place.add(0x20).cast::<i64>().write_unaligned(room);
            place.add(0x30).cast::<u32>().write_unaligned(5);
            (*out).len = 1;
        }
        1
    }
    #[allow(clippy::too_many_arguments)]
    extern "system" fn request(
        out: *mut u8,
        _: u32,
        amount: i64,
        _: *const [u8; 16],
        _: u32,
        _: u8,
        _: u32,
        _: *const [u8; 16],
        _: u64,
        _: u8,
    ) -> *mut u8 {
        // SAFETY: the engine's room for a request, 0x200 bytes.
        unsafe { out.cast::<i64>().write_unaligned(amount) };
        out
    }
    extern "system" fn submit(_: u64, id: *mut u32, request: *const u8, _: u8) {
        // SAFETY: as above.
        unsafe {
            ASKED.lock().unwrap().push(request.cast::<i64>().read_unaligned());
            *id = 1;
        }
    }
    extern "system" fn done(_: *mut u8) {}
    extern "system" fn add(_: u64, id: *mut u32, _: u32, amount: i64, _: u32, _: *const u8) {
        ASKED.lock().unwrap().push(amount);
        // SAFETY: as above.
        unsafe { *id = 1 };
    }

    #[test]
    fn who_carries_nothing_gets_cash_from_the_title_itself() {
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        t.table = RvaTable {
            currency_cash_hash: 3,
            cash_pocket_slot: POCKET,
            add_item_reason: 4,
            fn_get_ped_inventory: of(inventory_of as *const ()),
            fn_inv_get_currency_balance: of(count as *const ()),
            fn_inv_lookup_slot_def: of(place_named as *const ()),
            fn_inv_find_slots_for_item: of(places as *const ()),
            fn_inv_add_req_ctor: of(request as *const ()),
            fn_inv_submit_single_req: of(submit as *const ()),
            fn_inv_add_req_dtor: of(done as *const ()),
            fn_inv_add_item_direct_slot: of(add as *const ()),
            ..t.table.clone()
        };
        let give = |holds: i64, room: i64, dollars: u32| {
            HOLDS.store(holds, Ordering::SeqCst);
            ROOM.store(room, Ordering::SeqCst);
            let took = ask_cash(BASE, &t.table, dollars);
            (took, std::mem::take(&mut *ASKED.lock().unwrap()))
        };
        assert_eq!(give(0, -1, 5_000), (false, vec![]), "no character yet");
        t.player([100.0, 100.0, 10.0]);
        assert_eq!(pocket(BASE, &t.table), Some((INVENTORY, 0)));
        assert_eq!(give(0, -1, 5_000), (true, vec![5_000]));
        assert_eq!(give(17_000, -1, 5_000), (true, vec![3_000]), "no more than the title lets them carry");
        assert_eq!(give(20_000, -1, 5_000), (false, vec![]));
        // The title has no place to say: asked another way, but only for an empty pocket.
        assert_eq!(give(0, 0, 5_000), (true, vec![5_000]));
        assert_eq!(give(100, 0, 5_000), (false, vec![]));
    }
}
